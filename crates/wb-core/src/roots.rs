//! Data roots: the folders Wise Bucket is allowed to read.
//!
//! Nothing outside a root can ever be attached. Roots are declared by the
//! engineer (CLI or config files); there is deliberately no MCP tool to add one.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::config::{EffectiveConfig, Origin, RootDecl, RootSpec};
use crate::error::{ErrorKind, Result, WbError, err};
use crate::paths;

/// Maximum length of a root name.
pub const MAX_NAME_LEN: usize = 32;

/// A validated root.
#[derive(Debug, Clone, Serialize)]
pub struct Root {
    pub name: String,
    /// Canonical absolute path.
    pub path: PathBuf,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub origin: Origin,
}

/// Validates a root name.
pub fn validate_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(err(
            ErrorKind::RootInvalid,
            format!(
                "invalid root name {name:?}: use lowercase letters, digits, '-' and '_', starting with a letter or digit, at most {MAX_NAME_LEN} characters"
            ),
        ))
    }
}

/// Resolves one declaration to a canonical, existing directory.
pub fn resolve_decl(decl: &RootDecl) -> Result<Root> {
    let spec = &decl.spec;
    validate_name(&spec.name)?;
    let joined = paths::absolutize(&spec.path, &decl.base_dir);
    let canonical = dunce::canonicalize(&joined).map_err(|e| {
        err(
            ErrorKind::RootInvalid,
            format!(
                "root {:?}: {} is not accessible: {e}",
                spec.name,
                joined.display()
            ),
        )
    })?;
    if !canonical.is_dir() {
        return Err(err(
            ErrorKind::RootInvalid,
            format!(
                "root {:?}: {} is not a directory",
                spec.name,
                canonical.display()
            ),
        ));
    }
    std::fs::read_dir(&canonical).map_err(|e| {
        err(
            ErrorKind::RootInvalid,
            format!(
                "root {:?}: {} is not readable: {e}",
                spec.name,
                canonical.display()
            ),
        )
    })?;
    Ok(Root {
        name: spec.name.clone(),
        path: canonical,
        include: spec.include.clone(),
        exclude: spec.exclude.clone(),
        origin: decl.origin.clone(),
    })
}

/// Outcome of validating all declared roots.
#[derive(Debug, Default)]
pub struct RootSet {
    pub roots: Vec<Root>,
    /// Problems, each tied to a root name when possible.
    pub problems: Vec<(Option<String>, WbError)>,
}

impl RootSet {
    pub fn get(&self, name: &str) -> Option<&Root> {
        self.roots.iter().find(|r| r.name == name)
    }
}

/// Validates every declared root: names, paths, duplicates and overlaps.
///
/// Invalid roots are reported in [`RootSet::problems`] and left out, so one bad
/// entry never disables the others.
pub fn resolve(cfg: &EffectiveConfig) -> RootSet {
    resolve_decls(&cfg.roots)
}

pub fn resolve_decls(decls: &[RootDecl]) -> RootSet {
    let mut set = RootSet::default();
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for decl in decls {
        *names.entry(decl.spec.name.clone()).or_default() += 1;
    }
    for decl in decls {
        let name = decl.spec.name.clone();
        if names[&name] > 1 {
            set.problems.push((
                Some(name.clone()),
                err(
                    ErrorKind::RootDuplicateName,
                    format!("root name {name:?} is declared {} times", names[&name]),
                ),
            ));
            continue;
        }
        match resolve_decl(decl) {
            Ok(root) => set.roots.push(root),
            Err(e) => set.problems.push((Some(name), e)),
        }
    }
    // Overlaps: drop both sides so the boundary stays unambiguous.
    let mut overlapping = vec![false; set.roots.len()];
    for i in 0..set.roots.len() {
        for j in (i + 1)..set.roots.len() {
            let (a, b) = (&set.roots[i], &set.roots[j]);
            if paths::is_within(&a.path, &b.path) || paths::is_within(&b.path, &a.path) {
                overlapping[i] = true;
                overlapping[j] = true;
                set.problems.push((
                    Some(a.name.clone()),
                    err(
                        ErrorKind::RootOverlap,
                        format!(
                            "roots {:?} ({}) and {:?} ({}) overlap",
                            a.name,
                            a.path.display(),
                            b.name,
                            b.path.display()
                        ),
                    ),
                ));
            }
        }
    }
    let mut i = 0;
    set.roots.retain(|_| {
        let keep = !overlapping[i];
        i += 1;
        keep
    });
    set
}

/// Checks that a new root would be valid next to the existing ones.
pub fn check_new_root(existing: &[RootDecl], new: RootDecl) -> Result<Root> {
    let mut all = existing.to_vec();
    let name = new.spec.name.clone();
    all.push(new);
    let set = resolve_decls(&all);
    if let Some((_, e)) = set.problems.into_iter().find(|(n, e)| {
        n.as_deref() == Some(&name)
            || e.kind() == ErrorKind::RootOverlap && e.message().contains(&format!("{name:?}"))
    }) {
        return Err(e);
    }
    set.roots
        .into_iter()
        .find(|r| r.name == name)
        .ok_or_else(|| err(ErrorKind::Internal, "new root missing after validation"))
}

/// A reference to a path inside a root: `name:relative/path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRef {
    pub root: String,
    pub rel: PathBuf,
}

impl RootRef {
    pub fn parse(s: &str) -> Result<Self> {
        let (root, rel) = s.split_once(':').ok_or_else(|| {
            err(
                ErrorKind::OutsideRoots,
                format!("{s:?} is not a root reference (expected name:relative/path)"),
            )
        })?;
        validate_name(root)?;
        let rel = PathBuf::from(rel.trim_start_matches('/'));
        if rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(err(
                ErrorKind::OutsideRoots,
                format!("{s:?} must stay inside the root"),
            ));
        }
        Ok(Self {
            root: root.to_string(),
            rel,
        })
    }

    /// Resolves against the root set, refusing anything that escapes the root (symlinks included).
    pub fn resolve(&self, set: &RootSet) -> Result<PathBuf> {
        let root = set.get(&self.root).ok_or_else(|| {
            err(
                ErrorKind::OutsideRoots,
                format!("no root named {:?}", self.root),
            )
        })?;
        let p = dunce::canonicalize(root.path.join(&self.rel)).map_err(|e| {
            err(
                ErrorKind::OutsideRoots,
                format!("{}:{}: {e}", self.root, self.rel.display()),
            )
        })?;
        if !paths::is_within(&p, &root.path) {
            return Err(err(
                ErrorKind::OutsideRoots,
                format!(
                    "{}:{} resolves outside the root",
                    self.root,
                    self.rel.display()
                ),
            ));
        }
        Ok(p)
    }
}

/// Finds which root contains an absolute path and returns the root reference.
pub fn locate(set: &RootSet, path: &Path) -> Result<RootRef> {
    let p = dunce::canonicalize(path)
        .map_err(|e| err(ErrorKind::OutsideRoots, format!("{}: {e}", path.display())))?;
    for r in &set.roots {
        if paths::is_within(&p, &r.path) {
            let rel = p
                .strip_prefix(&r.path)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| {
                    // Case-insensitive match with different case: fall back to component count.
                    p.components().skip(r.path.components().count()).collect()
                });
            return Ok(RootRef {
                root: r.name.clone(),
                rel,
            });
        }
    }
    Err(err(
        ErrorKind::OutsideRoots,
        format!("{} is not inside any configured root", p.display()),
    ))
}

/// Kind of recording found in a data root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingKind {
    /// A rosbag2 folder: `metadata.yaml` plus `.mcap` or `.db3` splits.
    Rosbag2,
    Mcap,
    /// A rosbag2 SQLite file outside a rosbag2 folder.
    Db3,
    Ulog,
    Csv,
    JsonLines,
    Parquet,
    ArrowIpc,
    /// A MAVLink telemetry log (`.tlog`): timestamped MAVLink 1/2 frames.
    Tlog,
    /// An NMEA 0183 log (`.nmea`): one sentence per line.
    Nmea0183,
    /// An NMEA 2000 capture in canboat's PLAIN/FAST text format (`.raw`).
    Nmea2000,
    /// A ROS 1 bag (`.bag`, or `.bag.active` when the recorder never closed it).
    Ros1Bag,
    /// An ArduPilot DataFlash log (`.bin`).
    ArdupilotBin,
    /// A Vector CAN log in text (`.asc`).
    CanAsc,
    /// A Vector CAN log in binary (`.blf`).
    CanBlf,
    /// A CAN log written by Linux's `candump -l` or `-L` (`.log`).
    CanCandump,
    /// An ASAM MDF4 file (`.mf4`).
    Mdf4,
}

impl RecordingKind {
    /// Whether Wise Bucket can extract this kind into the store.
    pub fn supported(self) -> bool {
        true
    }

    /// Plural label for summaries.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rosbag2 => "rosbag2 folders",
            Self::Mcap => "MCAP",
            Self::Db3 => "rosbag2 SQLite",
            Self::Ulog => "ULog",
            Self::Csv => "CSV",
            Self::JsonLines => "JSON Lines",
            Self::Parquet => "Parquet",
            Self::ArrowIpc => "Arrow IPC",
            Self::Tlog => "MAVLink tlog",
            Self::Nmea0183 => "NMEA 0183 logs",
            Self::Nmea2000 => "NMEA 2000 captures",
            Self::Ros1Bag => "ROS 1 bags",
            Self::ArdupilotBin => "ArduPilot logs",
            Self::CanAsc => "CAN ASC logs",
            Self::CanBlf => "CAN BLF logs",
            Self::CanCandump => "candump logs",
            Self::Mdf4 => "MDF4 files",
        }
    }
}

/// A recording found in a data root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Name of the data root.
    pub root: String,
    /// Path relative to the root (a folder for a rosbag2 recording).
    pub path: PathBuf,
    pub kind: RecordingKind,
    /// Size in bytes (all splits for a rosbag2 folder).
    pub size: u64,
    /// Latest modification time, in nanoseconds since the Unix epoch.
    pub mtime_ns: i64,
    /// The DBC files of a CAN log (`None` for other recordings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dbc: Option<DbcChoice>,
}

/// A DBC file for a CAN log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbcFile {
    pub path: PathBuf,
    /// As notes show it: `root:path` inside a root, else the absolute path.
    pub shown: String,
    /// The channel it decodes, as the log numbers it; every channel when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u16>,
}

/// Which DBC files decode a CAN log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbcChoice {
    /// What the engineer confirmed (context key `dbc`); empty for `none`.
    Confirmed(Vec<DbcFile>),
    /// Not confirmed yet: the `.dbc` files next to the log, else in its nearest parent
    /// folder inside the root.
    Nearby(Vec<DbcFile>),
}

impl DbcChoice {
    pub fn files(&self) -> &[DbcFile] {
        match self {
            Self::Confirmed(f) | Self::Nearby(f) => f,
        }
    }
}

/// How a note shows `path`: `root:path` when a root holds it.
fn shown(set: &RootSet, path: &Path) -> String {
    set.roots
        .iter()
        .find_map(|r| {
            let rel = path.strip_prefix(&r.path).ok()?;
            Some(format!("{}:{}", r.name, rel.display()))
        })
        .unwrap_or_else(|| path.display().to_string())
}

/// The DBC files of the CAN log `c`. `dbc` is the context key: `none`, or files separated
/// by `;`, each `[<channel>=]<root:path or absolute path>`. Without it, the `.dbc` files
/// next to the log, else in its nearest parent folder inside the root.
pub fn dbc_choice(set: &RootSet, root: &Root, c: &Candidate, dbc: Option<&str>) -> DbcChoice {
    if let Some(value) = dbc {
        if value.trim().eq_ignore_ascii_case("none") {
            return DbcChoice::Confirmed(Vec::new());
        }
        let files = value
            .split(';')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|item| {
                let (channel, spec) = match item.split_once('=') {
                    Some((ch, spec)) if ch.trim().parse::<u16>().is_ok() => {
                        (ch.trim().parse().ok(), spec.trim())
                    }
                    _ => (None, item),
                };
                let path = if Path::new(spec).is_absolute() {
                    // Roots are stored resolved (`/var` is `/private/var` on macOS).
                    std::fs::canonicalize(spec).unwrap_or_else(|_| PathBuf::from(spec))
                } else {
                    match RootRef::parse(spec) {
                        Ok(rr) => set
                            .get(&rr.root)
                            .map_or(root.path.join(spec), |r| r.path.join(&rr.rel)),
                        Err(_) => root.path.join(spec),
                    }
                };
                DbcFile {
                    shown: shown(set, &path),
                    path,
                    channel,
                }
            })
            .collect();
        return DbcChoice::Confirmed(files);
    }
    let log = root.path.join(&c.path);
    let mut dir = log.parent();
    while let Some(d) = dir {
        let mut found: Vec<PathBuf> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("dbc"))
            })
            .collect();
        if !found.is_empty() {
            found.sort();
            return DbcChoice::Nearby(
                found
                    .into_iter()
                    .map(|path| DbcFile {
                        shown: shown(set, &path),
                        path,
                        channel: None,
                    })
                    .collect(),
            );
        }
        if d == root.path {
            break;
        }
        dir = d.parent();
    }
    DbcChoice::Nearby(Vec::new())
}

/// Attaches its DBC choice to a CAN log: the DBC files count in its size and time, so
/// editing one extracts the log again.
pub fn with_dbc(set: &RootSet, root: &Root, mut c: Candidate, dbc: Option<&str>) -> Candidate {
    if !matches!(
        c.kind,
        RecordingKind::CanAsc | RecordingKind::CanBlf | RecordingKind::CanCandump
    ) {
        return c;
    }
    let choice = dbc_choice(set, root, &c, dbc);
    for f in choice.files() {
        if let Ok(meta) = std::fs::metadata(&f.path) {
            c.size += meta.len();
            c.mtime_ns = c.mtime_ns.max(mtime_ns(&meta));
        }
    }
    c.dbc = Some(choice);
    c
}

/// The recordings found in a root.
#[derive(Debug, Clone, Default)]
pub struct Walk {
    pub candidates: Vec<Candidate>,
    /// Files that are not recordings.
    pub other: u64,
    /// `true` if the walk stopped early (entry or time limit).
    pub truncated: bool,
}

/// How many recordings of each kind a root holds.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CandidateCounts {
    #[serde(flatten)]
    pub by_kind: BTreeMap<RecordingKind, u64>,
    pub other: u64,
    /// `true` if the scan stopped early (entry or time limit).
    pub truncated: bool,
}

impl CandidateCounts {
    /// Number of recordings, readable or not.
    pub fn total(&self) -> u64 {
        self.by_kind.values().sum()
    }

    pub fn get(&self, kind: RecordingKind) -> u64 {
        self.by_kind.get(&kind).copied().unwrap_or(0)
    }

    /// Human summary, e.g. `37 recordings (31 MCAP, 6 rosbag2 folders)`.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .by_kind
            .iter()
            .map(|(k, n)| format!("{n} {}", k.label()))
            .collect();
        format!(
            "{} recording(s){}{}",
            self.total(),
            if parts.is_empty() {
                String::new()
            } else {
                format!(" ({})", parts.join(", "))
            },
            if self.truncated {
                ", scan stopped early"
            } else {
                ""
            }
        )
    }
}

impl From<&Walk> for CandidateCounts {
    fn from(w: &Walk) -> Self {
        let mut by_kind = BTreeMap::new();
        for c in &w.candidates {
            *by_kind.entry(c.kind).or_default() += 1;
        }
        Self {
            by_kind,
            other: w.other,
            truncated: w.truncated,
        }
    }
}

/// Kind of a loose file, from its extension (case-insensitive). The generic `.bin`, `.log`
/// and `.asc` are also checked by their first bytes, so firmware images and PGP
/// signatures are not taken for logs.
fn kind_of(path: &Path) -> Option<RecordingKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mcap" => RecordingKind::Mcap,
        "db3" => RecordingKind::Db3,
        "ulg" => RecordingKind::Ulog,
        "csv" => RecordingKind::Csv,
        "jsonl" | "ndjson" => RecordingKind::JsonLines,
        "parquet" => RecordingKind::Parquet,
        "arrow" | "feather" | "ipc" => RecordingKind::ArrowIpc,
        "tlog" => RecordingKind::Tlog,
        "nmea" => RecordingKind::Nmea0183,
        "raw" if canboat_plain(path) => RecordingKind::Nmea2000,
        "bag" => RecordingKind::Ros1Bag,
        // A bag `rosbag record` never closed: it crashed, or is still recording.
        "active"
            if path
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".bag.active") =>
        {
            RecordingKind::Ros1Bag
        }
        "blf" => RecordingKind::CanBlf,
        "log" | "candump" if candump(path) => RecordingKind::CanCandump,
        "mf4" => RecordingKind::Mdf4,
        // A DataFlash log starts with its first FMT message: A3 95 80.
        "bin" if starts_with(path, &[0xA3, 0x95, 0x80]) => RecordingKind::ArdupilotBin,
        "asc" if starts_with(path, b"date ") => RecordingKind::CanAsc,
        _ => return None,
    })
}

/// The first line of the file at `path` that is neither empty nor a comment (`#`), within
/// its first 4 KiB.
fn first_line(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_end(&mut head))
        .ok()?;
    String::from_utf8_lossy(&head)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
}

/// Whether the file at `path` starts with a line of a candump log:
/// `(<seconds>.<fraction>) <interface> <hex identifier>#<frame>`.
fn candump(path: &Path) -> bool {
    let Some(line) = first_line(path) else {
        return false;
    };
    let mut words = line.split_whitespace();
    let time = words
        .next()
        .and_then(|w| w.strip_prefix('(')?.strip_suffix(')')?.split_once('.'));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let id = words.nth(1).and_then(|w| w.split_once('#'));
    time.is_some_and(|(s, f)| digits(s) && digits(f))
        && id.is_some_and(|(id, _)| {
            matches!(id.len(), 3 | 8) && id.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// Whether the first line of the file at `path` that is not a comment is a frame in
/// canboat's PLAIN format: `<date>T<time>,<prio>,<pgn>,<src>,<dst>,<length>,<bytes>…`.
fn canboat_plain(path: &Path) -> bool {
    let Some(line) = first_line(path) else {
        return false;
    };
    let parts: Vec<&str> = line.split(',').collect();
    let date = parts[0].as_bytes();
    parts.len() >= 7
        && date.len() >= 10
        && date[..4].iter().all(u8::is_ascii_digit)
        && date[4] == b'-'
        && parts[1..6]
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether the file at `path` starts with `magic` (ASCII case ignored).
fn starts_with(path: &Path, magic: &[u8]) -> bool {
    use std::io::Read;
    let mut head = vec![0; magic.len()];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head.eq_ignore_ascii_case(magic)
}

fn globset(patterns: &[String]) -> GlobSet {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        // Invalid patterns are ignored here; `doctor` would be the place to report them.
        if let Ok(g) = Glob::new(p) {
            b.add(g);
        }
    }
    b.build().unwrap_or_else(|_| GlobSet::empty())
}

fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

/// Lists the recordings in a root, without following symlinks, applying its
/// `include`/`exclude` globs (matched against file paths relative to the root; a
/// rosbag2 folder is matched through its `metadata.yaml`).
pub fn candidates(root: &Root, max_entries: u64, max_time: Duration) -> Walk {
    let include = globset(&root.include);
    let exclude = globset(&root.exclude);
    let wanted =
        |rel: &Path| (root.include.is_empty() || include.is_match(rel)) && !exclude.is_match(rel);
    let start = Instant::now();
    let mut walk = Walk::default();
    let mut seen = 0u64;
    let mut stack = vec![root.path.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            seen += 1;
            if seen > max_entries || start.elapsed() > max_time {
                walk.truncated = true;
                return walk;
            }
            let Ok(ft) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                if !name.starts_with('.') {
                    stack.push(entry.path());
                }
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                files.push((name, meta));
            }
        }
        let rel_dir = dir.strip_prefix(&root.path).unwrap_or(&dir).to_path_buf();
        // A rosbag2 folder (metadata.yaml + .mcap/.db3 splits) is one recording.
        if files.iter().any(|(f, _)| f == "metadata.yaml") {
            // Globs describe files: a rosbag2 folder is matched through its metadata.yaml.
            if wanted(&rel_dir.join("metadata.yaml")) {
                walk.candidates.push(Candidate {
                    root: root.name.clone(),
                    path: rel_dir,
                    kind: RecordingKind::Rosbag2,
                    size: files.iter().map(|(_, m)| m.len()).sum(),
                    mtime_ns: files.iter().map(|(_, m)| mtime_ns(m)).max().unwrap_or(0),
                    dbc: None,
                });
            }
            continue;
        }
        for (name, meta) in files {
            let rel = rel_dir.join(&name);
            let kind = kind_of(&dir.join(&name));
            match kind {
                Some(kind) if wanted(&rel) => walk.candidates.push(Candidate {
                    root: root.name.clone(),
                    path: rel,
                    kind,
                    size: meta.len(),
                    mtime_ns: mtime_ns(&meta),
                    dbc: None,
                }),
                Some(_) => {}
                None => walk.other += 1,
            }
        }
    }
    walk
}

/// The recording at `rel` inside a root (a file, or a rosbag2 folder), if it is one.
pub fn candidate(root: &Root, rel: &Path) -> Option<Candidate> {
    let abs = root.path.join(rel);
    let meta = std::fs::metadata(&abs).ok()?;
    let (kind, size, mtime) = if meta.is_dir() {
        let files: Vec<std::fs::Metadata> = std::fs::read_dir(&abs)
            .ok()?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.metadata().ok())
            .collect();
        if !abs.join("metadata.yaml").is_file() {
            return None;
        }
        (
            RecordingKind::Rosbag2,
            files.iter().map(|m| m.len()).sum(),
            files.iter().map(mtime_ns).max().unwrap_or(0),
        )
    } else {
        (kind_of(&abs)?, meta.len(), mtime_ns(&meta))
    };
    Some(Candidate {
        root: root.name.clone(),
        path: rel.to_path_buf(),
        kind,
        size,
        mtime_ns: mtime,
        dbc: None,
    })
}

/// Counts the recordings in a root (see [`candidates`]).
pub fn count_candidates(root: &Root, max_entries: u64, max_time: Duration) -> CandidateCounts {
    CandidateCounts::from(&candidates(root, max_entries, max_time))
}

/// Convenience: build a [`RootDecl`] for a user-config root.
pub fn user_decl(spec: RootSpec, cfg: &EffectiveConfig) -> RootDecl {
    RootDecl {
        spec,
        origin: Origin::UserConfig(cfg.user_config_path.value.clone()),
        base_dir: std::env::current_dir().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(name: &str, path: &Path, base: &Path) -> RootDecl {
        RootDecl {
            spec: RootSpec {
                name: name.into(),
                path: path.to_path_buf(),
                include: vec![],
                exclude: vec![],
            },
            origin: Origin::Default,
            base_dir: base.to_path_buf(),
        }
    }

    #[test]
    fn names() {
        for ok in ["bags", "nas-flights", "a1", "x_y"] {
            validate_name(ok).unwrap();
        }
        for bad in ["", "Bags", "-x", "a b", "é", &"x".repeat(33)] {
            assert_eq!(
                validate_name(bad).unwrap_err().kind(),
                ErrorKind::RootInvalid,
                "{bad}"
            );
        }
    }

    #[test]
    fn overlap_is_rejected_and_both_dropped() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("a/b")).unwrap();
        std::fs::create_dir_all(d.path().join("c")).unwrap();
        let set = resolve_decls(&[
            decl("outer", &d.path().join("a"), d.path()),
            decl("inner", &d.path().join("a/b"), d.path()),
            decl("other", &d.path().join("c"), d.path()),
        ]);
        assert_eq!(
            set.roots
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            vec!["other"]
        );
        assert!(
            set.problems
                .iter()
                .any(|(_, e)| e.kind() == ErrorKind::RootOverlap)
        );
    }

    #[test]
    fn duplicates_and_missing_paths() {
        let d = tempfile::tempdir().unwrap();
        let set = resolve_decls(&[
            decl("x", d.path(), d.path()),
            decl("x", d.path(), d.path()),
            decl("gone", &d.path().join("nope"), d.path()),
        ]);
        assert!(set.roots.is_empty());
        assert_eq!(
            set.problems
                .iter()
                .filter(|(_, e)| e.kind() == ErrorKind::RootDuplicateName)
                .count(),
            2
        );
        assert!(
            set.problems
                .iter()
                .any(|(_, e)| e.kind() == ErrorKind::RootInvalid)
        );
    }

    #[test]
    fn root_refs_cannot_escape() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("bags/run1")).unwrap();
        std::fs::create_dir_all(d.path().join("secret")).unwrap();
        let set = resolve_decls(&[decl("bags", &d.path().join("bags"), d.path())]);
        let p = RootRef::parse("bags:run1").unwrap().resolve(&set).unwrap();
        assert!(p.ends_with("run1"));
        assert!(RootRef::parse("bags:../secret").is_err());
        assert_eq!(
            RootRef::parse("nope:x")
                .unwrap()
                .resolve(&set)
                .unwrap_err()
                .kind(),
            ErrorKind::OutsideRoots
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("secret"), d.path().join("bags/escape"))
                .unwrap();
            assert_eq!(
                RootRef::parse("bags:escape")
                    .unwrap()
                    .resolve(&set)
                    .unwrap_err()
                    .kind(),
                ErrorKind::OutsideRoots
            );
        }
        let r = locate(&set, &d.path().join("bags/run1")).unwrap();
        assert_eq!(
            r,
            RootRef {
                root: "bags".into(),
                rel: "run1".into()
            }
        );
        assert_eq!(
            locate(&set, &d.path().join("secret")).unwrap_err().kind(),
            ErrorKind::OutsideRoots
        );
    }

    #[test]
    fn finds_recordings_with_globs() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::create_dir_all(r.join("run1")).unwrap();
        std::fs::write(r.join("run1/metadata.yaml"), "").unwrap();
        std::fs::write(r.join("run1/run1_0.mcap"), "abc").unwrap();
        std::fs::write(r.join("loose.MCAP"), "").unwrap();
        std::fs::write(r.join("old.bag"), "").unwrap();
        std::fs::write(r.join("flight.ulg"), "").unwrap();
        std::fs::write(r.join("bench.csv"), "").unwrap();
        std::fs::write(r.join("notes.txt"), "").unwrap();
        std::fs::create_dir_all(r.join("tmp")).unwrap();
        std::fs::write(r.join("tmp/scratch.csv"), "").unwrap();
        let set = resolve_decls(&[decl("bags", r, r)]);
        let mut root = set.roots[0].clone();
        let c = count_candidates(&root, 10_000, Duration::from_secs(5));
        use RecordingKind::*;
        assert_eq!(
            [Rosbag2, Mcap, Ros1Bag, Ulog, Csv].map(|k| c.get(k)),
            [1, 1, 1, 1, 2]
        );
        assert_eq!((c.total(), c.other, c.truncated), (6, 1, false));
        let w = candidates(&root, 10_000, Duration::from_secs(5));
        let bag = w.candidates.iter().find(|c| c.kind == Rosbag2).unwrap();
        assert_eq!((bag.path.as_path(), bag.size), (Path::new("run1"), 3));
        assert!(bag.mtime_ns > 0);
        assert_eq!(candidate(&root, Path::new("run1")).as_ref(), Some(bag));
        assert_eq!(candidate(&root, Path::new("bench.csv")).unwrap().kind, Csv);
        assert!(candidate(&root, Path::new("notes.txt")).is_none());
        assert!(candidate(&root, Path::new("tmp")).is_none());

        root.exclude = vec!["tmp/**".into()];
        assert_eq!(
            count_candidates(&root, 10_000, Duration::from_secs(5)).get(Csv),
            1
        );
        root.exclude.clear();
        root.include = vec!["**/*.csv".into()];
        let c = count_candidates(&root, 10_000, Duration::from_secs(5));
        assert_eq!((c.total(), c.get(Csv)), (2, 2));
        root.include = vec!["**/metadata.yaml".into()];
        let c = count_candidates(&root, 10_000, Duration::from_secs(5));
        assert_eq!((c.total(), c.get(Rosbag2)), (1, 1));
        assert!(count_candidates(&root, 2, Duration::from_secs(5)).truncated);
    }

    #[test]
    fn dbc_choice_of_a_can_log() {
        let d = tempfile::tempdir().unwrap();
        let (logs, other) = (d.path().join("logs"), d.path().join("other"));
        for dir in [logs.join("run1/a"), logs.join("run2"), other.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for f in ["run1/a/bus.asc", "run2/bus.blf"] {
            std::fs::write(logs.join(f), "date x\n").unwrap();
        }
        for f in ["run1/body.dbc", "run1/powertrain.DBC", "run2/notes.txt"] {
            std::fs::write(logs.join(f), "").unwrap();
        }
        std::fs::write(other.join("vehicle.dbc"), "VERSION").unwrap();
        let set = resolve_decls(&[decl("logs", &logs, &logs), decl("other", &other, &other)]);
        let root = set.get("logs").unwrap().clone();
        let log = |rel: &str| candidate(&root, Path::new(rel)).unwrap();
        let shown = |c: &DbcChoice| -> Vec<(Option<u16>, String)> {
            c.files()
                .iter()
                .map(|f| (f.channel, f.shown.clone()))
                .collect()
        };

        // Not confirmed: the nearest folder with DBC files, up to the root.
        let c = dbc_choice(&set, &root, &log("run1/a/bus.asc"), None);
        assert!(matches!(c, DbcChoice::Nearby(_)));
        assert_eq!(
            shown(&c),
            [
                (None, "logs:run1/body.dbc".into()),
                (None, "logs:run1/powertrain.DBC".into())
            ]
        );
        assert_eq!(
            dbc_choice(&set, &root, &log("run2/bus.blf"), None),
            DbcChoice::Nearby(vec![])
        );

        // Confirmed: root:path or absolute, bound to a channel or not; or none.
        let abs = other.join("vehicle.dbc");
        let value = format!("1=logs:run1/body.dbc; 2 = {}", abs.display());
        let c = dbc_choice(&set, &root, &log("run2/bus.blf"), Some(&value));
        assert!(matches!(c, DbcChoice::Confirmed(_)));
        assert_eq!(
            shown(&c),
            [
                (Some(1), "logs:run1/body.dbc".into()),
                (Some(2), "other:vehicle.dbc".into())
            ]
        );
        assert_eq!(c.files()[1].path, abs.canonicalize().unwrap());
        let c = dbc_choice(&set, &root, &log("run2/bus.blf"), Some("NONE"));
        assert_eq!(c, DbcChoice::Confirmed(vec![]));

        // Only CAN logs get a choice; its DBC files count in the log's size.
        let c = with_dbc(&set, &root, log("run2/bus.blf"), Some(&value));
        assert_eq!(c.size, 7 + 7);
        std::fs::write(logs.join("run2/data.csv"), "t\n").unwrap();
        assert_eq!(with_dbc(&set, &root, log("run2/data.csv"), None).dbc, None);
    }

    #[test]
    fn formats_are_recognized_by_content() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let files: [(&str, &[u8], Option<RecordingKind>); 13] = [
            (
                "flight.BIN",
                &[0xA3, 0x95, 0x80, 0x80],
                Some(RecordingKind::ArdupilotBin),
            ),
            ("firmware.bin", &[0x7F, 0x45, 0x4C, 0x46], None),
            (
                "bus.asc",
                b"date Sam Sep 30 15:06:13.191 2017\n",
                Some(RecordingKind::CanAsc),
            ),
            (
                "release.tar.gz.asc",
                b"-----BEGIN PGP SIGNATURE-----\n",
                None,
            ),
            ("bus.blf", b"LOGG", Some(RecordingKind::CanBlf)),
            ("bench.mf4", b"MDF     4.10", Some(RecordingKind::Mdf4)),
            ("bus.dbc", b"VERSION \"\"", None),
            (
                "boat.raw",
                b"# PLAIN\n2020-08-22T13:52:36.950Z,2,130306,33,255,8,b7,3a,04,28,9e,fa,ff,ff\n",
                Some(RecordingKind::Nmea2000),
            ),
            (
                "candump-2026-12-27_101500.log",
                b"(1785908025.329696) can0 09F80110#A0BB70233127BC0E\n",
                Some(RecordingKind::CanCandump),
            ),
            ("server.log", b"(12.5) worker started #3\n", None),
            // What macOS adds next to a file in a zip.
            ("._bus.log", &[0, 5, 0x16, 7, 0, 2, 0, 0], None),
            ("image.raw", &[0, 0, 1, 0, 0xFF, 0xFF], None),
            ("empty.bin", b"", None),
        ];
        for (name, bytes, kind) in files {
            std::fs::write(r.join(name), bytes).unwrap();
            assert_eq!(kind_of(&r.join(name)), kind, "{name}");
        }
        let set = resolve_decls(&[decl("logs", r, r)]);
        let c = count_candidates(&set.roots[0], 10_000, Duration::from_secs(5));
        assert_eq!((c.total(), c.other), (6, 7));
    }
}
