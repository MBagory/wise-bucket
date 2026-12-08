//! ROS 1 messages: decoded by `rosbag1` from the definition the recording carries, into Arrow.

use std::sync::Arc;

use datafusion::arrow::array::{
    ArrayRef, BooleanArray, Float32Array, Float64Array, Int8Array, Int16Array, Int32Array,
    Int64Array, ListArray, StringArray, StructArray, TimestampNanosecondArray, UInt8Array,
    UInt16Array, UInt32Array, UInt64Array,
};
use datafusion::arrow::buffer::{NullBuffer, OffsetBuffer};
use datafusion::arrow::datatypes::{DataType, Field, Fields};
use rosbag1::{FieldType, MessageDefinition, Primitive, Value};

use crate::ros2::Decoded;

/// Decodes the ROS 1 messages of one stream into Arrow, a batch at a time.
pub struct Decoder {
    def: MessageDefinition,
    fields: Fields,
    rows: Vec<Value>,
    /// Messages that could not be decoded.
    pub failures: u64,
    /// The first decoding error, for the stream's notes.
    pub first_error: Option<String>,
}

impl Decoder {
    /// Builds a decoder from a type name and its full definition.
    pub fn new(type_name: &str, definition: &str) -> Result<Self, String> {
        let def = MessageDefinition::parse(type_name, definition).map_err(|e| e.to_string())?;
        let fields = fields(&def, def.root_id());
        Ok(Self {
            def,
            fields,
            rows: Vec::new(),
            failures: 0,
            first_error: None,
        })
    }

    /// Decodes one message. `false` if it was rejected (its row is dropped): a payload
    /// shorter or longer than its definition.
    pub fn push(&mut self, payload: &[u8]) -> bool {
        match rosbag1::decode(&self.def, payload) {
            Ok(v) => {
                self.rows.push(v);
                true
            }
            Err(e) => {
                self.failures += 1;
                self.first_error.get_or_insert_with(|| e.to_string());
                false
            }
        }
    }

    /// The messages decoded since the last call.
    pub fn take(&mut self) -> Decoded {
        let rows = std::mem::take(&mut self.rows);
        let refs: Vec<Option<&Value>> = rows.iter().map(Some).collect();
        let fields = struct_array(&self.fields, &refs);
        // `header.stamp`, or a top-level `stamp`.
        let stamps: Vec<Option<i64>> = rows
            .iter()
            .map(|r| {
                let stamp = r
                    .get("header")
                    .and_then(|h| h.get("stamp"))
                    .or(r.get("stamp"));
                match stamp {
                    Some(Value::Time(t)) => i64::try_from(t.nanos()).ok(),
                    _ => None,
                }
            })
            .collect();
        let sensor_time = stamps
            .iter()
            .any(Option::is_some)
            .then(|| Arc::new(TimestampNanosecondArray::from(stamps)) as ArrayRef);
        Decoded {
            fields,
            sensor_time,
        }
    }
}

/// The Arrow fields of a message type. Arrays are lists, as for ROS 2; `time` and
/// `duration` are structs of `secs` and `nsecs`, as ROS 1 names them.
fn fields(def: &MessageDefinition, id: rosbag1::MessageId) -> Fields {
    def.get(id)
        .fields
        .iter()
        .map(|f| {
            let one = datatype(def, f.ty);
            let dt = match f.array {
                None => one,
                Some(_) => DataType::new_list(one, true),
            };
            Field::new(&f.name, dt, true)
        })
        .collect()
}

fn datatype(def: &MessageDefinition, ty: FieldType) -> DataType {
    let p = match ty {
        FieldType::Message(id) => return DataType::Struct(fields(def, id)),
        FieldType::Primitive(p) => p,
    };
    match p {
        Primitive::Bool => DataType::Boolean,
        Primitive::Int8 | Primitive::Byte => DataType::Int8,
        Primitive::UInt8 | Primitive::Char => DataType::UInt8,
        Primitive::Int16 => DataType::Int16,
        Primitive::UInt16 => DataType::UInt16,
        Primitive::Int32 => DataType::Int32,
        Primitive::UInt32 => DataType::UInt32,
        Primitive::Int64 => DataType::Int64,
        Primitive::UInt64 => DataType::UInt64,
        Primitive::Float32 => DataType::Float32,
        Primitive::Float64 => DataType::Float64,
        Primitive::String => DataType::Utf8,
        Primitive::Time => pair(DataType::UInt32),
        Primitive::Duration => pair(DataType::Int32),
        _ => DataType::Null,
    }
}

fn pair(dt: DataType) -> DataType {
    DataType::Struct(Fields::from(vec![
        Field::new("secs", dt.clone(), true),
        Field::new("nsecs", dt, true),
    ]))
}

fn nulls(vals: &[Option<&Value>]) -> Option<NullBuffer> {
    vals.iter()
        .any(Option::is_none)
        .then(|| NullBuffer::from_iter(vals.iter().map(Option::is_some)))
}

fn struct_array(fields: &Fields, vals: &[Option<&Value>]) -> StructArray {
    if fields.is_empty() {
        return StructArray::new_empty_fields(vals.len(), nulls(vals));
    }
    // `time` and `duration`: their two members.
    let pair = |f: &Field| -> Option<ArrayRef> {
        let secs = f.name() == "secs";
        Some(match f.data_type() {
            DataType::UInt32 => Arc::new(UInt32Array::from_iter(vals.iter().map(|v| match v {
                Some(Value::Time(t)) => Some(if secs { t.secs } else { t.nsecs }),
                _ => None,
            }))),
            DataType::Int32 => Arc::new(Int32Array::from_iter(vals.iter().map(|v| match v {
                Some(Value::Duration(d)) => Some(if secs { d.secs } else { d.nsecs }),
                _ => None,
            }))),
            _ => return None,
        })
    };
    let is_pair = vals
        .iter()
        .flatten()
        .next()
        .is_some_and(|v| matches!(v, Value::Time(_) | Value::Duration(_)));
    let columns = fields
        .iter()
        .map(|f| match (is_pair, pair(f)) {
            (true, Some(column)) => column,
            _ => {
                let child: Vec<Option<&Value>> = vals
                    .iter()
                    .map(|v| v.and_then(|v| v.get(f.name())))
                    .collect();
                column(f.data_type(), &child)
            }
        })
        .collect();
    StructArray::new(fields.clone(), columns, nulls(vals))
}

fn column(dt: &DataType, vals: &[Option<&Value>]) -> ArrayRef {
    macro_rules! prim {
        ($array:ident, $variant:ident) => {
            Arc::new($array::from_iter(vals.iter().map(|v| match v {
                Some(Value::$variant(x)) => Some(x.clone()),
                _ => None,
            })))
        };
    }
    match dt {
        DataType::Boolean => prim!(BooleanArray, Bool),
        DataType::Int8 => prim!(Int8Array, I8),
        DataType::UInt8 => prim!(UInt8Array, U8),
        DataType::Int16 => prim!(Int16Array, I16),
        DataType::UInt16 => prim!(UInt16Array, U16),
        DataType::Int32 => prim!(Int32Array, I32),
        DataType::UInt32 => prim!(UInt32Array, U32),
        DataType::Int64 => prim!(Int64Array, I64),
        DataType::UInt64 => prim!(UInt64Array, U64),
        DataType::Float32 => prim!(Float32Array, F32),
        DataType::Float64 => prim!(Float64Array, F64),
        DataType::Utf8 => Arc::new(StringArray::from_iter(vals.iter().map(|v| match v {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => None,
        }))),
        DataType::Struct(fields) => Arc::new(struct_array(fields, vals)),
        DataType::List(item) => {
            let mut lengths = Vec::with_capacity(vals.len());
            let values: ArrayRef = if item.data_type() == &DataType::UInt8 {
                // Byte arrays: their bytes.
                let mut bytes = Vec::new();
                for v in vals {
                    let b = match v {
                        Some(Value::Bytes(b)) => b.as_slice(),
                        _ => &[],
                    };
                    lengths.push(b.len());
                    bytes.extend_from_slice(b);
                }
                Arc::new(UInt8Array::from(bytes))
            } else {
                let mut items = Vec::new();
                for v in vals {
                    let a = match v {
                        Some(Value::Array(a)) => a.as_slice(),
                        _ => &[],
                    };
                    lengths.push(a.len());
                    items.extend(a.iter().map(Some));
                }
                column(item.data_type(), &items)
            };
            Arc::new(ListArray::new(
                item.clone(),
                OffsetBuffer::from_lengths(lengths),
                values,
                nulls(vals),
            ))
        }
        other => datafusion::arrow::array::new_null_array(other, vals.len()),
    }
}

#[cfg(test)]
mod tests {
    use datafusion::arrow::array::{Array, AsArray};
    use datafusion::arrow::datatypes::{Float64Type, UInt8Type, UInt32Type};

    use super::*;

    const SEP: &str =
        "================================================================================";

    #[test]
    fn messages_become_typed_columns() {
        let def = format!(
            "Header header\nfloat64[] v\nuint8[] blob\nbyte b\nduration d\n{SEP}\n\
             MSG: std_msgs/Header\nuint32 seq\ntime stamp\nstring frame_id\n"
        );
        let mut d = Decoder::new("t/M", &def).unwrap();
        let mut p = vec![7, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, b'm'];
        p.extend([2, 0, 0, 0]);
        p.extend(1.5f64.to_le_bytes());
        p.extend((-2.0f64).to_le_bytes());
        p.extend([3, 0, 0, 0, 9, 8, 7, 0xff, 1, 0, 0, 0, 0, 0, 0, 0]);
        assert!(d.push(&p));
        assert!(!d.push(&p[..10]));
        let out = d.take();
        assert_eq!((d.failures, out.fields.len()), (1, 1));
        let header = out.fields.column_by_name("header").unwrap().as_struct();
        let stamp = header.column_by_name("stamp").unwrap().as_struct();
        assert_eq!(stamp.column(1).as_primitive::<UInt32Type>().value(0), 2);
        let v = out.fields.column_by_name("v").unwrap().as_list::<i32>();
        assert_eq!(
            v.value(0).as_primitive::<Float64Type>().values(),
            &[1.5, -2.0]
        );
        let blob = out.fields.column_by_name("blob").unwrap().as_list::<i32>();
        assert_eq!(
            blob.value(0).as_primitive::<UInt8Type>().values(),
            &[9, 8, 7]
        );
        let b = out.fields.column_by_name("b").unwrap();
        assert_eq!(b.data_type(), &DataType::Int8);
        let t = out.sensor_time.unwrap();
        let t = t.as_primitive::<datafusion::arrow::datatypes::TimestampNanosecondType>();
        assert_eq!(t.value(0), 1_000_000_002);
    }
}
