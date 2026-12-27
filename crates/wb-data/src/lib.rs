//! Wise Bucket data: recording readers, the columnar store and SQL.
//!
//! Each recording found in a data root is extracted once into the store: one
//! Parquet file per stream, with a common time column `t`. Statistics of every
//! numeric field, for the whole log and each phase, are then computed in the
//! background ([`metrics`]); the agent computes anything else with SQL ([`sql`]),
//! executed by DataFusion over those datasets. A few checks run during extraction,
//! to point at what to look at first ([`checks`]); storage is traded for query speed.

pub mod columns;
pub mod events;
pub mod extract;
pub mod metrics;
pub mod peers;
pub mod rerun;
pub mod sql;
mod states;
pub mod store;
pub mod tables;

mod activity;
mod can;
mod candump;
mod checks;
mod dataflash;
mod db3;
mod mcap_reader;
mod mdf4;
mod nmea0183;
mod nmea2000;
mod payload;
mod raw;
mod ros1;
mod ros1_bag;
mod ros2;
mod rows;
mod sink;
mod tabular;
mod tlog;
mod ulog;

/// Version of the extraction output. Bump it whenever the content of extracted
/// streams changes: every recording is then extracted again automatically.
pub const EXTRACTOR_VERSION: u32 = 14;

/// Name of the single stream of a table-like file (CSV, JSON Lines, Parquet, Arrow IPC).
pub const TABLE_STREAM: &str = "table";
