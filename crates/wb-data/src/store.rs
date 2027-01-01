//! The store: a decoded, columnar copy of every recording, in `<state>/store`.
//!
//! ```text
//! <state>/store/
//!   candidates.json           recordings found in the roots (written after each discovery)
//!   <key>.lock                held while a recording is extracted; freed if the process dies
//!   <key>/<fingerprint>/      written once in .tmp-<pid>/, then published by a rename
//!     recording.json          the recording and its streams
//!     data/NNNN.parquet       one Parquet file per stream
//!     error.txt               instead of the above, when extraction failed
//!     extractor_version       the version that wrote it, so that older ones leave it alone
//!     metrics-<hash>.*        the precomputed metrics (see `metrics`)
//! ```
//!
//! The store is derived data: deleting it is safe, everything is extracted again.
//! Several processes (agent windows) share it; locks and atomic renames keep them
//! from extracting a recording twice or reading a half-written one. Files are on the
//! disk before the rename, and the newest installed version wins (ADR 0049).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wb_core::config::EffectiveConfig;
use wb_core::context::{self, Context};
use wb_core::error::{ErrorKind, Result, err};
use wb_core::fsutil::{self, FileLock};
use wb_core::roots::{self, Candidate, RecordingKind, Root};

use crate::EXTRACTOR_VERSION;
use crate::extract;
use crate::sink::{StreamMeta, io_err};

/// Free space below which extraction pauses.
const MIN_FREE_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// Names the [`EXTRACTOR_VERSION`] that published a directory. Versions up to 15 may have
/// left none: they count as older.
const VERSION_FILE: &str = "extractor_version";

/// What the store knows about one extracted recording (`recording.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingMeta {
    /// `root:path`, the identifier used in SQL.
    pub recording: String,
    pub root: String,
    pub path: PathBuf,
    pub kind: RecordingKind,
    pub size_bytes: u64,
    pub mtime_ns: i64,
    pub extractor_version: u32,
    pub streams: Vec<StreamMeta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Short facts the recording states about itself (`key`, `value`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<(String, String)>,
    /// When the recording says it starts (the ULog header), in nanoseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_start_ns: Option<i64>,
    /// Modes, arming and landing states its files record (ADR 0040).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<crate::events::Event>,
}

impl RecordingMeta {
    /// The declared start, else the first `t` over all streams.
    pub fn start_ns(&self) -> Option<i64> {
        self.declared_start_ns
            .or_else(|| self.streams.iter().filter_map(|s| s.start_ns).min())
    }
    pub fn end_ns(&self) -> Option<i64> {
        self.streams.iter().filter_map(|s| s.end_ns).max()
    }
}

/// Where a recording stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Waiting to be extracted.
    Pending,
    /// Being extracted by an agent session.
    Extracting,
    Done,
    Failed,
    /// Waiting for free disk space.
    Paused,
    /// No longer in the roots (its data stays queryable).
    Missing,
    /// A format Wise Bucket cannot read yet.
    Unsupported,
}

/// One row of the `recordings` table.
#[derive(Debug, Clone)]
pub struct Row {
    pub recording: String,
    pub root: String,
    pub path: PathBuf,
    pub kind: RecordingKind,
    pub status: Status,
    pub size_bytes: u64,
    pub mtime_ns: i64,
    pub error: Option<String>,
    /// Set when extracted (done or missing).
    pub meta: Option<RecordingMeta>,
    /// Directory holding `recording.json` and `data/`.
    pub dir: Option<PathBuf>,
}

pub(crate) fn short_hash(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    hex::encode(&h.finalize()[..8])
}

/// The identifier of a recording in SQL: `root:path`.
pub fn recording_id(c: &Candidate) -> String {
    format!("{}:{}", c.root, c.path.display())
}

/// The store of one state directory.
#[derive(Debug, Clone)]
pub struct Store {
    pub dir: PathBuf,
    /// What the engineer said about recordings (`context.toml`), when known.
    pub context_file: Option<PathBuf>,
}

impl Store {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.join("store"),
            context_file: None,
        }
    }

    pub fn for_config(cfg: &EffectiveConfig) -> Self {
        Self {
            context_file: Some(context::path(cfg)),
            ..Self::new(&cfg.state_dir.value)
        }
    }

    /// What the engineer said about recordings (empty without a context file).
    pub fn context(&self) -> Result<Context> {
        self.context_file
            .as_deref()
            .map_or(Ok(Context::default()), Context::load)
    }

    fn key(c: &Candidate) -> String {
        short_hash(&[c.root.as_bytes(), c.path.to_string_lossy().as_bytes()])
    }

    fn fingerprint(c: &Candidate) -> String {
        let (size, mtime, version) = (
            c.size.to_le_bytes(),
            c.mtime_ns.to_le_bytes(),
            EXTRACTOR_VERSION.to_le_bytes(),
        );
        let mut parts: Vec<&[u8]> = vec![&size, &mtime, &version];
        // A CAN log is extracted again when its DBC choice changes.
        let dbc = c
            .dbc
            .as_ref()
            .map(|d| serde_json::to_vec(d).unwrap_or_default());
        parts.extend(dbc.as_deref());
        short_hash(&parts)
    }

    fn lock_path(&self, c: &Candidate) -> PathBuf {
        self.dir.join(format!("{}.lock", Self::key(c)))
    }

    /// Where the current extraction of `c` lives (once published).
    pub fn current_dir(&self, c: &Candidate) -> PathBuf {
        self.dir.join(Self::key(c)).join(Self::fingerprint(c))
    }

    /// Whether a newer version published this recording, or its failure. This version then
    /// leaves it alone: replacing it would make the two undo each other's work forever
    /// (ADR 0049).
    fn is_newer(&self, c: &Candidate) -> bool {
        std::fs::read_dir(self.dir.join(Self::key(c)))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|d| !d.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|d| std::fs::read_to_string(d.path().join(VERSION_FILE)).ok())
            .filter_map(|v| v.trim().parse::<u32>().ok())
            .any(|v| v > EXTRACTOR_VERSION)
    }

    fn candidates_path(&self) -> PathBuf {
        self.dir.join("candidates.json")
    }

    /// Records the recordings found in the roots.
    pub fn write_candidates(&self, candidates: &[Candidate]) -> Result<()> {
        let json = serde_json::to_vec_pretty(candidates)
            .map_err(|e| err(ErrorKind::Internal, e.to_string()))?;
        fsutil::write_atomic(&self.candidates_path(), &json)
    }

    /// The recordings found by the last discovery (empty before the first one).
    pub fn read_candidates(&self) -> Vec<Candidate> {
        std::fs::read(self.candidates_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Whether extraction must wait for free disk space.
    pub fn paused(&self) -> bool {
        fsutil::available_space(&self.dir).is_some_and(|free| free < MIN_FREE_BYTES)
    }

    fn read_meta(dir: &Path) -> Option<RecordingMeta> {
        serde_json::from_slice(&std::fs::read(dir.join("recording.json")).ok()?).ok()
    }

    /// Every recording, with its status: the current candidates, plus extracted
    /// recordings that are no longer in the roots (`missing`).
    ///
    /// ponytail: reads every `recording.json` on each call (each query and `server_info`);
    /// keep an index file updated at publish time if thousands of recordings make it slow.
    pub fn rows(&self) -> Vec<Row> {
        let paused = self.paused();
        let mut keys = HashSet::new();
        let mut rows = Vec::new();
        for c in &self.read_candidates() {
            keys.insert(Self::key(c));
            let dir = self.current_dir(c);
            let meta = Self::read_meta(&dir);
            let error = std::fs::read_to_string(dir.join("error.txt"))
                .ok()
                .or_else(|| meta.is_none().then(|| unreadable_meta(&dir)).flatten())
                .or_else(|| (meta.is_none() && self.is_newer(c)).then(newer_message));
            let status = if !c.kind.supported() {
                Status::Unsupported
            } else if meta.is_some() {
                Status::Done
            } else if error.is_some() {
                Status::Failed
            } else if FileLock::is_held(&self.lock_path(c)) {
                Status::Extracting
            } else if paused {
                Status::Paused
            } else {
                Status::Pending
            };
            rows.push(Row {
                recording: recording_id(c),
                root: c.root.clone(),
                path: c.path.clone(),
                kind: c.kind,
                status,
                size_bytes: c.size,
                mtime_ns: c.mtime_ns,
                error: error.map(|e| e.trim().to_string()),
                dir: meta.is_some().then_some(dir),
                meta,
            });
        }
        // Extracted recordings whose source is gone stay visible and queryable.
        for (key, dir) in self.extracted_dirs() {
            if keys.contains(&key) {
                continue;
            }
            if let Some(meta) = Self::read_meta(&dir) {
                rows.push(Row {
                    recording: meta.recording.clone(),
                    root: meta.root.clone(),
                    path: meta.path.clone(),
                    kind: meta.kind,
                    status: Status::Missing,
                    size_bytes: meta.size_bytes,
                    mtime_ns: meta.mtime_ns,
                    error: None,
                    dir: Some(dir),
                    meta: Some(meta),
                });
            }
        }
        rows.sort_by(|a, b| a.recording.cmp(&b.recording));
        rows
    }

    /// `(key, newest published directory)` of every extracted recording.
    fn extracted_dirs(&self) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return out;
        };
        for e in entries.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            let key = e.file_name().to_string_lossy().to_string();
            let newest = std::fs::read_dir(&path)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|d| !d.file_name().to_string_lossy().starts_with('.'))
                .filter(|d| d.path().join("recording.json").is_file())
                .max_by_key(|d| d.metadata().and_then(|m| m.modified()).ok());
            if let Some(d) = newest {
                out.push((key, d.path()));
            }
        }
        out
    }

    /// Count of recordings per status.
    pub fn counts(&self) -> BTreeMap<Status, u64> {
        let mut counts = BTreeMap::new();
        for r in self.rows() {
            *counts.entry(r.status).or_default() += 1;
        }
        counts
    }

    /// Bytes used by the store.
    pub fn size(&self) -> u64 {
        fn walk(p: &Path) -> u64 {
            let Ok(entries) = std::fs::read_dir(p) else {
                return 0;
            };
            entries
                .flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => walk(&e.path()),
                    Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
                    Err(_) => 0,
                })
                .sum()
        }
        walk(&self.dir)
    }

    /// Recordings waiting for extraction, newest first. Files changed in the last few
    /// seconds are left for later: they may still be being written.
    pub fn pending(&self, settle: Duration) -> Vec<Candidate> {
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        let mut out: Vec<Candidate> = self
            .read_candidates()
            .into_iter()
            .filter(|c| {
                let dir = self.current_dir(c);
                c.kind.supported()
                    && now_ns - c.mtime_ns >= settle.as_nanos() as i64
                    && !dir.exists()
                    && !self.is_newer(c)
                    && !FileLock::is_held(&self.lock_path(c))
            })
            .collect();
        out.sort_by_key(|c| std::cmp::Reverse(c.mtime_ns));
        out
    }

    /// Where an extracted recording's lock is (the extraction's, also held while its
    /// metrics are computed).
    pub fn lock_of(&self, dir: &Path) -> Option<PathBuf> {
        let key = dir.parent()?.file_name()?.to_string_lossy().to_string();
        Some(self.dir.join(format!("{key}.lock")))
    }

    /// Extracted recordings (`done` or `missing`) whose metrics are neither computed nor
    /// failed for their current phases: `(recording, directory, phases)`.
    pub fn metrics_pending(
        &self,
        context: &Context,
    ) -> Vec<(String, PathBuf, Vec<crate::events::Phase>)> {
        self.rows()
            .into_iter()
            .filter_map(|r| {
                let (meta, dir) = (r.meta?, r.dir?);
                if meta.extractor_version > EXTRACTOR_VERSION {
                    return None;
                }
                let phases = crate::events::phases(&meta, context.events_of(&r.recording));
                (crate::metrics::state(&dir, &phases) == crate::metrics::State::Pending)
                    .then_some((r.recording, dir, phases))
            })
            .collect()
    }

    /// Records a failure for `c` (used when the extracting process crashed), unless another
    /// session is extracting it again: that extraction then says how it went.
    pub fn record_failure(&self, c: &Candidate, message: &str) -> Result<()> {
        let Some(_lock) = FileLock::try_acquire(&self.lock_path(c))? else {
            return Ok(());
        };
        let dir = self.current_dir(c);
        if dir.exists() || self.is_newer(c) {
            return Ok(());
        }
        let tmp = dir.with_file_name(format!(".tmp-fail-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).map_err(io_err(tmp.display()))?;
        std::fs::write(tmp.join("error.txt"), message).map_err(io_err(tmp.display()))?;
        publish(&tmp, &dir)
    }
}

/// Renames a complete temporary directory into place. Its files reach the disk first: a
/// power cut must not leave empty files in a directory that looks complete.
fn publish(tmp: &Path, dest: &Path) -> Result<()> {
    std::fs::write(tmp.join(VERSION_FILE), EXTRACTOR_VERSION.to_string())
        .map_err(io_err(tmp.display()))?;
    fsutil::sync_dir(tmp)?;
    std::fs::rename(tmp, dest).map_err(io_err(dest.display()))
}

/// What is said of a recording that a newer version extracted.
pub fn newer_message() -> String {
    format!(
        "extracted by a newer Wise Bucket that shares this store: update this one ({}) to query it",
        wb_core::VERSION
    )
}

/// Why a published `recording.json` can't be read: a build with the same
/// [`EXTRACTOR_VERSION`] wrote it differently. `None` when there is none, or it reads.
fn unreadable_meta(dir: &Path) -> Option<String> {
    let bytes = std::fs::read(dir.join("recording.json")).ok()?;
    let e = serde_json::from_slice::<RecordingMeta>(&bytes).err()?;
    Some(format!(
        "recording.json unreadable ({e}): written by another build of extractor version {EXTRACTOR_VERSION}"
    ))
}

/// What [`ingest`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Extracted and published.
    Extracted { streams: usize },
    /// Already extracted (or failed) for this version of the file.
    UpToDate,
    /// A newer version extracted it: see [`newer_message`].
    Newer,
    /// Another process is extracting it.
    Busy,
    /// The extraction failed; the error was recorded in the store.
    Failed(String),
}

/// Extracts one recording into the store, unless another process is doing it or it
/// is already there.
pub async fn ingest(store: &Store, root: &Root, candidate: &Candidate) -> Result<Outcome> {
    std::fs::create_dir_all(&store.dir).map_err(io_err(store.dir.display()))?;
    let Some(_lock) = FileLock::try_acquire(&store.lock_path(candidate))? else {
        return Ok(Outcome::Busy);
    };
    let dest = store.current_dir(candidate);
    if dest.exists() {
        return Ok(Outcome::UpToDate);
    }
    if store.is_newer(candidate) {
        return Ok(Outcome::Newer);
    }
    let parent = dest
        .parent()
        .expect("dest is <store>/<key>/<fp>")
        .to_path_buf();
    // Only the lock holder writes here, so any leftover temporary directory is stale.
    for e in std::fs::read_dir(&parent).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".tmp-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let tmp = parent.join(format!(".tmp-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(io_err(tmp.display()))?;

    let source = root.path.join(&candidate.path);
    let outcome = match extract::extract(&source, candidate.kind, candidate.dbc.as_ref(), &tmp)
        .await
    {
        Ok(mut x) => {
            x.notes.extend(crate::checks::summary(&x.streams));
            let events =
                crate::events::from_streams(candidate.kind, &tmp, &x.streams, &x.properties);
            let meta = RecordingMeta {
                recording: recording_id(candidate),
                root: candidate.root.clone(),
                path: candidate.path.clone(),
                kind: candidate.kind,
                size_bytes: candidate.size,
                mtime_ns: candidate.mtime_ns,
                extractor_version: EXTRACTOR_VERSION,
                streams: x.streams,
                notes: x.notes,
                properties: x.properties,
                declared_start_ns: x.declared_start_ns,
                events,
            };
            let json = serde_json::to_vec_pretty(&meta)
                .map_err(|e| err(ErrorKind::Internal, e.to_string()))?;
            std::fs::write(tmp.join("recording.json"), json).map_err(io_err(tmp.display()))?;
            Outcome::Extracted {
                streams: meta.streams.len(),
            }
        }
        Err(e) => {
            // Keep the error, drop any partial data.
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).map_err(io_err(tmp.display()))?;
            std::fs::write(tmp.join("error.txt"), e.message()).map_err(io_err(tmp.display()))?;
            Outcome::Failed(e.message().to_string())
        }
    };
    publish(&tmp, &dest)?;
    // Older versions of the file are superseded.
    for e in std::fs::read_dir(&parent).into_iter().flatten().flatten() {
        if e.path() != dest {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(outcome)
}

/// Finds the recordings in every root and records them in the store. Returns them.
pub fn discover(cfg: &EffectiveConfig, max_time_per_root: Duration) -> Result<Vec<Candidate>> {
    let set = roots::resolve(cfg);
    let context = dbc_context(cfg);
    let mut found = Vec::new();
    for root in &set.roots {
        found.extend(
            roots::candidates(root, 1_000_000, max_time_per_root)
                .candidates
                .into_iter()
                .map(|c| with_dbc(&set, root, c, &context)),
        );
    }
    if let Err(e) = Store::for_config(cfg).write_candidates(&found) {
        tracing::warn!(error = %e, "cannot record the recordings found");
    }
    Ok(found)
}

/// The context, for the DBC choice of CAN logs. An invalid file is reported by queries;
/// discovery goes on without it.
fn dbc_context(cfg: &EffectiveConfig) -> Context {
    Context::load(&context::path(cfg)).unwrap_or_default()
}

/// A recording with its DBC choice, from the context key `dbc` (CAN logs only).
fn with_dbc(set: &roots::RootSet, root: &Root, c: Candidate, context: &Context) -> Candidate {
    let dbc = context.of(&recording_id(&c)).remove("dbc");
    roots::with_dbc(set, root, c, dbc.as_deref())
}

/// What [`note`] recorded.
#[derive(Debug, Clone, Serialize)]
pub struct Noted {
    pub target: String,
    /// The target's own keys, after the change.
    pub context: BTreeMap<String, String>,
    /// The recording's marked ranges, after the change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<context::Marked>,
    /// How many recordings the target covers.
    pub recordings: usize,
    /// Where the context is kept.
    pub file: PathBuf,
}

/// Records what the engineer said about a target: a recording (`root:path`), a folder
/// (`root:folder/`) or a root (`root:`). Each key is set, or removed when its value is
/// empty; `events` adds, replaces or removes a recording's marked ranges. No changes
/// returns the target's current ones.
pub fn note(
    cfg: &EffectiveConfig,
    target: &str,
    changes: &BTreeMap<String, Option<String>>,
    events: &[context::EventChange],
) -> Result<Noted> {
    for e in events {
        for at in e.start.iter().chain(&e.end) {
            let (ok, text) = match at {
                context::At::Seconds(s) => (s.is_finite(), s.to_string()),
                context::At::Timestamp(t) => (
                    crate::events::parse_timestamp(t).is_some(),
                    format!("{t:?}"),
                ),
            };
            if !ok {
                return Err(err(
                    ErrorKind::ContextInvalid,
                    format!(
                        "range {:?}: {text} is neither seconds from the recording's start nor a timestamp like 2026-10-29T01:47:10.5",
                        e.name
                    ),
                ));
            }
        }
    }
    let rr = roots::RootRef::parse(target)?;
    let rel = rr.rel.display().to_string();
    let rows = Store::for_config(cfg).rows();
    let mut target = if rel.is_empty() {
        format!("{}:", rr.root)
    } else {
        format!(
            "{}:{}",
            rr.root,
            target
                .split_once(':')
                .map_or("", |(_, p)| p)
                .trim_start_matches('/')
        )
    };
    let on_disk = rr.resolve(&roots::resolve(cfg)).ok();
    // A folder named without its trailing `/` is still that folder.
    if !target.ends_with(['/', ':'])
        && !rows.iter().any(|r| r.recording == target)
        && on_disk.as_ref().is_some_and(|p| p.is_dir())
    {
        target.push('/');
    }
    let recordings = rows
        .iter()
        .filter(|r| context::covers(&target, &r.recording))
        .count();
    if recordings == 0 && on_disk.is_none() {
        return Err(err(
            ErrorKind::TargetNotFound,
            format!(
                "{target} is neither a recording nor a folder of the root {:?}",
                rr.root
            ),
        ));
    }
    let file = context::path(cfg);
    let noted = context::update(&file, &target, changes, events)?;
    Ok(Noted {
        target,
        context: noted.keys,
        events: noted.events,
        recordings,
        file,
    })
}

/// Finds the root and recording for `root:path` (for the `ingest` command). The path
/// must stay inside the root.
pub fn locate(cfg: &EffectiveConfig, reference: &str) -> Result<(Root, Candidate)> {
    let rr = roots::RootRef::parse(reference)?;
    let set = roots::resolve(cfg);
    rr.resolve(&set)?;
    let root = set.get(&rr.root).cloned().ok_or_else(|| {
        err(
            ErrorKind::OutsideRoots,
            format!("no root named {:?}", rr.root),
        )
    })?;
    let candidate = roots::candidate(&root, &rr.rel).ok_or_else(|| {
        err(
            ErrorKind::RecordingUnreadable,
            format!("{reference} is not a recording Wise Bucket recognizes"),
        )
    })?;
    let candidate = with_dbc(&set, &root, candidate, &dbc_context(cfg));
    Ok((root, candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_fingerprints() {
        let c = Candidate {
            root: "bags".into(),
            path: "run1/a.mcap".into(),
            kind: RecordingKind::Mcap,
            size: 10,
            mtime_ns: 5,
            dbc: None,
        };
        let s = Store::new(Path::new("/state"));
        let d1 = s.current_dir(&c);
        assert!(d1.starts_with("/state/store"));
        let changed = Candidate {
            size: 11,
            ..c.clone()
        };
        let d2 = s.current_dir(&changed);
        assert_eq!(d1.parent(), d2.parent(), "same recording, same key");
        assert_ne!(d1, d2, "a changed file gets a new fingerprint");
        assert_eq!(recording_id(&c), "bags:run1/a.mcap");

        // Only a CAN log's fingerprint holds its DBC choice: changing it extracts the log
        // again, and other recordings keep the fingerprint they had.
        let (size, mtime, version) = (
            10u64.to_le_bytes(),
            5i64.to_le_bytes(),
            EXTRACTOR_VERSION.to_le_bytes(),
        );
        assert_eq!(
            Store::fingerprint(&c),
            short_hash(&[&size, &mtime, &version])
        );
        let can = Candidate {
            kind: RecordingKind::CanBlf,
            dbc: Some(roots::DbcChoice::Nearby(vec![])),
            ..c.clone()
        };
        let confirmed = Candidate {
            dbc: Some(roots::DbcChoice::Confirmed(vec![])),
            ..can.clone()
        };
        assert_ne!(s.current_dir(&can), s.current_dir(&confirmed));
    }

    #[test]
    fn an_unreadable_extraction_has_failed() {
        let state = tempfile::tempdir().unwrap();
        let s = Store::new(state.path());
        let c = Candidate {
            root: "bags".into(),
            path: "a.mcap".into(),
            kind: RecordingKind::Mcap,
            size: 10,
            mtime_ns: 5,
            dbc: None,
        };
        std::fs::create_dir_all(s.current_dir(&c)).unwrap();
        s.write_candidates(std::slice::from_ref(&c)).unwrap();
        // A field type another build of the same extractor version wrote.
        std::fs::write(
            s.current_dir(&c).join("recording.json"),
            r#"{"streams": 5}"#,
        )
        .unwrap();
        let row = s.rows().remove(0);
        assert_eq!(row.status, Status::Failed);
        assert!(row.error.unwrap().starts_with("recording.json unreadable"));
        assert!(s.pending(Duration::ZERO).is_empty(), "not extracted again");
    }

    /// The extraction another session started again is the one that counts.
    #[test]
    fn a_failure_is_not_recorded_while_another_session_extracts() {
        let state = tempfile::tempdir().unwrap();
        let s = Store::new(state.path());
        let c = Candidate {
            root: "bags".into(),
            path: "a.mcap".into(),
            kind: RecordingKind::Mcap,
            size: 10,
            mtime_ns: 5,
            dbc: None,
        };
        let other = FileLock::acquire(&s.lock_path(&c)).unwrap();
        s.record_failure(&c, "killed").unwrap();
        assert!(!s.current_dir(&c).exists());
        drop(other);
        s.record_failure(&c, "killed").unwrap();
        assert!(s.current_dir(&c).join("error.txt").is_file());
    }

    /// Two installed versions on one store: the older one keeps its hands off.
    #[tokio::test]
    async fn an_older_version_leaves_a_newer_extraction_alone() {
        let state = tempfile::tempdir().unwrap();
        let s = Store::new(state.path());
        let c = Candidate {
            root: "bags".into(),
            path: "a.mcap".into(),
            kind: RecordingKind::Mcap,
            size: 10,
            mtime_ns: 5,
            dbc: None,
        };
        let root = Root {
            name: "bags".into(),
            path: state.path().join("bags"),
            include: vec![],
            exclude: vec![],
            origin: wb_core::config::Origin::Default,
        };
        s.write_candidates(std::slice::from_ref(&c)).unwrap();
        let other = s.current_dir(&c).with_file_name("0123456789abcdef");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("error.txt"), "x").unwrap();

        // Without a version, or with an older one, it is replaced.
        assert_eq!(s.pending(Duration::ZERO).len(), 1);
        std::fs::write(other.join(VERSION_FILE), "1").unwrap();
        assert_eq!(s.pending(Duration::ZERO).len(), 1);

        let newer = (EXTRACTOR_VERSION + 1).to_string();
        std::fs::write(other.join(VERSION_FILE), newer).unwrap();
        assert!(s.pending(Duration::ZERO).is_empty());
        assert_eq!(ingest(&s, &root, &c).await.unwrap(), Outcome::Newer);
        s.record_failure(&c, "killed").unwrap();
        assert!(other.is_dir() && !s.current_dir(&c).exists());
        let row = s.rows().remove(0);
        assert_eq!(row.status, Status::Failed);
        assert!(row.error.unwrap().contains("update this one"));

        // An older version's result gives way, and the new one says who wrote it.
        std::fs::write(other.join(VERSION_FILE), "1").unwrap();
        let outcome = ingest(&s, &root, &c).await.unwrap();
        assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
        assert!(!other.exists());
        let version = std::fs::read_to_string(s.current_dir(&c).join(VERSION_FILE)).unwrap();
        assert_eq!(version, EXTRACTOR_VERSION.to_string());
    }
}
