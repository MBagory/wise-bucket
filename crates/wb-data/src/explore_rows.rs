//! Property: where a batch is cut never changes what a stream holds.
use super::*;
use proptest::prelude::*;
use serde_json::json;

fn leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        (-5i64..5).prop_map(Value::from),
        (-5i64..5).prop_map(|i| json!(i as f64 + 0.5)),
        "[a-c]{0,2}".prop_map(Value::from),
    ]
}
fn value() -> impl Strategy<Value = Value> {
    prop_oneof![
        4 => leaf(),
        1 => prop::collection::vec(leaf(), 0..3).prop_map(Value::from),
        1 => prop::collection::btree_map("[xy]", leaf(), 1..3).prop_map(|m| json!(m)),
    ]
}
fn row() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::btree_map("[a-c]", value(), 0..4).prop_map(|m| m.into_iter().collect())
}

/// Columns (name and type), or the error, with a flush after row `cut`.
fn columns(rows: &[Map<String, Value>], cut: Option<usize>) -> Result<Vec<String>, String> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let mut r = Rows::new(dir.path(), 0);
    for (i, row) in rows.iter().enumerate() {
        if cut == Some(i) && i > 0 {
            flush(&mut r.streams[0]).map_err(|e| e.message().to_string())?;
        }
        r.push("s", "t", "json", i as i64, row.clone())
            .map_err(|e| e.message().to_string())?;
    }
    let mut s = r.streams.remove(0);
    flush(&mut s).map_err(|e| e.message().to_string())?;
    let mut c: Vec<String> = s
        .sink
        .finish(dir.path())
        .map_err(|e| e.message().to_string())?
        .unwrap()
        .columns;
    c.sort();
    Ok(c)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..Default::default() })]
    #[test]
    fn cut_changes_no_column(rows in prop::collection::vec(row(), 1..6), cut in 1usize..6) {
        prop_assert_eq!(columns(&rows, None).ok(), columns(&rows, Some(cut)).ok());
    }
    /// Only fields that keep their shape (scalars change type freely).
    #[test]
    fn cut_changes_no_column_scalars(
        rows in prop::collection::vec(prop::collection::btree_map("[a-c]", leaf(), 0..4)
            .prop_map(|m| m.into_iter().collect::<Map<_, _>>()), 1..6),
        cut in 1usize..6)
    {
        prop_assert_eq!(columns(&rows, None), columns(&rows, Some(cut)));
    }
}
