//! What is least usual in a recording, against its peers: the recordings of the same
//! machine, or of the same kind of machine when none is named.
//!
//! Each recording gives a set of yes/no facts, from what extraction already keeps in
//! `recording.json`: a stream silent while the others recorded, one that is
//! missing, a kind of log message, a mode. The facts fewest peers share come first, with
//! their count. Nothing here knows a format or a stream by name, and nothing is stored: the
//! counts are made per query, so they follow the recordings and `note` at once.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use wb_core::context::Context;

use crate::checks::{Silence, duration, time};
use crate::states::{self, State};
use crate::store::{RecordingMeta, Row};

/// A fact is rare when at most this share of the peers has it. So nothing is among fewer
/// than 50.
const RARE: f64 = 0.02;
/// Facts named in a note, at most.
const SHOWN: usize = 5;
/// …and in at most this many characters, whatever the length of the streams' names. The first
/// one is always given.
const LENGTH: usize = 400;
/// Characters of the errors quoted after them, at most: those left out, then those most
/// peers log too. The first one is always given.
const ERRORS_LENGTH: usize = 200;
/// Streams named in one fact, at most.
const NAMES: usize = 3;
/// Share of the peers in which a state must be constant for its change to be told, and how
/// many of them: after 10 recordings without a change, it may still change in 30% of all.
const CONSTANT: f64 = 0.8;
const CONSTANT_IN: usize = 10;
/// States that change this close together make one fact.
const TOGETHER: i64 = 1_000_000_000;
/// Properties that name the machine: its recordings are peers whatever they record.
const MACHINE: [&str; 1] = ["sys_uuid"];
/// Properties that name a model.
const MODEL: [&str; 1] = ["ver_hw"];

/// A kind of warning or error a recording logged: its text without the numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogKind {
    pub stream: String,
    pub level: String,
    /// An error or worse, not a warning.
    pub error: bool,
    pub template: String,
    /// The first message of this kind, and when.
    pub first: String,
    pub at_ns: i64,
    pub n: u64,
}

/// A log message without its numbers: `RTT too high: 12 ms` → `RTT too high: # ms`.
pub fn template(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            out.push(c);
            continue;
        }
        // Digits, then hexadecimal digits or decimals of the same number.
        while chars
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || *c == '.')
        {
            let dot = chars.next() == Some('.');
            if dot && !chars.peek().is_some_and(char::is_ascii_digit) {
                out.push_str("#.");
                break;
            }
        }
        if !out.ends_with("#.") {
            out.push('#');
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Fact {
    /// Silent while most others recorded.
    Silent(String),
    Log(String, String),
    /// Most streams silent at once.
    Paused,
    /// Nothing recorded at all.
    Hole,
    Backwards(String),
    OnOff(String),
    /// Silent until the end while most others recorded.
    Ended(String),
    Missing(String),
    Flat(String),
    Event(String, String),
    /// A field of a stream, constant in most peers, changes.
    Changed(String, String),
}

fn facts(m: &RecordingMeta) -> BTreeSet<Fact> {
    let mut out = BTreeSet::new();
    for s in &m.streams {
        let c = &s.checks;
        let name = || s.name.clone();
        out.extend(c.silence.as_ref().map(|_| Fact::Silent(name())));
        out.extend(c.shared.map(|_| Fact::Paused));
        out.extend(c.ended.as_ref().map(|_| Fact::Ended(name())));
        out.extend(c.on_off.then(|| Fact::OnOff(name())));
        out.extend((c.backwards > 0).then(|| Fact::Backwards(name())));
        out.extend(c.flat.then(|| Fact::Flat(name())));
    }
    out.extend((!m.holes.is_empty()).then_some(Fact::Hole));
    let logs = m.log_kinds.iter();
    out.extend(logs.map(|l| Fact::Log(l.stream.clone(), l.template.clone())));
    let events = m.events.iter();
    out.extend(events.map(|e| Fact::Event(e.kind.clone(), e.name.clone())));
    out
}

/// What makes recordings peers: the same format, and the same machine, model or root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: String,
    key: &'static str,
    value: String,
}

impl Key {
    /// Whether it names the machine. Otherwise peers must also record mostly the same streams.
    fn is_machine(&self) -> bool {
        self.key == "hardware" || MACHINE.contains(&self.key)
    }

    fn label(&self) -> String {
        let Self { kind, key, value } = self;
        let of = if MACHINE.contains(key) || MODEL.contains(key) {
            // The value is in `properties`; a serial number says nothing here.
            format!("{kind} recordings of the same {key}")
        } else {
            format!("{kind} recordings of {key} {value}")
        };
        if self.is_machine() {
            of
        } else {
            format!("{of} with mostly the same streams")
        }
    }
}

/// The keys a recording could be compared by, the closest first.
fn keys(r: &Row, m: &RecordingMeta, context: &Context) -> Vec<Key> {
    let kind = serde_json::to_value(r.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let of = |key, value: &str| Key {
        kind: kind.clone(),
        key,
        value: value.to_string(),
    };
    let property = |key| m.properties.iter().find(|(k, _)| k == key);
    let context = context.of(&r.recording);
    let mut out: Vec<Key> = context
        .get("hardware")
        .map(|h| of("hardware", h))
        .into_iter()
        .collect();
    let named = MACHINE.iter().chain(&MODEL);
    out.extend(named.filter_map(|key| Some(of(key, &property(key)?.1))));
    out.push(of("root", &r.root));
    out
}

/// One recording to compare.
struct Seen<'a> {
    meta: &'a RecordingMeta,
    facts: BTreeSet<Fact>,
    /// Number of its set of streams.
    set: usize,
}

/// A row of the `findings` table: one fact of a recording, and how many peers have it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Finding {
    pub kind: &'static str,
    pub stream: Option<String>,
    /// The same words in every recording that has the fact.
    pub what: Option<String>,
    pub detail: Option<String>,
    pub at_ns: Option<i64>,
    pub ns: Option<i64>,
    pub n: Option<u64>,
    pub in_peers: Option<usize>,
}

/// What comparing a recording with its peers gives.
#[derive(Debug, Clone, Default)]
pub struct Compared {
    /// The first part of its notes: the facts fewest peers share first.
    pub notes: Vec<String>,
    /// All its facts.
    pub findings: Vec<Finding>,
    pub peers: usize,
    /// Which recordings the peers are.
    pub label: String,
}

/// The recordings compared together, and how many have each fact and stream.
struct Peers<'a> {
    label: String,
    n: usize,
    facts: HashMap<&'a Fact, usize>,
    streams: HashMap<&'a str, usize>,
    /// How many have a field (by stream and [`states::id`]) that is not constant.
    varies: HashMap<(&'a str, u32), usize>,
    /// How many have each column that holds a state in one of them.
    columns: HashMap<(&'a str, &'a str), usize>,
}

impl<'a> Peers<'a> {
    fn is_rare(&self, count: usize) -> bool {
        count as f64 <= self.n as f64 * RARE
    }

    fn count_states<I: Iterator<Item = &'a RecordingMeta>>(&mut self, of: impl Fn() -> I) {
        for s in of().flat_map(|m| &m.streams) {
            for x in &s.checks.states {
                self.varies.insert((&s.name, states::id(&x.field)), 0);
                self.columns.insert((&s.name, column(&x.field)), 0);
            }
        }
        for s in of().flat_map(|m| &m.streams) {
            for v in &s.checks.varies {
                if let Some(n) = self.varies.get_mut(&(s.name.as_str(), *v)) {
                    *n += 1;
                }
            }
            for c in &s.columns {
                if let Some(n) = self.columns.get_mut(&(s.name.as_str(), c.as_str())) {
                    *n += 1;
                }
            }
        }
    }

    /// In how many peers a state changes, when it is constant in most.
    fn changing(&self, stream: &str, field: &str) -> Option<usize> {
        let changes = *self.varies.get(&(stream, states::id(field)))?;
        let have = *self.columns.get(&(stream, column(field)))?;
        let constant = have.checked_sub(changes)?;
        (constant >= CONSTANT_IN && constant as f64 >= CONSTANT * have as f64).then_some(changes)
    }
}

/// The column a field is in: `status` for `status.level`.
fn column(field: &str) -> &str {
    field.split('.').next().unwrap_or(field)
}

/// The recordings that share a key, by set of streams.
type Members = BTreeMap<usize, Vec<usize>>;

/// Compares each recording with its peers, in the order of `rows`.
pub fn compare(rows: &[Row], context: &Context) -> Vec<Compared> {
    let mut sets: HashMap<BTreeSet<&str>, usize> = HashMap::new();
    let mut seen: HashMap<usize, Seen> = HashMap::new();
    let mut members: HashMap<Key, Members> = HashMap::new();
    let mut keys_of: Vec<Vec<Key>> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        keys_of.push(Vec::new());
        let Some(meta) = &r.meta else { continue };
        let streams = meta.streams.iter().map(|s| s.name.as_str()).collect();
        let next = sets.len();
        let set = *sets.entry(streams).or_insert(next);
        let facts = facts(meta);
        seen.insert(i, Seen { meta, facts, set });
        keys_of[i] = keys(r, meta, context);
        for k in &keys_of[i] {
            let of = members.entry(k.clone()).or_default();
            of.entry(set).or_default().push(i);
        }
    }
    let mut streams_of: Vec<&BTreeSet<&str>> = vec![&EMPTY; sets.len()];
    for (streams, i) in &sets {
        streams_of[*i] = streams;
    }

    // The sets of streams to compare a recording with, for each key and set.
    let mut alike: HashMap<(&Key, usize), (usize, Vec<usize>)> = HashMap::new();
    let mut compared: HashMap<(&Key, usize), Vec<usize>> = HashMap::new();
    for (i, keys) in keys_of.iter().enumerate() {
        let Some(s) = seen.get(&i) else { continue };
        let mut best: Option<(usize, (&Key, usize))> = None;
        for k in keys {
            // Recordings of a named machine are all alike.
            let of = &members[k];
            let id = (k, if k.is_machine() { usize::MAX } else { s.set });
            let (n, _) = alike.entry(id).or_insert_with(|| {
                let like = |o: &usize| k.is_machine() || overlap(streams_of[s.set], streams_of[*o]);
                let like: Vec<usize> = of.keys().copied().filter(like).collect();
                (like.iter().map(|o| of[o].len()).sum(), like)
            });
            if best.is_none_or(|(most, _)| *n > most) {
                best = Some((*n, id));
            }
            if *n as f64 * RARE >= 1.0 {
                break;
            }
        }
        if let Some((_, id)) = best {
            compared.entry(id).or_default().push(i);
        }
    }

    let mut out = vec![Compared::default(); rows.len()];
    for (id, of) in compared {
        let (n, like) = &alike[&id];
        let mut peers = Peers {
            label: id.0.label(),
            n: *n,
            facts: HashMap::new(),
            streams: HashMap::new(),
            varies: HashMap::new(),
            columns: HashMap::new(),
        };
        if *n > CONSTANT_IN {
            peers.count_states(|| {
                let of = like.iter().flat_map(|set| &members[id.0][set]);
                of.map(|i| seen[i].meta)
            });
        }
        for i in like.iter().flat_map(|set| &members[id.0][set]) {
            let s = &seen[i];
            for f in &s.facts {
                *peers.facts.entry(f).or_default() += 1;
            }
            for name in streams_of[s.set] {
                *peers.streams.entry(name).or_default() += 1;
            }
        }
        for i in of {
            out[i] = compose(&seen[&i], &peers);
        }
    }
    out
}

static EMPTY: BTreeSet<&str> = BTreeSet::new();

/// Whether two recordings share at least half of all their streams.
fn overlap(a: &BTreeSet<&str>, b: &BTreeSet<&str>) -> bool {
    let shared = a.intersection(b).count();
    2 * shared >= a.len() + b.len() - shared
}

/// Rank of a silence among items as shared: missing data comes first.
const SILENCE: u8 = 0;
/// Rank of an error among items as shared.
const ERROR: u8 = 1;

/// One thing a note says.
struct Item {
    /// Peers that have it, this recording included.
    count: usize,
    /// Among equals: silences (the fewest times first, then the longest), errors, warnings…
    rank: (u8, usize, Reverse<i64>),
    text: String,
    /// What else recorded during a silence: left out where room is short.
    witness: Option<String>,
}

impl Item {
    fn full(&self) -> String {
        let parts = std::iter::once(&self.text).chain(&self.witness);
        parts.cloned().collect::<Vec<_>>().join(" ")
    }

    fn is_error(&self) -> bool {
        self.rank.0 == ERROR
    }
}

fn compose(s: &Seen, peers: &Peers) -> Compared {
    let m = s.meta;
    let n = peers.n;
    let missing: Vec<Fact> = peers
        .streams
        .keys()
        .filter(|name| !m.streams.iter().any(|x| x.name == **name))
        .map(|name| Fact::Missing(name.to_string()))
        .collect();
    // The messages of a log are facts already.
    let logs: BTreeSet<&str> = m.log_kinds.iter().map(|l| l.stream.as_str()).collect();
    let streams = m.streams.iter().filter(|x| !logs.contains(x.name.as_str()));
    let changed: HashMap<Fact, usize> = streams
        .flat_map(|x| x.checks.states.iter().map(move |s| (&x.name, &s.field)))
        .filter_map(|(name, field)| {
            let n = peers.changing(name, field)?;
            Some((Fact::Changed(name.clone(), field.clone()), n))
        })
        .collect();
    let count = |f: &Fact| match f {
        Fact::Missing(name) => n - peers.streams[name.as_str()],
        Fact::Changed(..) => changed[f],
        f => peers.facts[f],
    };
    let is_error = |f: &Fact| match f {
        Fact::Log(stream, template) => m
            .log_kinds
            .iter()
            .any(|l| l.error && l.stream == *stream && l.template == *template),
        _ => false,
    };
    let all: Vec<(usize, &Fact)> = s
        .facts
        .iter()
        .chain(&missing)
        .chain(changed.keys())
        .map(|f| (count(f), f))
        // The events have a note of their own: only the rare ones are repeated here.
        .filter(|(c, f)| !matches!(f, Fact::Event(..)) || peers.is_rare(*c))
        .collect();
    let mut findings: Vec<Finding> = all
        .iter()
        .filter(|(c, f)| !matches!(f, Fact::Missing(_)) || 2 * c <= n)
        .map(|(c, f)| Finding {
            in_peers: Some(*c),
            ..finding(m, f)
        })
        .collect();
    findings.extend(m.busiest.iter().zip(1..).map(|(at, rank)| Finding {
        kind: "busiest",
        at_ns: Some(*at),
        n: Some(rank),
        ..Finding::default()
    }));
    // A recording alone shares everything with all of its peers: itself.
    let (named, common): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|(c, _)| n == 1 || 2 * c <= n);
    // What most peers lack too is nothing to report.
    let common = common
        .into_iter()
        .filter(|(_, f)| !matches!(f, Fact::Missing(_)));
    let (errors, common): (Vec<_>, Vec<_>) = common.partition(|(_, f)| is_error(f));
    // Described apart: a rare silence is not hidden in a common one.
    let (rare, less): (Vec<_>, Vec<_>) = named.into_iter().partition(|(c, _)| peers.is_rare(*c));
    let (rare, mut less) = (describe(m, &rare, n > 1), describe(m, &less, n > 1));
    // In 3 or in 6 of 50 is chance: what isn't rare goes by kind before it goes by count.
    let usual = |i: &Item| i.count as f64 > (1.0 - CONSTANT) * n as f64;
    less.sort_by(|a, b| (usual(a), &a.rank, a.count).cmp(&(usual(b), &b.rank, b.count)));
    let errors = describe(m, &errors, true);

    let can_be_rare = n as f64 * RARE >= 1.0;
    let mut room = Room {
        items: SHOWN,
        length: LENGTH,
        errors: Vec::new(),
    };
    let mut out = Vec::new();
    let among = format!("{n} {}", peers.label);
    if n == 1 {
        out.push("no similar recordings to compare with".to_string());
    } else if can_be_rare && !rare.is_empty() {
        out.push(format!("rare among {among}: {}", room.quote(&rare)));
    } else if can_be_rare {
        out.push(format!("nothing rare among {among}"));
    }
    if !less.is_empty() {
        let less = room.quote(&less);
        let less_is_empty = less.is_empty();
        let line = match (n, can_be_rare) {
            (1, _) => less,
            (_, true) => format!("less rare: {less}"),
            (_, false) => format!("among {among}: {less}"),
        };
        // Only errors were left, quoted below.
        if !less_is_empty {
            out.push(line);
        }
    } else if n > 1 && !can_be_rare {
        out.push(format!(
            "among {among}: nothing that most of them don't have"
        ));
    }

    // What the recording itself calls an error is quoted, whoever shares it.
    let mut left = room.errors;
    left.extend(errors.into_iter().map(|e| e.text));
    if !left.is_empty() {
        let mut length = 0;
        let fits = |e: &&String| {
            let first = length == 0;
            length += e.chars().count();
            first || length <= ERRORS_LENGTH
        };
        let shown = left.iter().take_while(fits).count();
        let more = left.len() - shown;
        left.truncate(shown);
        if more > 0 {
            left.push(format!("and {more} more"));
        }
        out.push(format!("also logged: {}", left.join("; ")));
    }

    // Missing data is worth a look even when the whole fleet has it.
    let silences = describe(m, &common, true).into_iter();
    let longest = silences
        .filter(|i| i.rank.0 == SILENCE)
        .min_by_key(|i| i.rank.2);
    if let Some(i) = longest {
        out.push(format!("also silent, as in most: {}", i.text));
    }

    let count = |is: fn(&Fact) -> bool| common.iter().filter(|(_, f)| is(f)).count();
    let counts = [
        (count(|f| matches!(f, Fact::Log(..))), "kind(s) of warning"),
        (count(|f| matches!(f, Fact::Silent(_))), "silent stream(s)"),
        (
            count(|f| matches!(f, Fact::Paused)),
            "pause of most streams",
        ),
        (
            count(|f| matches!(f, Fact::Hole)),
            "time without any sample",
        ),
        (
            count(|f| matches!(f, Fact::Ended(_))),
            "silent until the end",
        ),
        (count(|f| matches!(f, Fact::OnOff(_))), "on and off"),
        (count(|f| matches!(f, Fact::Backwards(_))), "backward t"),
        (count(|f| matches!(f, Fact::Flat(_))), "constant stream(s)"),
    ];
    let counts = counts.iter().filter(|(n, _)| *n > 0);
    let usual: Vec<String> = counts.map(|(n, what)| format!("{n} {what}")).collect();
    if !usual.is_empty() {
        out.push(format!("as in most: {} (see findings)", usual.join(", ")));
    }
    Compared {
        notes: out,
        findings,
        peers: n,
        label: peers.label.clone(),
    }
}

/// A fact as a row, without its count.
fn finding(m: &RecordingMeta, fact: &Fact) -> Finding {
    let checks = |name: &str| {
        let s = m.streams.iter().find(|s| s.name == name);
        s.map(|s| &s.checks)
    };
    let silence = |kind, name: &String, of: Option<&Silence>| Finding {
        kind,
        stream: Some(name.clone()),
        detail: of.map(|s| format!("{} of {} other streams kept recording", s.kept, s.others)),
        at_ns: of.map(|s| s.at_ns),
        ns: of.map(|s| s.ns),
        n: of.map(|s| s.times as u64),
        ..Finding::default()
    };
    let together = |kind, of: &mut dyn Iterator<Item = (i64, i64)>| {
        let longest = of.max_by_key(|(_, d)| *d);
        Finding {
            kind,
            at_ns: longest.map(|(at, _)| at),
            ns: longest.map(|(_, d)| d),
            ..Finding::default()
        }
    };
    let on = |kind, name: &String| Finding {
        kind,
        stream: Some(name.clone()),
        ..Finding::default()
    };
    match fact {
        Fact::Silent(s) => silence("silent", s, checks(s).and_then(|c| c.silence.as_ref())),
        Fact::Ended(s) => {
            let of = checks(s).and_then(|c| c.ended.as_ref());
            silence("silent_until_end", s, of)
        }
        Fact::Log(stream, template) => {
            let is = |l: &&LogKind| l.stream == *stream && l.template == *template;
            let l = m.log_kinds.iter().find(is);
            Finding {
                what: Some(template.clone()),
                detail: l.map(|l| format!("{} {}", l.level, l.first)),
                at_ns: l.map(|l| l.at_ns),
                n: l.map(|l| l.n),
                ..on(
                    match l.is_some_and(|l| l.error) {
                        true => "error",
                        false => "warning",
                    },
                    stream,
                )
            }
        }
        Fact::Changed(stream, field) => {
            let of = checks(stream).map(|c| c.states.iter());
            let s = of.and_then(|mut of| of.find(|s| s.field == *field));
            Finding {
                what: Some(field.clone()),
                detail: s.map(|s| format!("{} to {}", s.from, s.to)),
                at_ns: s.map(|s| s.at_ns),
                n: s.map(|s| s.n),
                ..on("changed", stream)
            }
        }
        Fact::Paused => {
            let mut shared = m.streams.iter().filter_map(|s| s.checks.shared);
            together("streams_silent_together", &mut shared)
        }
        Fact::Hole => Finding {
            n: Some(m.holes.len() as u64),
            ..together("nothing_recorded", &mut m.holes.iter().copied())
        },
        Fact::Backwards(s) => Finding {
            n: checks(s).map(|c| c.backwards),
            ..on("t_backwards", s)
        },
        Fact::OnOff(s) => on("on_off", s),
        Fact::Missing(s) => on("missing_stream", s),
        Fact::Flat(s) => on("constant", s),
        Fact::Event(kind, name) => {
            let e = m.events.iter().find(|e| e.kind == *kind && e.name == *name);
            Finding {
                kind: "event",
                stream: e.map(|e| e.source.clone()),
                what: Some(name.clone()),
                at_ns: e.map(|e| e.start_ns),
                ..Finding::default()
            }
        }
    }
}

/// What is left of a note's room for named facts.
struct Room {
    items: usize,
    length: usize,
    /// The errors that didn't fit.
    errors: Vec<String>,
}

impl Room {
    /// The items that fit, and how many are left, errors aside.
    fn quote(&mut self, items: &[Item]) -> String {
        let fits = |i: &&Item| {
            let length = i.full().chars().count();
            let fits = self.items == SHOWN || (self.items > 0 && length <= self.length);
            self.items = if fits { self.items - 1 } else { 0 };
            self.length = self.length.saturating_sub(length);
            fits
        };
        let shown: Vec<&Item> = items.iter().take_while(fits).collect();
        let left = &items[shown.len()..];
        let errors = left.iter().filter(|i| i.is_error());
        self.errors.extend(errors.map(|i| i.text.clone()));
        let left = left.iter().filter(|i| !i.is_error()).count();
        let mut text: Vec<String> = shown.iter().map(|i| i.full()).collect();
        match (left, text.is_empty()) {
            (0, _) => {}
            (n, true) => text.push(format!("{n} (see findings)")),
            (n, false) => text.push(format!("and {n} more")),
        }
        text.join("; ")
    }
}

/// Facts in words, by the number of peers each comes with; streams silent together make one
/// item. `counted` writes that number after each name.
fn describe(m: &RecordingMeta, facts: &[(usize, &Fact)], counted: bool) -> Vec<Item> {
    let with = |n: usize| match counted {
        true => format!(" (in {n})"),
        false => String::new(),
    };
    let mut out: Vec<Item> = Vec::new();
    let mut together: BTreeMap<(u8, &str), Vec<(usize, String)>> = BTreeMap::new();
    // With whether it lasts until the end.
    let mut silences: Vec<(usize, &str, &Silence, bool)> = Vec::new();
    let mut changes: Vec<(usize, String, &State)> = Vec::new();
    for (n, f) in facts {
        let mut add = |rank, what, name: String| {
            together.entry((rank, what)).or_default().push((*n, name));
        };
        let stream = |name: &str| m.streams.iter().find(|s| s.name == name);
        let longest = |of: &mut dyn Iterator<Item = (i64, i64)>| of.max_by_key(|(_, d)| *d);
        match f {
            Fact::Silent(name) => {
                let s = stream(name).and_then(|s| Some((s, s.checks.silence.as_ref()?)));
                silences.extend(s.map(|(s, x)| (*n, s.name.as_str(), x, false)));
            }
            Fact::Ended(name) => {
                let s = stream(name).and_then(|s| Some((s, s.checks.ended.as_ref()?)));
                silences.extend(s.map(|(s, x)| (*n, s.name.as_str(), x, true)));
            }
            Fact::Paused | Fact::Hole => {
                let (what, of) = if **f == Fact::Hole {
                    let of = longest(&mut m.holes.iter().copied());
                    let rest = m
                        .streams
                        .iter()
                        .filter_map(|s| Some(s.end_ns? - s.start_ns?))
                        .max();
                    // Longer than all the rest: the clock, or a file cut in two.
                    let jump = of.is_some_and(|(_, d)| rest.is_some_and(|r| d > r - d));
                    let what = if jump {
                        "t jumps for all streams"
                    } else {
                        "no stream recorded"
                    };
                    (what, of)
                } else {
                    let shared = m.streams.iter().filter_map(|s| s.checks.shared);
                    (
                        "most streams silent together",
                        longest(&mut shared.into_iter()),
                    )
                };
                if let Some((at, d)) = of {
                    out.push(Item {
                        count: *n,
                        // Before the silences of some streams: everything else went unseen then.
                        rank: (SILENCE, 0, Reverse(d)),
                        text: format!("{what} for {} at {}{}", duration(d), time(at), with(*n)),
                        witness: None,
                    });
                }
            }
            Fact::Backwards(s) => add(4, "t goes backwards in", s.clone()),
            Fact::OnOff(s) => add(5, "on and off", s.clone()),
            Fact::Missing(s) => add(7, "stream missing", s.clone()),
            Fact::Flat(s) => add(8, "constant or empty", s.clone()),
            Fact::Event(_, name) => add(9, "event", name.clone()),
            Fact::Changed(name, field) => {
                let of = stream(name).map(|s| &s.checks.states);
                let s = of.and_then(|of| of.iter().find(|s| s.field == *field));
                changes.extend(s.map(|s| (*n, format!("{name} {field}"), s)));
            }
            Fact::Log(stream, template) => {
                let is = |l: &&LogKind| l.stream == *stream && l.template == *template;
                if let Some(l) = m.log_kinds.iter().find(is) {
                    let times = match l.n {
                        1 => String::new(),
                        n => format!(" ×{n}, first"),
                    };
                    let (level, first, at) = (&l.level, &l.first, time(l.at_ns));
                    out.push(Item {
                        count: *n,
                        rank: (if l.error { ERROR } else { 2 }, 0, Reverse(0)),
                        text: format!("{level} \"{first}\"{times} at {at}{}", with(*n)),
                        witness: None,
                    });
                }
            }
        }
    }
    let list = |mut of: Vec<(usize, String)>| {
        of.sort_unstable();
        let of: Vec<String> = of
            .into_iter()
            .map(|(n, name)| format!("{name}{}", with(n)))
            .collect();
        names(&of)
    };
    // The least shared first, then the least repeated, then the longest; each takes along the
    // streams silent at the same time.
    silences.sort_by_key(|(n, _, s, _)| (*n, s.times, Reverse(s.ns)));
    while !silences.is_empty() {
        let (count, name, s, ends) = silences.remove(0);
        let (same, rest): (Vec<_>, Vec<_>) = silences
            .into_iter()
            .partition(|(_, _, o, e)| *e == ends && overlaps(s, o) && overlaps(o, s));
        silences = rest;
        let of = std::iter::once((count, name.to_string()))
            .chain(
                same.into_iter()
                    .map(|(n, name, _, _)| (n, name.to_string())),
            )
            .collect();
        let times = match s.times {
            1 => String::new(),
            n => format!(" {n} times, longest"),
        };
        let (at, d) = (time(s.at_ns), duration(s.ns));
        let witness = match s.others {
            0 => "with no other stream to compare".to_string(),
            all => format!("while {} of {all} other streams kept recording", s.kept),
        };
        out.push(Item {
            count,
            rank: (SILENCE, s.times, Reverse(s.ns)),
            text: match ends {
                true => format!("{} silent after {at} until the end ({d})", list(of)),
                false => format!("{} silent{times} for {d} at {at}", list(of)),
            },
            witness: Some(witness),
        });
    }
    changes.sort_by(|a, b| (a.0, a.2.at_ns, &a.1).cmp(&(b.0, b.2.at_ns, &b.1)));
    while !changes.is_empty() {
        let (count, at) = (changes[0].0, changes[0].2.at_ns);
        let (same, rest): (Vec<_>, Vec<_>) = changes
            .into_iter()
            .partition(|(_, _, s)| (s.at_ns - at).abs() <= TOGETHER);
        changes = rest;
        let of: Vec<String> = same
            .iter()
            .map(|(n, name, s)| {
                let times = match s.n {
                    1 => String::new(),
                    n => format!(" ×{n}"),
                };
                format!("{name} {} to {}{times}{}", s.from, s.to, with(*n))
            })
            .collect();
        out.push(Item {
            count,
            rank: (2, 1, Reverse(0)),
            text: format!("changed: {} at {}", names(&of), time(at)),
            witness: None,
        });
    }
    out.extend(together.into_iter().map(|((rank, what), of)| Item {
        count: of.iter().map(|(n, _)| *n).min().unwrap_or_default(),
        rank: (rank, 0, Reverse(0)),
        text: format!("{what}: {}", list(of)),
        witness: None,
    }));
    out.sort_by(|a, b| (a.count, &a.rank).cmp(&(b.count, &b.rank)));
    out
}

/// Whether two silences cover mostly the same time as the first.
fn overlaps(a: &Silence, b: &Silence) -> bool {
    let shared = (a.at_ns + a.ns).min(b.at_ns + b.ns) - a.at_ns.max(b.at_ns);
    2 * shared > a.ns
}

fn names(list: &[String]) -> String {
    let shown = list[..list.len().min(NAMES)].join(", ");
    match list.len().saturating_sub(NAMES) {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wb_core::roots::RecordingKind;

    use super::*;
    use crate::checks::Checks;
    use crate::sink::StreamMeta;
    use crate::store::Status;

    const SEC: i64 = 1_000_000_000;

    fn stream(name: &str, checks: Checks) -> StreamMeta {
        StreamMeta {
            name: name.into(),
            type_: "x".into(),
            encoding: "cdr".into(),
            rows: 1000,
            start_ns: Some(0),
            end_ns: Some(100 * SEC),
            decoded: true,
            columns: Vec::new(),
            dataset: String::new(),
            notes: Vec::new(),
            qos: None,
            checks,
            timing: None,
        }
    }

    fn silent(at: i64, s: i64, times: usize) -> Checks {
        let silence = Silence {
            at_ns: at * SEC,
            ns: s * SEC,
            others: 4,
            kept: 3,
            times,
        };
        Checks {
            silence: Some(silence),
            ..Checks::default()
        }
    }

    fn log(first: &str, error: bool) -> LogKind {
        LogKind {
            stream: "/rosout".into(),
            level: if error { "ERROR" } else { "WARN" }.into(),
            error,
            template: template(first),
            first: first.into(),
            at_ns: 3 * SEC,
            n: 1,
        }
    }

    fn row(i: usize, streams: Vec<StreamMeta>, logs: Vec<LogKind>) -> Row {
        let recording = format!("bags:run{i}.mcap");
        let meta = RecordingMeta {
            recording: recording.clone(),
            root: "bags".into(),
            path: PathBuf::new(),
            kind: RecordingKind::Mcap,
            size_bytes: 0,
            mtime_ns: 0,
            extractor_version: crate::EXTRACTOR_VERSION,
            streams,
            notes: Vec::new(),
            properties: Vec::new(),
            declared_start_ns: None,
            events: Vec::new(),
            log_kinds: logs,
            holes: Vec::new(),
            busiest: Vec::new(),
        };
        Row {
            recording,
            root: "bags".into(),
            path: PathBuf::new(),
            kind: RecordingKind::Mcap,
            status: Status::Done,
            size_bytes: 0,
            mtime_ns: 0,
            error: None,
            meta: Some(meta),
            dir: None,
        }
    }

    /// The streams of a robot, some of them with checks.
    fn robot(names: [&str; 4], mut of: Vec<(&str, Checks)>) -> Vec<StreamMeta> {
        let mut checks = |n: &str| {
            let i = of.iter().position(|(s, _)| *s == n);
            i.map(|i| of.remove(i).1).unwrap_or_default()
        };
        names.map(|n| stream(n, checks(n))).into()
    }

    const ARM: [&str; 4] = ["/imu", "/odom", "/scan", "/tf"];

    fn text(rows: &[Row]) -> Vec<String> {
        let compared = compare(rows, &Context::default());
        compared.into_iter().map(|c| c.notes.join("; ")).collect()
    }

    #[test]
    fn templates_leave_the_numbers_out() {
        assert_eq!(template("RTT too high: 12.5 ms."), "RTT too high: # ms.");
        assert_eq!(template("bus 3."), "bus #.");
        assert_eq!(template("no numbers"), "no numbers");
    }

    /// Every run has a long silence in `/scan` and an error; run 0 also has a shorter silence
    /// in two streams.
    #[test]
    fn the_least_shared_comes_first_and_errors_are_always_quoted() {
        let usual = || ("/scan", silent(5, 60, 1));
        let two = vec![
            usual(),
            ("/odom", silent(70, 14, 1)),
            ("/imu", silent(70, 14, 1)),
        ];
        let error = || vec![log("motor 1 failed", true), log("low battery", false)];
        let mut rows = vec![row(0, robot(ARM, two), error())];
        rows.extend((1..60).map(|i| row(i, robot(ARM, vec![usual()]), error())));
        let notes = text(&rows);
        assert_eq!(
            notes[0],
            "rare among 60 mcap recordings of root bags with mostly the same streams: \
             /imu (in 1), /odom (in 1) silent for 14 s at 70 s while 3 of 4 other streams kept recording; \
             also logged: ERROR \"motor 1 failed\" at 3 s (in 60); \
             also silent, as in most: /scan (in 60) silent for 60 s at 5 s; \
             as in most: 1 kind(s) of warning, 1 silent stream(s) (see findings)"
        );
        assert!(
            notes[1].starts_with("nothing rare among 60 "),
            "{}",
            notes[1]
        );

        // In 1 of 10 is not rare, and still comes first.
        let notes = text(&rows[..10]);
        assert!(
            notes[0].starts_with(
                "among 10 mcap recordings of root bags with mostly the same streams: /imu (in 1)"
            ),
            "{}",
            notes[0]
        );
    }

    /// Two robots in one folder are not compared, unless they record mostly the same.
    #[test]
    fn a_state_constant_elsewhere() {
        let row = |i: usize, changes: bool| {
            let state = |field: &str, at: i64| State {
                field: field.into(),
                at_ns: at * SEC,
                from: "1".into(),
                to: "0".into(),
                n: 1,
            };
            // `armed` changes in every recording, `ok` and `bus.up` in few.
            let mut states = vec![state("armed", 5)];
            if changes {
                states.extend([state("ok", 40), state("bus.up", 41)]);
            }
            let checks = Checks {
                varies: states.iter().map(|s| states::id(&s.field)).collect(),
                states,
                ..Checks::default()
            };
            let mut s = stream("baro", checks);
            s.columns = ["armed", "ok", "bus"].map(String::from).into();
            row(i, vec![s], vec![])
        };
        let rows: Vec<Row> = (0..12).map(|i| row(i, i < 2)).collect();
        let notes = text(&rows);
        assert_eq!(
            notes[0],
            "among 12 mcap recordings of root bags with mostly the same streams: \
             changed: baro ok 1 to 0 (in 2), baro bus.up 1 to 0 (in 2) at 40 s"
        );
        assert!(!notes[5].contains("changed"), "{}", notes[5]);
        // Too few recordings to say that it is constant.
        let rows: Vec<Row> = (0..11).map(|i| row(i, i < 2)).collect();
        assert!(!text(&rows)[0].contains("changed"));
    }

    #[test]
    fn peers_record_the_same_streams() {
        let leg = ["/imu", "/feet", "/joints", "/gait"];
        let mut rows: Vec<Row> = (0..3).map(|i| row(i, robot(ARM, vec![]), vec![])).collect();
        rows.extend((3..5).map(|i| row(i, robot(leg, vec![]), vec![])));
        let mut fewer = robot(ARM, vec![]);
        fewer.pop();
        rows.push(row(5, fewer, vec![]));
        rows.push(row(6, vec![stream("/chatter", Checks::default())], vec![]));
        let notes = text(&rows);
        assert!(notes[0].starts_with("among 4 "), "{}", notes[0]);
        assert!(notes[3].starts_with("among 2 "), "{}", notes[3]);
        assert!(
            notes[5].contains(": stream missing: /tf (in 1)"),
            "{}",
            notes[5]
        );
        assert_eq!(notes[6], "no similar recordings to compare with");
    }

    /// A single recording: a silence that repeats comes after one that doesn't.
    #[test]
    fn without_peers_habits_come_last() {
        let streams = robot(
            ARM,
            vec![("/scan", silent(5, 60, 7)), ("/odom", silent(70, 14, 1))],
        );
        assert_eq!(
            text(&[row(0, streams, vec![log("low battery 11 V", false)])]),
            ["no similar recordings to compare with; \
              /odom silent for 14 s at 70 s while 3 of 4 other streams kept recording; \
              /scan silent 7 times, longest for 60 s at 5 s while 3 of 4 other streams kept recording; \
              WARN \"low battery 11 V\" at 3 s"]
        );
    }

    /// Whatever the length of the names, a note stays short, and says how much it leaves out.
    #[test]
    fn a_note_has_a_length() {
        let names: Vec<String> = (0..4).map(|i| format!("/{i}{}", "x".repeat(300))).collect();
        let streams = names.iter().enumerate();
        let streams = streams
            .map(|(i, n)| stream(n, silent(20 * i as i64, 5, 1)))
            .collect();
        let note = &text(&[row(0, streams, vec![])])[0];
        assert!(note.ends_with("; and 3 more"), "{note}");
    }
}
