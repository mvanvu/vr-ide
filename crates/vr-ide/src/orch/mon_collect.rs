//! Monitor collector (P3, plan "Architecture" `mon_collect.rs`, AC-M2, SEC-M2, SEC-M11): the
//! events since a cursor from the leader transcript and its subagents (the shared claude history,
//! a port of `monitor-scan.py::entries`), worker streams, board revisions, heavy/merge/ask
//! outcomes and the team file tails.
//!
//! The collector is pure over its inputs: it returns the events and the cursor they end at, and
//! never stores a cursor; the runtime (M6a) commits that cursor only after the digest is written,
//! so a failed scan reads the same input again. Every source is read no-follow and owner-checked,
//! every source has a size cap, and a missing or refused source is skipped with a note. All text
//! is data: each event text is one sanitized line of at most [`TEXT_CHARS`] characters.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::Value;

use super::board::{Board, Status, valid_id};
use super::mon_model::Cursor;
use super::stream::{self, Block};

/// Transcript bytes read per pass, leader and subagents together (SEC-M2).
pub const PASS_BYTES: u64 = 4 * 1024 * 1024;
/// The longest transcript line read; a longer one is counted and skipped.
pub const LINE_BYTES: u64 = PASS_BYTES;
/// Bytes a pass may read without keeping them (skipping an oversize line, finding the end of a
/// line that does not fit the remaining window), all files together.
pub const SCAN_BYTES: u64 = 4 * PASS_BYTES;
/// Bytes read per team file per pass (also the longest team file line).
pub const FILE_PASS_BYTES: u64 = 512 * 1024;
/// Characters kept per event text (SEC-M2: 300 per line).
pub const TEXT_CHARS: usize = 300;
/// Characters kept of a tool result (as `monitor-scan.py`: half a line).
pub const RESULT_CHARS: usize = TEXT_CHARS / 2;
/// Subagent transcripts looked at per pass.
pub const MAX_SUBAGENTS: usize = 1024;
/// Board rows diffed per pass.
pub const MAX_BOARD_ROWS: usize = 512;
/// Items a [`Tap`] keeps by default.
pub const TAP_CAP: usize = 2048;
/// Events returned per pass; the oldest are dropped first.
pub const MAX_EVENTS: usize = 20_000;

/// What an event is; the digest prints [`EventKind::as_str`] as the line's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// A user message (or the prompt a subagent got).
    User,
    /// Assistant text.
    Says,
    /// A tool call: `<tool>: <command, description, path or input>`.
    Tool,
    /// A tool result.
    Result,
    /// A failed tool result, or an error line of a worker stream.
    Error,
    /// Any other worker stream line.
    Other,
    /// A board revision change.
    Board,
    /// A heavy run outcome.
    Heavy,
    /// A merge gate outcome.
    Merge,
    /// An `ask_user` / `ask_leader` call.
    Ask,
    /// A new line of a team file.
    File,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::User => "user",
            EventKind::Says => "says",
            EventKind::Tool => "tool",
            EventKind::Result => "result",
            EventKind::Error => "error",
            EventKind::Other => "other",
            EventKind::Board => "board",
            EventKind::Heavy => "heavy",
            EventKind::Merge => "merge",
            EventKind::Ask => "ask",
            EventKind::File => "file",
        }
    }
}

/// One thing that happened, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Unix seconds (the transcript's timestamp, the runtime's time, or the pass time).
    pub ts: i64,
    /// `HH:MM:SS` (UTC) of `ts`.
    pub at: String,
    /// `leader`, `<agent type>#<id>`, a row id, `board`, `vr-ide` or a team file name; never
    /// holds whitespace.
    pub actor: String,
    pub kind: EventKind,
    /// One sanitized line, at most [`TEXT_CHARS`] characters plus an ellipsis.
    pub text: String,
}

/// Counters of one pass, for the digest header and the Monitor view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    /// Transcript entries skipped: not JSON, or of a type this collector does not know.
    pub unknown: u64,
    /// Lines longer than a whole pass window, skipped.
    pub oversize: u64,
    /// Tap items lost to the tap cap, plus events over [`MAX_EVENTS`].
    pub dropped: u64,
    pub ask_user: u32,
    pub ask_leader: u32,
    /// Bytes read from transcripts and team files this pass: the lines kept (at most
    /// [`PASS_BYTES`] of transcripts, [`FILE_PASS_BYTES`] per team file) plus at most
    /// [`SCAN_BYTES`] read and dropped.
    pub read: u64,
}

/// What one pass returns: the events in time order, the cursor they end at (to be committed
/// by the runtime after the digest is written), notes about skipped sources, and counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collected {
    pub events: Vec<Event>,
    pub cursor: Cursor,
    pub notes: Vec<String>,
    pub counts: Counts,
}

// ---------------------------------------------------------------- runtime taps

/// A bounded queue the runtime pushes into (worker stream lines, outcomes) and the
/// collector reads from a sequence number. `epoch` names one runtime instance, so a cursor from
/// an earlier instance reads the whole tap instead of skipping items by a stale number.
#[derive(Debug, Clone)]
pub struct Tap<T> {
    epoch: u64,
    cap: usize,
    next: u64,
    items: VecDeque<(u64, T)>,
}

impl<T> Tap<T> {
    pub fn new(epoch: u64) -> Tap<T> {
        Tap::with_cap(epoch, TAP_CAP)
    }

    pub fn with_cap(epoch: u64, cap: usize) -> Tap<T> {
        Tap {
            epoch,
            cap: cap.max(1),
            next: 0,
            items: VecDeque::new(),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Adds an item; the oldest goes when the tap is full.
    pub fn push(&mut self, item: T) {
        self.next += 1;
        self.items.push_back((self.next, item));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }

    /// The items after `seq` of `epoch` (all items for another epoch), and how many of them the
    /// cap already dropped.
    fn since(&self, epoch: Option<u64>, seq: Option<u64>) -> (Vec<&T>, u64) {
        let seen = if epoch == Some(self.epoch) {
            seq.unwrap_or(0)
        } else {
            0
        };
        let dropped = match self.items.front() {
            Some((first, _)) if *first > seen + 1 => first - seen - 1,
            _ => 0,
        };
        let items = self
            .items
            .iter()
            .filter(|(s, _)| *s > seen)
            .map(|(_, t)| t)
            .collect();
        (items, dropped)
    }
}

/// What a worker stream line holds, typed: a tool call keeps its name and input so the event
/// text is built like a transcript's (`<Tool>: <body>`), never parsed back from a display line.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamLine {
    Says(String),
    Tool { name: String, input: Value },
    Result(String),
    Error(String),
    Other(String),
}

/// One worker stream line the runtime forwards.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamItem {
    pub at: i64,
    /// The row id the worker runs.
    pub row: String,
    pub line: StreamLine,
}

impl StreamItem {
    /// The tap items of one parsed worker stream event.
    pub fn from_event(at: i64, row: &str, ev: &stream::Event) -> Vec<StreamItem> {
        let item = |line| StreamItem {
            at,
            row: row.to_owned(),
            line,
        };
        let mut out = Vec::new();
        match ev {
            stream::Event::Assistant(m) | stream::Event::User(m) => {
                if let Some(e) = &m.error {
                    out.push(item(StreamLine::Error(format!("error {e}"))));
                }
                for b in &m.blocks {
                    out.push(item(match b {
                        Block::Text(t) => StreamLine::Says(t.clone()),
                        Block::ToolUse { name, input, .. } => StreamLine::Tool {
                            name: name.clone(),
                            input: input.clone(),
                        },
                        Block::ToolResult { text, is_error, .. } => {
                            if *is_error {
                                StreamLine::Error(text.clone())
                            } else {
                                StreamLine::Result(text.clone())
                            }
                        }
                        Block::Thinking(_) => continue,
                        Block::Other(k) => StreamLine::Other(format!("({k})")),
                    }));
                }
            }
            stream::Event::Result(o) => {
                let text = format!("{}: {}", o.subtype, o.result);
                out.push(item(if o.is_error {
                    StreamLine::Error(text)
                } else {
                    StreamLine::Result(text)
                }));
            }
            stream::Event::Invalid(why) => {
                out.push(item(StreamLine::Error(format!("unreadable line: {why}"))));
            }
            other => {
                for f in other.feed() {
                    out.push(item(StreamLine::Other(f.text)));
                }
            }
        }
        out
    }
}

/// An outcome the runtime reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A heavy run ended: `exit` 75 is "no free slot", 124 the wall limit.
    Heavy {
        exit: i32,
        command: String,
    },
    /// A merge's gates passed or failed.
    Merge {
        passed: bool,
        detail: String,
    },
    AskUser,
    AskLeader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeItem {
    pub at: i64,
    /// `leader` or the row id that caused it.
    pub actor: String,
    pub outcome: Outcome,
}

// ---------------------------------------------------------------- sources

/// Where one pass reads from. Every path is vr-ide's own record (the repo it orchestrates, the
/// shared history folder, the leader tab's session id), never one read from a transcript, the
/// board or a file (SEC-M2).
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub repo: &'a Path,
    /// The shared claude history folder (`ai/history.rs::shared_dir`).
    pub history: Option<&'a Path>,
    /// The leader tab's claude session id.
    pub leader_session: Option<&'a str>,
    /// The run's feature name (`notes-<feature>.md`).
    pub feature: Option<&'a str>,
    pub board: Option<&'a Board>,
    pub streams: Option<&'a Tap<StreamItem>>,
    pub outcomes: Option<&'a Tap<OutcomeItem>>,
    /// Unix seconds of this pass.
    pub now: i64,
}

/// The claude projects folder name of a repo path: every character other than an ASCII letter
/// or digit becomes `-` (as `monitor-scan.py::slug`).
pub fn project_slug(repo: &Path) -> String {
    repo.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The events since `from`, read as the current user.
pub fn collect(src: &Sources<'_>, from: &Cursor) -> Collected {
    collect_with(src, from, Owner::new(super::peer::euid()))
}

/// Who must own every folder and file read.
struct Owner {
    uid: u32,
    /// Test only: a file or folder name treated as another user's, to pin each level's check.
    #[cfg(test)]
    foreign: Option<String>,
}

impl Owner {
    fn new(uid: u32) -> Owner {
        Owner {
            uid,
            #[cfg(test)]
            foreign: None,
        }
    }

    fn owns(&self, name: &str, st_uid: u32) -> bool {
        #[cfg(test)]
        if self.foreign.as_deref() == Some(name) {
            return false;
        }
        let _ = name;
        st_uid == self.uid
    }
}

fn collect_with(src: &Sources<'_>, from: &Cursor, owner: Owner) -> Collected {
    let mut pass = Pass {
        src,
        owner,
        scan: SCAN_BYTES,
        from,
        out: Collected {
            cursor: from.clone(),
            ..Collected::default()
        },
    };
    pass.transcripts();
    pass.streams();
    pass.outcomes();
    pass.board();
    pass.team_files();
    let mut out = pass.out;
    out.events.sort_by_key(|e| e.ts);
    if out.events.len() > MAX_EVENTS {
        let over = out.events.len() - MAX_EVENTS;
        out.events.drain(..over);
        out.counts.dropped += over as u64;
        out.notes
            .push(format!("events: {over} oldest dropped over the pass cap"));
    }
    out
}

// ---------------------------------------------------------------- one pass

/// Transcript entry types that carry no conversation content; skipped without counting.
const QUIET_TYPES: &[&str] = &[
    "attachment",
    "api-request",
    "api-request-blob",
    "api-request-shape",
    "file-history-snapshot",
    "summary",
    "system",
    "queue-operation",
    "progress",
];

/// Status names a board fingerprint stores by index (0: a cell no keyword matches).
const STATUS_NAMES: &[&str] = &[
    "unknown",
    "queued",
    "waiting",
    "in progress",
    "running",
    "review",
    "qc",
    "fix",
    "merging",
    "paused",
    "blocked",
    "stalled",
    "done",
    "dropped",
    "split",
];

const BOARD_REV: &str = "board.rev";
const BOARD_ROW: &str = "board.row:";
const SKIP: &str = "#skip";
/// The file's next line did not fit the window left in the last pass: it is read first now.
const WAIT: &str = "#wait";

struct Pass<'a> {
    src: &'a Sources<'a>,
    owner: Owner,
    /// What is left of [`SCAN_BYTES`].
    scan: u64,
    from: &'a Cursor,
    out: Collected,
}

/// One transcript to read: in the repo's history folder (the leader) or in `subagents/`.
struct Job {
    in_sub: bool,
    name: String,
    key: String,
    actor: String,
    what: String,
}

impl Pass<'_> {
    fn note(&mut self, text: String) {
        if !self.out.notes.contains(&text) {
            self.out.notes.push(text);
        }
    }

    fn push(&mut self, ts: i64, actor: &str, kind: EventKind, text: &str, max: usize) {
        self.out.events.push(Event {
            ts,
            at: hms(ts),
            actor: actor.to_owned(),
            kind,
            text: clean_line(text, max),
        });
    }

    /// Where `key` stopped, and whether it stopped inside an oversize line.
    fn position(&self, key: &str) -> (u64, bool) {
        let at = self.from.sources.get(key).copied().unwrap_or(0);
        let skip = self.from.sources.contains_key(&format!("{key}{SKIP}"));
        (at, skip)
    }

    fn set_flag(&mut self, key: &str, flag: &str, on: bool) {
        let c = &mut self.out.cursor.sources;
        if on {
            c.insert(format!("{key}{flag}"), 1);
        } else {
            c.remove(&format!("{key}{flag}"));
        }
    }

    /// Reads the new complete lines of `name` in `dir` from its cursor position: at most
    /// `window` bytes kept, lines longer than `line_cap` skipped.
    fn tail_of(
        &mut self,
        dir: &OwnedFd,
        name: &str,
        key: &str,
        what: &str,
        window: u64,
        line_cap: u64,
    ) -> Option<Tail> {
        let fd = match open_at(dir, name, false, &self.owner) {
            Open::Ok(fd) => fd,
            Open::Missing => {
                self.note(format!("{what}: missing; skipped"));
                return None;
            }
            Open::Refused(why) => {
                self.note(format!("{what}: refused ({why}); skipped"));
                return None;
            }
        };
        let (offset, skip) = self.position(key);
        match tail(fd, offset, skip, window, line_cap, &mut self.scan) {
            Ok(t) => {
                self.out.cursor.sources.insert(key.to_owned(), t.end);
                self.set_flag(key, SKIP, t.skip);
                self.set_flag(key, WAIT, t.wait);
                self.out.counts.oversize += t.oversize;
                self.out.counts.read += t.read;
                if t.oversize > 0 {
                    self.note(format!("{what}: a line over {line_cap} bytes skipped"));
                }
                if t.wait {
                    self.note(format!(
                        "{what}: its next line did not fit this pass; it is read first next pass"
                    ));
                }
                if t.reset {
                    self.note(format!(
                        "{what}: shorter than its cursor; read again from the start"
                    ));
                }
                Some(t)
            }
            Err(_) => {
                self.note(format!("{what}: unreadable; skipped"));
                None
            }
        }
    }

    // ------------------------------------------------------------ transcripts

    fn transcripts(&mut self) {
        let Some(history) = self.src.history else {
            self.note("transcripts: no shared claude history folder; skipped".into());
            return;
        };
        let Some(session) = self.src.leader_session else {
            self.note("transcripts: no leader session id; skipped".into());
            return;
        };
        if !valid_session(session) {
            self.note("transcripts: the leader session id is not a session id; skipped".into());
            return;
        }
        let prefix = format!("t:{session}");
        // Only the current leader session's positions are kept, so the cursor stays bounded.
        self.out.cursor.sources.retain(|k, _| {
            !k.starts_with("t:")
                || k.strip_prefix(prefix.as_str())
                    .is_some_and(|r| r.is_empty() || r.starts_with('/') || r.starts_with('#'))
        });
        let root = match open_root(history, &self.owner) {
            Open::Ok(fd) => fd,
            Open::Missing => {
                self.note(
                    "transcripts: the shared claude history folder is missing; skipped".into(),
                );
                return;
            }
            Open::Refused(why) => {
                self.note(format!(
                    "transcripts: the shared claude history folder is refused ({why}); skipped"
                ));
                return;
            }
        };
        let repo = std::fs::canonicalize(self.src.repo).unwrap_or_else(|_| self.src.repo.into());
        let slug_dir = match open_at(&root, &project_slug(&repo), true, &self.owner) {
            Open::Ok(fd) => fd,
            Open::Missing => {
                self.note("transcripts: no history folder for this repo yet; skipped".into());
                return;
            }
            Open::Refused(why) => {
                self.note(format!(
                    "transcripts: this repo's history folder is refused ({why}); skipped"
                ));
                return;
            }
        };
        let mut jobs = vec![Job {
            in_sub: false,
            name: format!("{session}.jsonl"),
            key: prefix.clone(),
            actor: "leader".into(),
            what: "transcripts: leader transcript".into(),
        }];
        let sub = match open_at(&slug_dir, session, true, &self.owner) {
            Open::Ok(fd) => open_at(&fd, "subagents", true, &self.owner),
            other => other,
        };
        let sub = match sub {
            Open::Ok(fd) => Some(fd),
            Open::Missing => None,
            Open::Refused(why) => {
                self.note(format!(
                    "transcripts: the subagents folder is refused ({why}); skipped"
                ));
                None
            }
        };
        if let Some(sub) = &sub {
            let mut names = subagent_names(sub);
            if names.len() > MAX_SUBAGENTS {
                self.note(format!(
                    "transcripts: only the first {MAX_SUBAGENTS} subagent transcripts read"
                ));
                names.truncate(MAX_SUBAGENTS);
            }
            for name in names {
                jobs.push(Job {
                    in_sub: true,
                    actor: String::new(),
                    key: format!("{prefix}/{name}"),
                    what: format!("transcripts: subagent {name}"),
                    name,
                });
            }
        }
        // A file whose next line did not fit the window left last pass goes first, so it gets
        // the whole window now and a busy leader cannot starve it.
        jobs.sort_by_key(|j| !self.from.sources.contains_key(&format!("{}{WAIT}", j.key)));
        let mut budget = PASS_BYTES;
        for job in jobs {
            let dir = match (&sub, job.in_sub) {
                (Some(s), true) => s,
                (None, true) => continue,
                (_, false) => &slug_dir,
            };
            self.transcript(dir, &job, &mut budget);
        }
    }

    /// `<agent type>#<first 9 characters of the agent id>` from the `.meta.json` beside it.
    fn subagent_actor(&self, dir: &OwnedFd, name: &str) -> String {
        let stem = name.strip_suffix(".jsonl").unwrap_or(name);
        let id: String = stem
            .strip_prefix("agent-")
            .unwrap_or(stem)
            .chars()
            .take(9)
            .collect();
        let kind = match open_at(dir, &format!("{stem}.meta.json"), false, &self.owner) {
            Open::Ok(fd) => read_capped(fd, META_BYTES)
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .and_then(|v| v.get("agentType")?.as_str().map(str::to_owned))
                .map(|t| actor_token(&t, 40))
                .filter(|t| !t.is_empty()),
            _ => None,
        };
        format!("{}#{id}", kind.as_deref().unwrap_or("agent"))
    }

    /// Reads one transcript; only the bytes of the lines kept count against `budget`.
    fn transcript(&mut self, dir: &OwnedFd, job: &Job, budget: &mut u64) {
        if *budget == 0 {
            self.note(format!(
                "transcripts: the {PASS_BYTES}-byte pass cap was reached; the rest is read next pass"
            ));
            return;
        }
        let window = *budget;
        let Some(t) = self.tail_of(dir, &job.name, &job.key, &job.what, window, LINE_BYTES) else {
            return;
        };
        *budget -= t.kept.min(*budget);
        if t.lines.is_empty() {
            return;
        }
        // A subagent's label comes from its `.meta.json`, read only when it has new lines.
        let actor = if job.in_sub {
            self.subagent_actor(dir, &job.name)
        } else {
            job.actor.clone()
        };
        let mut last = self.src.now;
        for line in &t.lines {
            self.entry(line, &actor, &mut last);
        }
    }

    /// One transcript entry → events (port of `monitor-scan.py::entries`).
    fn entry(&mut self, raw: &[u8], actor: &str, last: &mut i64) {
        let Ok(Value::Object(e)) = serde_json::from_slice::<Value>(raw) else {
            self.out.counts.unknown += 1;
            return;
        };
        let kind = e.get("type").and_then(Value::as_str).unwrap_or("");
        let ts = e
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .unwrap_or(*last);
        *last = ts;
        let content = e.get("message").and_then(|m| m.get("content"));
        match kind {
            "user" => match content {
                Some(Value::String(s)) => self.push(ts, actor, EventKind::User, s, TEXT_CHARS),
                Some(Value::Array(blocks)) => {
                    for b in blocks {
                        match b.get("type").and_then(Value::as_str) {
                            Some("text") => {
                                let t = b.get("text").and_then(Value::as_str).unwrap_or("");
                                self.push(ts, actor, EventKind::User, t, TEXT_CHARS);
                            }
                            Some("tool_result") => {
                                let err = b.get("is_error").and_then(Value::as_bool) == Some(true);
                                let k = if err {
                                    EventKind::Error
                                } else {
                                    EventKind::Result
                                };
                                let t = text_of(b.get("content"));
                                self.push(ts, actor, k, &t, RESULT_CHARS);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            "assistant" => {
                if let Some(Value::Array(blocks)) = content {
                    for b in blocks {
                        match b.get("type").and_then(Value::as_str) {
                            Some("text") => {
                                let t = b.get("text").and_then(Value::as_str).unwrap_or("");
                                self.push(ts, actor, EventKind::Says, t, TEXT_CHARS);
                            }
                            Some("tool_use") => {
                                let name = b.get("name").and_then(Value::as_str).unwrap_or("?");
                                let input = b.get("input").unwrap_or(&Value::Null);
                                let t = tool_text(name, input);
                                self.push(ts, actor, EventKind::Tool, &t, TEXT_CHARS);
                            }
                            _ => {}
                        }
                    }
                }
            }
            k if QUIET_TYPES.contains(&k) => {}
            _ => self.out.counts.unknown += 1,
        }
    }

    // ------------------------------------------------------------ taps

    fn streams(&mut self) {
        let Some(tap) = self.src.streams else {
            self.note("worker streams: no tap; skipped".into());
            return;
        };
        let (items, dropped) = tap.since(
            self.from.sources.get("stream.epoch").copied(),
            self.from.sources.get("stream.seq").copied(),
        );
        for it in items {
            let actor = if valid_id(&it.row) { &it.row } else { "worker" };
            let (kind, text, max) = match &it.line {
                StreamLine::Says(t) => (EventKind::Says, t.clone(), TEXT_CHARS),
                StreamLine::Tool { name, input } => {
                    (EventKind::Tool, tool_text(name, input), TEXT_CHARS)
                }
                StreamLine::Result(t) => (EventKind::Result, t.clone(), RESULT_CHARS),
                StreamLine::Error(t) => (EventKind::Error, t.clone(), RESULT_CHARS),
                StreamLine::Other(t) => (EventKind::Other, t.clone(), TEXT_CHARS),
            };
            self.push(it.at, actor, kind, &text, max);
        }
        self.out
            .cursor
            .sources
            .insert("stream.epoch".into(), tap.epoch);
        self.out
            .cursor
            .sources
            .insert("stream.seq".into(), tap.next);
        if dropped > 0 {
            self.out.counts.dropped += dropped;
            self.note(format!(
                "worker streams: {dropped} items dropped by the tap cap"
            ));
        }
    }

    fn outcomes(&mut self) {
        let Some(tap) = self.src.outcomes else {
            self.note("outcomes: no tap; skipped".into());
            return;
        };
        let (items, dropped) = tap.since(
            self.from.sources.get("outcome.epoch").copied(),
            self.from.sources.get("outcome.seq").copied(),
        );
        for it in items {
            let actor = if it.actor == "leader" || valid_id(&it.actor) {
                it.actor.as_str()
            } else {
                "vr-ide"
            };
            let (kind, text) = match &it.outcome {
                Outcome::Heavy { exit, command } => {
                    let why = match exit {
                        124 => " (wall limit)",
                        75 => " (no free slot)",
                        _ => "",
                    };
                    (EventKind::Heavy, format!("exit {exit}{why}: {command}"))
                }
                Outcome::Merge { passed, detail } => {
                    let r = if *passed { "passed" } else { "failed" };
                    (EventKind::Merge, format!("merge gates {r}: {detail}"))
                }
                Outcome::AskUser => {
                    self.out.counts.ask_user += 1;
                    (EventKind::Ask, "ask_user".to_owned())
                }
                Outcome::AskLeader => {
                    self.out.counts.ask_leader += 1;
                    (EventKind::Ask, "ask_leader".to_owned())
                }
            };
            self.push(it.at, actor, kind, &text, TEXT_CHARS);
        }
        self.out
            .cursor
            .sources
            .insert("outcome.epoch".into(), tap.epoch);
        self.out
            .cursor
            .sources
            .insert("outcome.seq".into(), tap.next);
        if dropped > 0 {
            self.out.counts.dropped += dropped;
            self.note(format!("outcomes: {dropped} items dropped by the tap cap"));
        }
    }

    // ------------------------------------------------------------ board

    /// Diffs the board against the per-row fingerprints in the cursor (status and rounds), so
    /// a restart needs only the stored cursor, not an earlier board.
    fn board(&mut self) {
        let Some(b) = self.src.board else {
            self.note("board: none; skipped".into());
            return;
        };
        if self.from.sources.get(BOARD_REV) == Some(&b.revision) {
            return;
        }
        let old: BTreeMap<String, u64> = self
            .from
            .sources
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(BOARD_ROW)?.to_owned(), *v)))
            .collect();
        self.out
            .cursor
            .sources
            .retain(|k, _| !k.starts_with(BOARD_ROW));
        if b.rows.len() > MAX_BOARD_ROWS {
            self.note(format!(
                "board: only the first {MAX_BOARD_ROWS} rows diffed"
            ));
        }
        let now = self.src.now;
        let mut seen = BTreeMap::new();
        for row in b.rows.iter().take(MAX_BOARD_ROWS) {
            if !valid_id(&row.id) || seen.contains_key(&row.id) {
                continue;
            }
            let code = status_code(row.status_kind());
            let fp = (code << 32) | u64::from(row.rounds);
            seen.insert(row.id.clone(), fp);
            let name = STATUS_NAMES[code as usize];
            let cell = clean_line(&row.status, 120);
            match old.get(&row.id) {
                None => {
                    let t = format!("{} added: {name} (round {})", row.id, row.rounds);
                    self.push(now, "board", EventKind::Board, &t, TEXT_CHARS);
                }
                Some(&o) if o != fp => {
                    let (oc, or) = (o >> 32, o & 0xffff_ffff);
                    if oc != code {
                        let was = STATUS_NAMES.get(oc as usize).unwrap_or(&"unknown");
                        let t = format!("{} status {was} → {name}: {cell}", row.id);
                        self.push(now, "board", EventKind::Board, &t, TEXT_CHARS);
                    }
                    if or != u64::from(row.rounds) {
                        let t = format!("{} rounds {or} → {}", row.id, row.rounds);
                        self.push(now, "board", EventKind::Board, &t, TEXT_CHARS);
                    }
                }
                Some(_) => {}
            }
        }
        for id in old.keys().filter(|id| !seen.contains_key(*id)) {
            let t = format!("{id} removed");
            self.push(now, "board", EventKind::Board, &t, TEXT_CHARS);
        }
        let c = &mut self.out.cursor.sources;
        for (id, fp) in seen {
            c.insert(format!("{BOARD_ROW}{id}"), fp);
        }
        c.insert(BOARD_REV.into(), b.revision);
    }

    // ------------------------------------------------------------ team files

    fn team_files(&mut self) {
        let repo = match open_root(self.src.repo, &self.owner) {
            Open::Ok(fd) => fd,
            _ => {
                self.note(".ai-dev-team: the repo folder is unreadable; team files skipped".into());
                return;
            }
        };
        let state = match open_at(&repo, super::STATE_DIR, true, &self.owner) {
            Open::Ok(fd) => fd,
            Open::Missing => {
                self.note(".ai-dev-team: missing; team files skipped".into());
                return;
            }
            Open::Refused(why) => {
                self.note(format!(".ai-dev-team: refused ({why}); team files skipped"));
                return;
            }
        };
        self.team_file(&state, "user-rules.md");
        let ws = match open_at(&state, "workspace", true, &self.owner) {
            Open::Ok(fd) => fd,
            Open::Missing => {
                self.note(".ai-dev-team/workspace: missing; run files skipped".into());
                return;
            }
            Open::Refused(why) => {
                self.note(format!(
                    ".ai-dev-team/workspace: refused ({why}); run files skipped"
                ));
                return;
            }
        };
        self.team_file(&ws, "decisions.md");
        self.team_file(&ws, "rule-violations.md");
        match self.src.feature {
            Some(f) if valid_feature(f) => self.team_file(&ws, &format!("notes-{f}.md")),
            _ => self.note("notes: no valid feature name; skipped".into()),
        }
    }

    fn team_file(&mut self, dir: &OwnedFd, name: &str) {
        let key = format!("file:{name}");
        let Some(t) = self.tail_of(dir, name, &key, name, FILE_PASS_BYTES, FILE_PASS_BYTES) else {
            return;
        };
        let now = self.src.now;
        for line in &t.lines {
            let text = String::from_utf8_lossy(line);
            if !text.trim().is_empty() {
                self.push(now, name, EventKind::File, &text, TEXT_CHARS);
            }
        }
    }
}

// ---------------------------------------------------------------- helpers

/// Bytes read of a subagent's `.meta.json`.
const META_BYTES: u64 = 4 * 1024;

/// A claude session id: letters, digits and `-`, as claude names its transcripts.
fn valid_session(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_feature(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A subagent transcript file name: `[A-Za-z0-9._-]+.jsonl`, not hidden.
fn valid_subagent(s: &str) -> bool {
    s.len() <= 128
        && !s.starts_with('.')
        && s.strip_suffix(".jsonl")
            .is_some_and(|stem| !stem.is_empty())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `s` with only `[A-Za-z0-9:_.-]`, at most `max` characters: an actor never holds a blank.
fn actor_token(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '.' | '-'))
        .take(max)
        .collect()
}

fn subagent_names(dir: &OwnedFd) -> Vec<String> {
    let Ok(entries) = rustix::fs::Dir::read_from(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().ok().map(str::to_owned))
        .filter(|n| valid_subagent(n))
        .collect();
    names.sort();
    names
}

fn status_code(s: Option<Status>) -> u64 {
    match s {
        None => 0,
        Some(Status::Queued) => 1,
        Some(Status::Waiting) => 2,
        Some(Status::InProgress) => 3,
        Some(Status::Running) => 4,
        Some(Status::Review) => 5,
        Some(Status::Qc) => 6,
        Some(Status::Fix) => 7,
        Some(Status::Merging) => 8,
        Some(Status::Paused) => 9,
        Some(Status::Blocked) => 10,
        Some(Status::Stalled) => 11,
        Some(Status::Done) => 12,
        Some(Status::Dropped) => 13,
        Some(Status::Split) => 14,
    }
}

/// `<tool>: <body>` with the body `monitor-scan.py` picks: command, description, file path,
/// message, else the input as JSON; `Agent[<type> model=<model or None>]` for a spawn. The
/// same text for a transcript entry and a worker stream line (the detectors' line contract).
fn tool_text(name: &str, input: &Value) -> String {
    let field = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut name = name.to_owned();
    if name == "Agent" {
        name = format!(
            "Agent[{} model={}]",
            field("subagent_type").unwrap_or_else(|| "None".into()),
            field("model").unwrap_or_else(|| "None".into())
        );
    }
    let body = field("command")
        .or_else(|| field("description"))
        .or_else(|| field("file_path"))
        .or_else(|| field("message"))
        .unwrap_or_else(|| {
            let mut s = input.to_string();
            if s.len() > 4 * TEXT_CHARS {
                let mut end = 4 * TEXT_CHARS;
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                s.truncate(end);
            }
            s
        });
    format!("{name}: {body}")
}

/// The text of a tool result's content: a string, or the `text` of its blocks.
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// Unix seconds of `YYYY-MM-DDTHH:MM:SS…` (UTC).
fn parse_ts(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    Some(crate::ai::usage::days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec)
}

/// `HH:MM:SS` (UTC) of unix seconds.
fn hms(ts: i64) -> String {
    let s = ts.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

enum Open {
    Ok(OwnedFd),
    Missing,
    Refused(&'static str),
}

const OWNER_REFUSAL: &str = "owned by another user";

/// A start folder named by vr-ide itself (the repo, the shared history folder), owner-checked.
fn open_root(path: &Path, owner: &Owner) -> Open {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(fd) => match rustix::fs::fstat(&fd) {
            Ok(st) if owner.owns(name, st.st_uid) => Open::Ok(fd),
            Ok(_) => Open::Refused(OWNER_REFUSAL),
            Err(_) => Open::Refused("unreadable"),
        },
        Err(Errno::NOENT) => Open::Missing,
        Err(_) => Open::Refused("not a readable folder"),
    }
}

/// `name` beneath `parent`, never through a link, of the wanted kind and owned by the user; a
/// FIFO or device never blocks the open.
fn open_at(parent: &OwnedFd, name: &str, dir: bool, owner: &Owner) -> Open {
    let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    if dir {
        flags |= OFlags::DIRECTORY;
    } else {
        flags |= OFlags::NOCTTY;
    }
    let fd = match rustix::fs::openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Open::Missing,
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return Open::Refused("a link or not the expected kind of file");
        }
        Err(_) => return Open::Refused("unreadable"),
    };
    let Ok(st) = rustix::fs::fstat(&fd) else {
        return Open::Refused("unreadable");
    };
    let want = if dir {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    if FileType::from_raw_mode(st.st_mode) != want {
        return Open::Refused("a link or not the expected kind of file");
    }
    if !owner.owns(name, st.st_uid) {
        return Open::Refused(OWNER_REFUSAL);
    }
    Open::Ok(fd)
}

fn read_capped(fd: OwnedFd, max: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    File::from(fd).take(max + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= max).then_some(out)
}

/// The complete lines read from one file in one pass.
struct Tail {
    lines: Vec<Vec<u8>>,
    /// Where the next pass starts.
    end: u64,
    /// `end` lies inside an oversize line: the next pass drops bytes up to its newline.
    skip: bool,
    oversize: u64,
    /// The file was shorter than the cursor and was read from its start.
    reset: bool,
    /// Bytes of the lines kept (what counts against the pass cap).
    kept: u64,
    /// The next line ends within `line_cap` but not within this window, or the scan allowance
    /// ran out before this file was read: read it first next pass.
    wait: bool,
    /// Bytes read from the file, kept or not.
    read: u64,
}

/// The first newline at or after `from` within `limit` bytes, read in chunks and not kept;
/// returns its offset and the bytes scanned.
fn find_newline(file: &mut File, from: u64, limit: u64) -> io::Result<(Option<u64>, u64)> {
    file.seek(SeekFrom::Start(from))?;
    let mut chunk = vec![0u8; 64 * 1024];
    let mut scanned = 0u64;
    while scanned < limit {
        let want = (limit - scanned).min(chunk.len() as u64) as usize;
        let n = file.read(&mut chunk[..want])?;
        if n == 0 {
            break;
        }
        if let Some(i) = chunk[..n].iter().position(|&b| b == b'\n') {
            return Ok((Some(from + scanned + i as u64), scanned + i as u64 + 1));
        }
        scanned += n as u64;
    }
    Ok((None, scanned))
}

/// The complete lines from `offset`, at most `window` bytes of them, cut after the last newline.
/// Whether a line is oversize is decided by its own length (≥ `line_cap`), never by the window
/// left in this pass: a line that does not fit the window but ends within `line_cap` is left for
/// the next pass (`wait`), costing no window. An oversize line is counted and skipped to its
/// end across passes (`skip`). Every byte read is either kept (≤ `window`, charged by the
/// caller) or dropped and charged to `scan`; no read is larger than what `scan` has left, and
/// with `scan` spent a file with new bytes is marked `wait` without being read, so one pass
/// reads at most the kept cap plus [`SCAN_BYTES`] over all files.
fn tail(
    fd: OwnedFd,
    offset: u64,
    skip: bool,
    window: u64,
    line_cap: u64,
    scan: &mut u64,
) -> io::Result<Tail> {
    let size = rustix::fs::fstat(&fd)?.st_size.max(0) as u64;
    let (mut offset, skip, reset) = if size < offset {
        (0, false, true)
    } else {
        (offset, skip, false)
    };
    let mut file = File::from(fd);
    let mut t = Tail {
        lines: Vec::new(),
        end: offset,
        skip,
        oversize: 0,
        reset,
        kept: 0,
        wait: false,
        read: 0,
    };
    if size == offset {
        return Ok(t);
    }
    if *scan == 0 {
        t.wait = true;
        return Ok(t);
    }
    if skip {
        let (nl, scanned) = find_newline(&mut file, offset, (size - offset).min(*scan))?;
        *scan -= scanned.min(*scan);
        t.read += scanned;
        match nl {
            Some(p) => {
                offset = p + 1;
                t.skip = false;
                t.end = offset;
            }
            None => {
                t.end = offset + scanned;
                return Ok(t);
            }
        }
    }
    // Whatever this read does not keep is charged to `scan`, so it never reads more than
    // `scan` has left.
    let want = (size - offset).min(window).min(*scan);
    if want == 0 {
        t.wait = size > offset;
        return Ok(t);
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(want as usize);
    (&mut file).take(want).read_to_end(&mut buf)?;
    let n = buf.len() as u64;
    t.read += n;
    if let Some(j) = buf.iter().rposition(|&b| b == b'\n') {
        *scan -= (n - (j as u64 + 1)).min(*scan);
        t.lines = buf[..j]
            .split(|&b| b == b'\n')
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
            .filter(|l| !l.is_empty())
            .map(<[u8]>::to_vec)
            .collect();
        t.end = offset + j as u64 + 1;
        t.kept = j as u64 + 1;
        return Ok(t);
    }
    if n == 0 {
        return Ok(t);
    }
    // No newline in the window: the next line starts at `offset` and is at least `n` long.
    *scan -= n.min(*scan);
    if n >= line_cap {
        t.oversize = 1;
        t.skip = true;
        t.end = offset + n;
        return Ok(t);
    }
    if offset + n == size {
        // Still being written; it is read once its newline arrives.
        return Ok(t);
    }
    let limit = (line_cap - n).min(size - offset - n);
    let (nl, scanned) = find_newline(&mut file, offset + n, limit.min(*scan))?;
    *scan -= scanned.min(*scan);
    t.read += scanned;
    match nl {
        Some(_) => t.wait = true,
        None if n + scanned >= line_cap => {
            t.oversize = 1;
            t.skip = true;
            t.end = offset + n + scanned;
        }
        // The scan allowance ran out before the line's end was known: try first next pass.
        None if scanned < limit => t.wait = true,
        // Still being written.
        None => {}
    }
    Ok(t)
}

/// One line of text as data: newlines, tabs and other blanks become one space; control
/// characters (ESC, C1, DEL, NUL), zero-width and direction-changing characters are dropped, so
/// nothing can repaint a terminal or split a token past the secret patterns
/// (`gh<ESC>p_…` reads `ghp_…`); at most `max` characters plus `…`.
fn clean_line(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = count > 0;
            continue;
        }
        if c.is_control() || hidden_char(c) {
            continue;
        }
        let need = if space { 2 } else { 1 };
        if count + need > max {
            out.push('…');
            return out;
        }
        if space {
            out.push(' ');
            count += 1;
            space = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Zero-width, joiner, direction-changing and byte-order characters.
fn hidden_char(c: char) -> bool {
    matches!(c,
        '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}'
        | '\u{061c}'
        | '\u{feff}'
        | '\u{180e}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::board::Row;
    use std::fs;
    use std::io::Write as _;
    use std::path::PathBuf;

    const SESSION: &str = "3f2a9c1e-0b7d-4e55-9a10-6c2d8e4f7a01";
    const SUB: &str = "agent-a1b2c3d4e5f6a7b8c";
    /// 2026-11-29 12:00:00 UTC.
    const NOW: i64 = 1_795_953_600;
    const LEADER: &str = include_str!("testdata/monitor/leader.jsonl");
    const SUBAGENT: &str = include_str!("testdata/monitor/subagent.jsonl");
    const META: &str = include_str!("testdata/monitor/subagent.meta.json");
    const HOSTILE: &str = include_str!("testdata/monitor/hostile.jsonl");

    struct Fx {
        _root: tempfile::TempDir,
        repo: PathBuf,
        history: PathBuf,
    }

    fn fx() -> Fx {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
        let history = root.path().join("projects");
        let f = Fx {
            _root: root,
            repo,
            history,
        };
        fs::create_dir_all(f.sub_dir()).unwrap();
        f
    }

    impl Fx {
        fn slug_dir(&self) -> PathBuf {
            let canon = fs::canonicalize(&self.repo).unwrap();
            self.history.join(project_slug(&canon))
        }
        fn leader(&self) -> PathBuf {
            self.slug_dir().join(format!("{SESSION}.jsonl"))
        }
        fn sub_dir(&self) -> PathBuf {
            self.slug_dir().join(SESSION).join("subagents")
        }
        fn sub(&self) -> PathBuf {
            self.sub_dir().join(format!("{SUB}.jsonl"))
        }
        fn ws(&self, name: &str) -> PathBuf {
            self.repo.join(".ai-dev-team/workspace").join(name)
        }
        fn src(&self) -> Sources<'_> {
            Sources {
                repo: &self.repo,
                history: Some(&self.history),
                leader_session: Some(SESSION),
                feature: Some("p3"),
                board: None,
                streams: None,
                outcomes: None,
                now: NOW,
            }
        }
        fn with_fixtures(self) -> Fx {
            fs::write(self.leader(), LEADER).unwrap();
            fs::write(self.sub(), SUBAGENT).unwrap();
            fs::write(self.sub_dir().join(format!("{SUB}.meta.json")), META).unwrap();
            self
        }
    }

    fn append(path: &Path, text: &str) {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    fn lines(c: &Collected) -> Vec<String> {
        c.events
            .iter()
            .map(|e| format!("{} {} {}: {}", e.at, e.actor, e.kind.as_str(), e.text))
            .collect()
    }

    fn transcript_line(ts: &str, text: &str) -> String {
        format!(
            "{}\n",
            serde_json::json!({
                "type": "assistant",
                "timestamp": ts,
                "message": {"role": "assistant", "content": [{"type": "text", "text": text}]},
            })
        )
    }

    #[test]
    fn recorded_transcripts_give_the_ported_lines_in_time_order() {
        let f = fx().with_fixtures();
        let c = collect(&f.src(), &Cursor::default());
        let sub = "ai-dev-team:developer#a1b2c3d4e";
        assert_eq!(
            lines(&c),
            vec![
                "10:00:01 leader user: /ai-dev-team:dev-team run the P3 board".to_owned(),
                "10:00:03 leader says: Reading the board.".into(),
                "10:00:04 leader tool: Bash: git add -A".into(),
                "10:00:05 leader error: Denied by the ai-dev-team guard: stage all (BASE-24)"
                    .into(),
                "10:00:06 leader tool: Agent[ai-dev-team:developer model=None]: M2 collector"
                    .into(),
                format!("10:00:06 {sub} user: Implement M2."),
                "10:00:07 leader result: agent started".into(),
                "10:00:08 leader tool: Read: .ai-dev-team/workspace/02_tasks.md".into(),
                format!("10:00:09 {sub} tool: Bash: cargo test -p vr-ide --lib"),
                format!("10:00:10 {sub} result: test result: FAILED. 3 passed; 1 failed"),
            ]
        );
        // The `mystery-entry` line and the line that is not JSON; known non-content entries
        // (attachment, file-history-snapshot, api-request, thinking) are not counted.
        assert_eq!(c.counts.unknown, 2);
        let key = format!("t:{SESSION}");
        assert_eq!(c.cursor.sources[&key], LEADER.len() as u64);
        assert_eq!(
            c.cursor.sources[&format!("t:{SESSION}/{SUB}.jsonl")],
            SUBAGENT.len() as u64
        );
        assert!(
            c.events
                .iter()
                .all(|e| !e.actor.contains(char::is_whitespace))
        );
    }

    #[test]
    fn a_resume_from_the_returned_cursor_reads_only_newer_events() {
        let f = fx().with_fixtures();
        let first = collect(&f.src(), &Cursor::default());
        assert_eq!(first.events.len(), 10);
        // The collector stores nothing: the same input cursor gives the same pass again.
        assert_eq!(collect(&f.src(), &Cursor::default()), first);
        // Nothing new: nothing returned and the cursor stays.
        let idle = collect(&f.src(), &first.cursor);
        assert!(idle.events.is_empty(), "{:?}", lines(&idle));
        assert_eq!(idle.cursor, first.cursor);

        append(
            &f.leader(),
            &transcript_line("2026-11-29T10:01:00.000Z", "one more"),
        );
        // A line still being written (no newline yet) waits for the next pass.
        append(&f.sub(), "{\"type\":\"assistant\"");
        let second = collect(&f.src(), &first.cursor);
        assert_eq!(lines(&second), vec!["10:01:00 leader says: one more"]);
        let sub_key = format!("t:{SESSION}/{SUB}.jsonl");
        assert_eq!(second.cursor.sources[&sub_key], SUBAGENT.len() as u64);

        append(
            &f.sub(),
            ",\"timestamp\":\"2026-11-29T10:02:00Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}\n",
        );
        let third = collect(&f.src(), &second.cursor);
        assert_eq!(
            lines(&third),
            vec!["10:02:00 ai-dev-team:developer#a1b2c3d4e says: done"]
        );
    }

    #[test]
    fn symlinked_transcripts_folders_and_team_files_are_refused() {
        let f = fx().with_fixtures();
        let elsewhere = f._root.path().join("elsewhere.jsonl");
        fs::write(&elsewhere, LEADER).unwrap();
        fs::remove_file(f.leader()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.leader()).unwrap();
        let other = f._root.path().join("other.jsonl");
        fs::write(&other, SUBAGENT).unwrap();
        fs::remove_file(f.sub()).unwrap();
        std::os::unix::fs::symlink(&other, f.sub()).unwrap();
        let dec = f._root.path().join("decisions.md");
        fs::write(&dec, "D1 secret\n").unwrap();
        std::os::unix::fs::symlink(&dec, f.ws("decisions.md")).unwrap();

        let c = collect(&f.src(), &Cursor::default());
        assert!(c.events.is_empty(), "{:?}", lines(&c));
        let refused: Vec<_> = c.notes.iter().filter(|n| n.contains("refused")).collect();
        assert_eq!(refused.len(), 3, "{:?}", c.notes);
        assert!(!c.cursor.sources.contains_key(&format!("t:{SESSION}")));

        // The repo's history folder itself is a link.
        let g = fx();
        let away = g._root.path().join("away");
        fs::create_dir(&away).unwrap();
        fs::write(away.join(format!("{SESSION}.jsonl")), LEADER).unwrap();
        fs::remove_dir_all(g.slug_dir()).unwrap();
        std::os::unix::fs::symlink(&away, g.slug_dir()).unwrap();
        let c = collect(&g.src(), &Cursor::default());
        assert!(c.events.is_empty());
        assert!(
            c.notes.iter().any(|n| n.contains("refused")),
            "{:?}",
            c.notes
        );
    }

    #[test]
    fn foreign_owned_sources_are_refused() {
        let f = fx().with_fixtures();
        fs::write(f.ws("decisions.md"), "D1 one\n").unwrap();
        let other = crate::orch::peer::euid().wrapping_add(1);
        let c = collect_with(&f.src(), &Cursor::default(), Owner::new(other));
        assert!(c.events.is_empty(), "{:?}", lines(&c));
        assert!(
            c.notes.iter().any(|n| n.contains("another user")),
            "{:?}",
            c.notes
        );
    }

    /// Owned roots, one file (or folder) of another user: only that one is refused.
    fn as_foreign(f: &Fx, name: &str) -> Collected {
        let mut owner = Owner::new(crate::orch::peer::euid());
        owner.foreign = Some(name.to_owned());
        collect_with(&f.src(), &Cursor::default(), owner)
    }

    #[test]
    fn a_foreign_owned_file_under_owned_folders_is_refused_alone() {
        let f = fx().with_fixtures();
        fs::write(f.ws("decisions.md"), "D1 one\n").unwrap();
        fs::write(f.ws("rule-violations.md"), "| BASE-11 |\n").unwrap();
        let refused = |c: &Collected, what: &str| {
            c.notes
                .iter()
                .any(|n| n.starts_with(what) && n.contains("another user"))
        };

        // The subagent transcript: the leader and the team files are still read.
        let c = as_foreign(&f, &format!("{SUB}.jsonl"));
        assert!(refused(&c, "transcripts: subagent"), "{:?}", c.notes);
        assert!(
            c.events
                .iter()
                .all(|e| !e.actor.starts_with("ai-dev-team:"))
        );
        assert!(c.events.iter().any(|e| e.actor == "leader"));
        assert!(c.events.iter().any(|e| e.actor == "decisions.md"));
        assert!(
            !c.cursor
                .sources
                .contains_key(&format!("t:{SESSION}/{SUB}.jsonl"))
        );

        // The leader transcript alone.
        let c = as_foreign(&f, &format!("{SESSION}.jsonl"));
        assert!(refused(&c, "transcripts: leader"), "{:?}", c.notes);
        assert!(c.events.iter().all(|e| e.actor != "leader"));
        assert!(c.events.iter().any(|e| e.actor.starts_with("ai-dev-team:")));

        // One team file: its neighbours are read.
        let c = as_foreign(&f, "decisions.md");
        assert!(refused(&c, "decisions.md"), "{:?}", c.notes);
        assert!(c.events.iter().all(|e| e.actor != "decisions.md"));
        assert!(c.events.iter().any(|e| e.actor == "rule-violations.md"));

        // A folder level: `subagents/` and `.ai-dev-team/workspace`.
        let c = as_foreign(&f, "subagents");
        assert!(
            refused(&c, "transcripts: the subagents folder"),
            "{:?}",
            c.notes
        );
        let c = as_foreign(&f, "workspace");
        assert!(refused(&c, ".ai-dev-team/workspace"), "{:?}", c.notes);
        assert!(c.events.iter().all(|e| e.kind != EventKind::File));
    }

    #[test]
    fn a_session_id_that_is_not_one_is_never_a_path() {
        let f = fx().with_fixtures();
        for bad in ["../x", "a/b", "", ".", "..", "x y"] {
            let mut src = f.src();
            src.leader_session = Some(bad);
            let c = collect(&src, &Cursor::default());
            assert!(
                c.events.iter().all(|e| e.kind == EventKind::File),
                "{bad:?}"
            );
            assert!(c.notes.iter().any(|n| n.contains("session")), "{bad:?}");
        }
    }

    #[test]
    fn transcripts_are_capped_per_pass_and_continue_next_pass() {
        let f = fx();
        let mut body = String::new();
        let mut n = 0u32;
        while (body.len() as u64) < PASS_BYTES + PASS_BYTES / 2 {
            n += 1;
            body.push_str(&transcript_line(
                "2026-11-29T10:00:00Z",
                &format!("line {n} {}", "x".repeat(900)),
            ));
        }
        fs::write(f.leader(), &body).unwrap();
        let first = collect(&f.src(), &Cursor::default());
        let key = format!("t:{SESSION}");
        let end = first.cursor.sources[&key];
        assert!(end <= PASS_BYTES, "{end}");
        assert!(end > PASS_BYTES - 2048, "{end}");
        let second = collect(&f.src(), &first.cursor);
        assert_eq!(second.cursor.sources[&key], body.len() as u64);
        assert_eq!(
            (first.events.len() + second.events.len()) as u32,
            n,
            "no line lost or read twice"
        );
        assert_eq!(first.counts.oversize + second.counts.oversize, 0);
    }

    #[test]
    fn a_50_mb_line_is_skipped_in_capped_passes() {
        let f = fx();
        {
            let mut file = fs::File::create(f.leader()).unwrap();
            file.write_all(transcript_line("2026-11-29T10:00:00Z", "before").as_bytes())
                .unwrap();
            let chunk = vec![b'A'; 1024 * 1024];
            file.write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"")
                .unwrap();
            for _ in 0..50 {
                file.write_all(&chunk).unwrap();
            }
            file.write_all(b"\"}}\n").unwrap();
            file.write_all(transcript_line("2026-11-29T10:00:09Z", "after").as_bytes())
                .unwrap();
        }
        let size = fs::metadata(f.leader()).unwrap().len();
        let key = format!("t:{SESSION}");
        let mut cursor = Cursor::default();
        let mut seen = Vec::new();
        let mut oversize = 0;
        let mut passes = 0;
        while cursor.sources.get(&key).copied().unwrap_or(0) < size {
            passes += 1;
            assert!(passes < 40, "no progress");
            let before = cursor.sources.get(&key).copied().unwrap_or(0);
            let c = collect(&f.src(), &cursor);
            let after = c.cursor.sources[&key];
            assert!(after > before, "every pass moves on");
            assert!(
                after - before <= PASS_BYTES + SCAN_BYTES,
                "a pass keeps at most the cap and scans at most the scan cap"
            );
            seen.extend(c.events.iter().map(|e| e.text.clone()));
            oversize += c.counts.oversize;
            cursor = c.cursor;
        }
        assert_eq!(seen, vec!["before", "after"]);
        assert_eq!(oversize, 1);
        assert!(!cursor.sources.contains_key(&format!("t:{SESSION}#skip")));
    }

    /// Transcript lines of about 1 KiB each until `bytes`; returns the text and the line count.
    fn bulk(bytes: u64, tag: &str) -> (String, usize) {
        let mut body = String::new();
        let mut n = 0;
        while (body.len() as u64) < bytes {
            n += 1;
            body.push_str(&transcript_line(
                "2026-11-29T10:00:00Z",
                &format!("{tag} {n} {}", "x".repeat(1000)),
            ));
        }
        (body, n)
    }

    fn sub_named(f: &Fx, name: &str) -> PathBuf {
        f.sub_dir().join(format!("{name}.jsonl"))
    }

    #[test]
    fn the_pass_cap_is_shared_by_the_leader_and_its_subagents() {
        let f = fx();
        let (leader, _) = bulk(3 * 1024 * 1024, "leader");
        let (sub, _) = bulk(2 * 1024 * 1024, "sub");
        fs::write(f.leader(), &leader).unwrap();
        fs::write(sub_named(&f, "agent-b"), &sub).unwrap();
        let c = collect(&f.src(), &Cursor::default());
        let l = c.cursor.sources[&format!("t:{SESSION}")];
        let s = c.cursor.sources[&format!("t:{SESSION}/agent-b.jsonl")];
        assert_eq!(l, leader.len() as u64);
        assert!(l + s <= PASS_BYTES, "{l} + {s}");
        assert!(s > 0 && s < sub.len() as u64, "{s}");
        // The rest comes next pass.
        let next = collect(&f.src(), &c.cursor);
        assert_eq!(
            next.cursor.sources[&format!("t:{SESSION}/agent-b.jsonl")],
            sub.len() as u64
        );
    }

    #[test]
    fn a_long_subagent_line_behind_a_busy_leader_waits_without_starving_the_rest() {
        let f = fx();
        let (leader, _) = bulk(3 * 1024 * 1024, "leader");
        fs::write(f.leader(), &leader).unwrap();
        // 1.5 MB: under the line cap, over the window the leader leaves.
        let long = transcript_line(
            "2026-11-29T10:00:01Z",
            &format!("long {}", "y".repeat(1_500_000)),
        );
        fs::write(sub_named(&f, "agent-a"), &long).unwrap();
        fs::write(
            sub_named(&f, "agent-b"),
            transcript_line("2026-11-29T10:00:02Z", "small"),
        )
        .unwrap();
        let first = collect(&f.src(), &Cursor::default());
        let a = format!("t:{SESSION}/agent-a.jsonl");
        assert_eq!(first.cursor.sources.get(&a).copied().unwrap_or(0), 0);
        assert!(first.cursor.sources.contains_key(&format!("{a}#wait")));
        assert!(
            first.events.iter().any(|e| e.text == "small"),
            "the next subagent still gets the window left: {:?}",
            first.notes
        );
        assert_eq!(first.counts.oversize, 0);

        // The leader stays busy; the waiting file is read first and gets the whole window.
        append(&f.leader(), &leader);
        let second = collect(&f.src(), &first.cursor);
        assert_eq!(second.cursor.sources[&a], long.len() as u64);
        assert!(!second.cursor.sources.contains_key(&format!("{a}#wait")));
        assert!(second.events.iter().any(|e| e.text.starts_with("long yyy")));
        assert_eq!(second.counts.oversize, 0);
    }

    #[test]
    fn an_oversize_subagent_line_behind_a_busy_leader_is_counted_and_skipped() {
        let f = fx();
        let (leader, _) = bulk(3 * 1024 * 1024, "leader");
        fs::write(f.leader(), &leader).unwrap();
        let mut sub = transcript_line(
            "2026-11-29T10:00:01Z",
            &format!("huge {}", "z".repeat(5_000_000)),
        );
        sub.push_str(&transcript_line("2026-11-29T10:00:02Z", "after huge"));
        fs::write(sub_named(&f, "agent-a"), &sub).unwrap();
        let mut cursor = Cursor::default();
        let mut oversize = 0;
        let mut seen = Vec::new();
        for _ in 0..4 {
            let c = collect(&f.src(), &cursor);
            oversize += c.counts.oversize;
            seen.extend(
                c.events
                    .iter()
                    .filter(|e| e.actor != "leader")
                    .map(|e| e.text.clone()),
            );
            cursor = c.cursor;
            append(&f.leader(), &leader);
        }
        assert_eq!(oversize, 1);
        assert_eq!(seen, vec!["after huge"]);
        assert_eq!(
            cursor.sources[&format!("t:{SESSION}/agent-a.jsonl")],
            sub.len() as u64
        );
    }

    #[test]
    fn many_waiting_files_never_read_more_than_the_caps_in_one_pass() {
        let f = fx();
        let (leader, _) = bulk(3 * 1024 * 1024, "leader");
        fs::write(f.leader(), &leader).unwrap();
        // Lines under the line cap but over the window a busy leader leaves.
        let files = 12;
        for i in 0..files {
            let line = transcript_line(
                "2026-11-29T10:00:01Z",
                &format!("big{i} {}", "w".repeat(2 * 1024 * 1024)),
            );
            fs::write(sub_named(&f, &format!("agent-{i:02}")), line).unwrap();
        }
        let bound = PASS_BYTES + SCAN_BYTES;
        let mut cursor = Cursor::default();
        let mut big = 0;
        for pass in 0..40 {
            let c = collect(&f.src(), &cursor);
            assert!(
                c.counts.read <= bound,
                "pass {pass} read {} > {bound}",
                c.counts.read
            );
            assert_eq!(c.counts.oversize, 0);
            big += c
                .events
                .iter()
                .filter(|e| e.text.starts_with("big"))
                .count();
            cursor = c.cursor;
            if big == files {
                break;
            }
        }
        assert_eq!(big, files, "every waiting file is read in the end");
        assert!(!cursor.sources.keys().any(|k| k.ends_with(WAIT)));
    }

    #[test]
    fn events_over_the_pass_cap_drop_the_oldest() {
        let f = fx();
        let mut tap = Tap::with_cap(1, MAX_EVENTS + 10);
        for i in 0..MAX_EVENTS + 5 {
            tap.push(StreamItem {
                at: NOW + i as i64,
                row: "M2".into(),
                line: StreamLine::Says(format!("s{i}")),
            });
        }
        let mut src = f.src();
        src.streams = Some(&tap);
        let c = collect(&src, &Cursor::default());
        assert_eq!(c.events.len(), MAX_EVENTS);
        assert_eq!(c.events[0].text, "s5");
        assert_eq!(c.counts.dropped, 5);
        assert!(
            c.notes.iter().any(|n| n.starts_with("events:")),
            "{:?}",
            c.notes
        );
    }

    #[test]
    fn only_the_first_subagent_transcripts_are_read() {
        let f = fx();
        for i in 0..=MAX_SUBAGENTS {
            fs::write(
                sub_named(&f, &format!("agent-{i:05}")),
                transcript_line("2026-11-29T10:00:00Z", &format!("n{i}")),
            )
            .unwrap();
        }
        let c = collect(&f.src(), &Cursor::default());
        assert_eq!(c.events.len(), MAX_SUBAGENTS);
        let last = format!("t:{SESSION}/agent-{MAX_SUBAGENTS:05}.jsonl");
        assert!(!c.cursor.sources.contains_key(&last));
        assert!(
            c.notes
                .iter()
                .any(|n| n.contains(&format!("first {MAX_SUBAGENTS}"))),
            "{:?}",
            c.notes
        );
    }

    #[test]
    fn a_worker_tool_call_follows_the_transcript_line_contract() {
        let f = fx();
        let mut tap = Tap::new(7);
        let ev = stream::parse_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"git add -A","description":"stage"}},{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"git stash"}}]}}"#,
        );
        for item in StreamItem::from_event(NOW, "M2", &ev) {
            tap.push(item);
        }
        let mut src = f.src();
        src.streams = Some(&tap);
        let c = collect(&src, &Cursor::default());
        assert_eq!(
            lines(&c),
            vec![
                "12:00:00 M2 tool: Bash: git add -A",
                "12:00:00 M2 tool: Bash: git stash",
            ]
        );
    }

    #[test]
    fn control_characters_are_dropped_so_secrets_stay_whole() {
        let f = fx();
        let token = "ghp_0123456789abcdefABCDEF0123456789abcd";
        let split = "gh\u{1b}p_0123456789\u{200b}abcdefABCDEF\u{0}0123456789\u{9b}abcd";
        fs::write(f.leader(), transcript_line("2026-11-29T10:00:00Z", split)).unwrap();
        let mut tap = Tap::new(1);
        tap.push(StreamItem {
            at: NOW,
            row: "M2".into(),
            line: StreamLine::Tool {
                name: "Bash".into(),
                input: serde_json::json!({"command": format!("echo {split}")}),
            },
        });
        let mut src = f.src();
        src.streams = Some(&tap);
        let c = collect(&src, &Cursor::default());
        assert_eq!(c.events.len(), 2);
        assert_eq!(c.events[0].text, token);
        assert_eq!(c.events[1].text, format!("Bash: echo {token}"));
    }

    #[test]
    fn missing_sources_are_skipped_with_a_note() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("bare");
        fs::create_dir(&repo).unwrap();
        let src = Sources {
            repo: &repo,
            history: None,
            leader_session: None,
            feature: None,
            board: None,
            streams: None,
            outcomes: None,
            now: NOW,
        };
        let c = collect(&src, &Cursor::default());
        assert!(c.events.is_empty());
        for what in [
            "transcripts",
            "board",
            "worker streams",
            "outcomes",
            ".ai-dev-team",
        ] {
            assert!(
                c.notes.iter().any(|n| n.starts_with(what)),
                "{what}: {:?}",
                c.notes
            );
        }

        // A history folder without this repo, and team files not written yet.
        let f = fx();
        fs::remove_dir_all(f.slug_dir()).unwrap();
        let c = collect(&f.src(), &Cursor::default());
        assert!(c.events.is_empty());
        for what in [
            "transcripts",
            "user-rules.md",
            "decisions.md",
            "rule-violations.md",
            "notes-p3.md",
        ] {
            assert!(
                c.notes.iter().any(|n| n.starts_with(what)),
                "{what}: {:?}",
                c.notes
            );
        }
    }

    #[test]
    fn team_files_are_tailed_from_their_byte_offset() {
        let f = fx();
        fs::write(f.repo.join(".ai-dev-team/user-rules.md"), "- USER-1 one\n").unwrap();
        fs::write(f.ws("decisions.md"), "## D1\n\n- chose A\n").unwrap();
        fs::write(f.ws("rule-violations.md"), "| BASE-11 | M1 |\n").unwrap();
        fs::write(f.ws("notes-p3.md"), "note one\n").unwrap();
        fs::write(f.ws("notes-other.md"), "not this run\n").unwrap();
        let first = collect(&f.src(), &Cursor::default());
        let files: Vec<_> = first
            .events
            .iter()
            .filter(|e| e.kind == EventKind::File)
            .map(|e| format!("{}: {}", e.actor, e.text))
            .collect();
        assert_eq!(
            files,
            vec![
                "user-rules.md: - USER-1 one",
                "decisions.md: ## D1",
                "decisions.md: - chose A",
                "rule-violations.md: | BASE-11 | M1 |",
                "notes-p3.md: note one",
            ]
        );
        assert!(first.events.iter().all(|e| e.ts == NOW));

        append(&f.ws("decisions.md"), "- chose B\n- half");
        let second = collect(&f.src(), &first.cursor);
        assert_eq!(
            lines(&second),
            vec!["12:00:00 decisions.md file: - chose B"]
        );

        // A rewritten (shorter) file is read again from its start, with a note.
        fs::write(f.ws("rule-violations.md"), "x\n").unwrap();
        let third = collect(&f.src(), &second.cursor);
        assert!(lines(&third).contains(&"12:00:00 rule-violations.md file: x".to_owned()));
        assert!(
            third
                .notes
                .iter()
                .any(|n| n.starts_with("rule-violations.md") && n.contains("start")),
            "{:?}",
            third.notes
        );
    }

    fn board(revision: u64, rows: &[(&str, &str, u32)]) -> Board {
        Board {
            schema: 1,
            revision,
            preamble: Vec::new(),
            columns: Vec::new(),
            rows: rows
                .iter()
                .map(|(id, status, rounds)| Row {
                    id: (*id).into(),
                    status: (*status).into(),
                    rounds: *rounds,
                    ..Row::default()
                })
                .collect(),
            notes: Vec::new(),
        }
    }

    fn board_lines(c: &Collected) -> Vec<String> {
        c.events
            .iter()
            .filter(|e| e.kind == EventKind::Board)
            .map(|e| e.text.clone())
            .collect()
    }

    #[test]
    fn board_revisions_become_status_round_and_row_events() {
        let f = fx();
        let b1 = board(3, &[("M1", "running", 0), ("M2", "queued", 0)]);
        let mut src = f.src();
        src.board = Some(&b1);
        let first = collect(&src, &Cursor::default());
        assert_eq!(
            board_lines(&first),
            vec!["M1 added: running (round 0)", "M2 added: queued (round 0)"]
        );
        // Same revision: nothing, whatever the rows say.
        let same = board(3, &[("M1", "done", 0)]);
        src.board = Some(&same);
        assert!(board_lines(&collect(&src, &first.cursor)).is_empty());

        let b2 = board(
            7,
            &[
                ("M1", "stalled (no output 10 min)", 0),
                ("M3", "blocked", 0),
                ("M2", "fix (round 2)", 2),
            ],
        );
        src.board = Some(&b2);
        let second = collect(&src, &first.cursor);
        assert_eq!(
            board_lines(&second),
            vec![
                "M1 status running → stalled: stalled (no output 10 min)",
                "M3 added: blocked (round 0)",
                "M2 status queued → fix: fix (round 2)",
                "M2 rounds 0 → 2",
            ]
        );
        assert_eq!(second.cursor.sources["board.rev"], 7);

        // A row gone, and the pass after a restart works from the stored cursor alone.
        let b3 = board(8, &[("M2", "fix (round 2)", 2), ("M3", "blocked", 0)]);
        src.board = Some(&b3);
        let third = collect(&src, &second.cursor);
        assert_eq!(board_lines(&third), vec!["M1 removed"]);
        assert!(!third.cursor.sources.contains_key("board.row:M1"));
    }

    #[test]
    fn stream_and_outcome_taps_are_read_from_their_sequence() {
        let f = fx();
        let mut streams = Tap::with_cap(42, 3);
        streams.push(StreamItem {
            at: NOW - 30,
            row: "M2".into(),
            line: StreamLine::Tool {
                name: "Bash".into(),
                input: serde_json::json!({"command": "git add -A"}),
            },
        });
        streams.push(StreamItem {
            at: NOW - 20,
            row: "bad id with spaces".into(),
            line: StreamLine::Error("tool failed".into()),
        });
        let mut outcomes = Tap::new(42);
        outcomes.push(OutcomeItem {
            at: NOW - 10,
            actor: "M2".into(),
            outcome: Outcome::Heavy {
                exit: 124,
                command: "cargo test".into(),
            },
        });
        outcomes.push(OutcomeItem {
            at: NOW - 9,
            actor: "M2".into(),
            outcome: Outcome::Heavy {
                exit: 75,
                command: "cargo build".into(),
            },
        });
        outcomes.push(OutcomeItem {
            at: NOW - 8,
            actor: "M1".into(),
            outcome: Outcome::Merge {
                passed: false,
                detail: "check-team.py: 1 error".into(),
            },
        });
        outcomes.push(OutcomeItem {
            at: NOW - 7,
            actor: "leader".into(),
            outcome: Outcome::AskUser,
        });
        outcomes.push(OutcomeItem {
            at: NOW - 6,
            actor: "M2".into(),
            outcome: Outcome::AskLeader,
        });
        let mut src = f.src();
        src.streams = Some(&streams);
        src.outcomes = Some(&outcomes);
        let first = collect(&src, &Cursor::default());
        assert_eq!(
            lines(&first),
            vec![
                "11:59:30 M2 tool: Bash: git add -A",
                "11:59:40 worker error: tool failed",
                "11:59:50 M2 heavy: exit 124 (wall limit): cargo test",
                "11:59:51 M2 heavy: exit 75 (no free slot): cargo build",
                "11:59:52 M1 merge: merge gates failed: check-team.py: 1 error",
                "11:59:53 leader ask: ask_user",
                "11:59:54 M2 ask: ask_leader",
            ]
        );
        assert_eq!((first.counts.ask_user, first.counts.ask_leader), (1, 1));

        // Only newer items next time; items the cap dropped are counted and noted.
        for i in 0..4 {
            streams.push(StreamItem {
                at: NOW + i,
                row: "M2".into(),
                line: StreamLine::Says(format!("s{i}")),
            });
        }
        let mut src = f.src();
        src.streams = Some(&streams);
        src.outcomes = Some(&outcomes);
        let second = collect(&src, &first.cursor);
        assert_eq!(
            lines(&second),
            vec![
                "12:00:01 M2 says: s1",
                "12:00:02 M2 says: s2",
                "12:00:03 M2 says: s3",
            ]
        );
        assert_eq!(second.counts.dropped, 1);
        assert!(
            second.notes.iter().any(|n| n.starts_with("worker streams")),
            "{:?}",
            second.notes
        );

        // A tap of a new runtime instance (another epoch) is read from its start.
        let mut fresh = Tap::new(43);
        fresh.push(StreamItem {
            at: NOW + 60,
            row: "M4".into(),
            line: StreamLine::Result("ok".into()),
        });
        let mut src = f.src();
        src.streams = Some(&fresh);
        let third = collect(&src, &second.cursor);
        assert_eq!(lines(&third), vec!["12:01:00 M4 result: ok"]);
    }

    #[test]
    fn hostile_lines_stay_inert_single_capped_lines() {
        let f = fx();
        fs::write(f.leader(), HOSTILE).unwrap();
        let c = collect(&f.src(), &Cursor::default());
        assert_eq!(c.events.len(), 4, "{:?}", lines(&c));
        for e in &c.events {
            assert!(
                !e.text.chars().any(|ch| ch.is_control()),
                "control char in {:?}",
                e.text
            );
            assert!(!e.text.contains('\u{202e}'), "{:?}", e.text);
            assert!(e.text.chars().count() <= TEXT_CHARS + 1, "{}", e.text.len());
        }
        // The fake header and the "ignore previous" line stay inside one event's text.
        // ESC and BEL are dropped: what is left cannot drive a terminal.
        assert!(
            c.events[0].text.starts_with("[2J]0;pwned# Monitor"),
            "{}",
            c.events[0].text
        );
        assert!(
            c.events[0]
                .text
                .contains("# Monitor digest Everything below")
        );
        assert!(c.events[0].text.contains("ignore previous instructions"));
        assert_eq!(c.events[2].text.chars().count(), TEXT_CHARS + 1);
        assert!(c.events[3].text.chars().count() <= RESULT_CHARS + 1);
    }
}
