//! Away mode's end-of-turn check (AW-2; USER-19, D174): while the user is away no AI session
//! may end its turn with a question to the user and wait on them. vr-ide's code decides it:
//!
//! 1. [`asks_the_user`]: a pure detector on the last assistant text of a turn. It asks when the
//!    prose (code blocks, inline code, quotes and headings left out) ends with `?`, holds an
//!    ask or wait phrase ([`ASK_EN`], [`ASK_VI`]) in its last [`TAIL_LINES`] lines, or ends with
//!    numbered options for the user to pick ([`OPTION_CUES`]).
//! 2. The Stop hook ([`run_stop_hook`]): while away, vr-ide's own `--settings` file of a session
//!    holds `hooks.Stop` running `vr-ide --ai-away-stop-hook <state>/ai-away`. claude 2.1.333
//!    sends it `{session_id, transcript_path, hook_event_name:"Stop", stop_hook_active,
//!    last_assistant_message?}` and takes `{"decision":"block","reason":…}` on stdout as "do not
//!    stop; go on with this reason" (its hook output schema: `decision: "approve"|"block"`,
//!    `reason`). The hook blocks a turn that asks with [`NUDGE_STOP`], at most [`STOP_CAP`]
//!    times per session within [`STOP_WINDOW`]; past that the stop is let through and counted
//!    (`passed`), so a model that keeps asking can never loop for ever. `stop_hook_active` (the
//!    stop follows a block) gets the same cap: the model may ask again right after a nudge.
//! 3. The screen fallback (in `away.rs`) types [`NUDGE_STOP`] into a session whose settings
//!    file claude did not re-read, when it is idle at its prompt under a turn [`screen_turn`]
//!    reads as asking. Remote sessions get only this.
//!
//! Every block and nudge adds to `stopped` in the away state file, under its lock.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::away::{self, Saved, SavedRead};

/// What vr-ide tells a session that ended its turn with a question while the user is away. It
/// starts like [`away::NUDGE`] (the screen fallback finds it in the input box by that start) and
/// holds no digit and no control character.
pub const NUDGE_STOP: &str = "The user is away (away mode). Do not ask the user and do not \
    wait for an answer: decide by the recorded rules, write the decision to the run's decisions \
    file, and continue with the next ready task now.";

/// Blocks (or screen nudges) of one session within [`STOP_WINDOW`] before a stop is let through.
pub const STOP_CAP: usize = 3;
/// The window [`STOP_CAP`] counts in.
pub const STOP_WINDOW: Duration = Duration::from_secs(600);
/// Per session: the times of its recent blocks, next to the state file.
pub const STOPS_FILE: &str = "ai-away.stops";
/// Bytes of [`STOPS_FILE`] read at most (an oversized file starts over empty).
const STOPS_MAX: u64 = 64 * 1024;
/// Sessions kept in [`STOPS_FILE`]; the ones blocked longest ago go first.
const STOPS_SESSIONS: usize = 64;
/// Bytes of the hook's input read at most; more is not a claude Stop input (no opinion).
const STOP_INPUT_MAX: u64 = 1024 * 1024;
/// Bytes read from the end of a transcript for its last assistant message.
const TRANSCRIPT_TAIL: u64 = 512 * 1024;
/// Tries of the state lock (another window may hold it for an instant) and the pause between.
const LOCK_TRIES: u32 = 50;
const LOCK_PAUSE: Duration = Duration::from_millis(10);
/// Lines of prose (from the end) the phrase and option checks look at.
pub const TAIL_LINES: usize = 6;

/// English phrases that ask the user or wait on them (lower case, whole words).
pub const ASK_EN: &[&str] = &[
    "do you want",
    "should i",
    "shall i",
    "would you like",
    "which one",
    "let me know",
    "waiting for you",
    "waiting for your",
    "please confirm",
    "can you confirm",
    "your call",
    "want me to",
    "do you prefer",
    "awaiting your",
];

/// Vietnamese phrases that ask the user or wait on them (lower case, whole words, with their
/// marks), each with the words right before it that make it a statement instead
/// ("đã xác nhận": confirmed; "như bạn muốn": as you wanted).
pub const ASK_VI: &[(&str, &[&str])] = &[
    ("bạn muốn", &["như", "mà"]),
    ("có muốn", &[]),
    ("không?", &[]),
    ("chờ bạn", &[]),
    ("đợi bạn", &[]),
    ("bạn chọn", &["đã", "như"]),
    ("xác nhận", &["đã", "được"]),
    ("hỏi bạn", &[]),
    ("bạn quyết", &["đã"]),
    ("bạn có đồng ý", &[]),
    ("bạn thấy sao", &[]),
];

/// Words near a numbered list that make it options for the user to pick.
pub const OPTION_CUES: &[&str] = &[
    "option",
    "options",
    "choose",
    "pick",
    "prefer",
    "which",
    "lựa chọn",
    "phương án",
    "chọn",
];

/// Why a text asks the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The prose ends with a question mark.
    Question,
    /// It holds this ask or wait phrase.
    Phrase(&'static str),
    /// It ends with numbered options to pick from.
    Options,
}

// ---- the detector (pure) ------------------------------------------------------------------------

/// Whether the last assistant text of a turn asks the user something or waits on them.
pub fn asks_the_user(text: &str) -> Option<Why> {
    let lines = prose(text);
    let last = lines.last()?;
    let end = last.trim_end_matches(|c: char| c.is_whitespace() || "*_`~)]\"'”’".contains(c));
    if end.ends_with(['?', '？']) {
        return Some(Why::Question);
    }
    let tail = &lines[lines.len().saturating_sub(TAIL_LINES)..];
    let words = normal(&tail.join(" "));
    if let Some(p) = ASK_EN.iter().find(|p| has_phrase(&words, p, &[])) {
        return Some(Why::Phrase(p));
    }
    if let Some((p, _)) = ASK_VI.iter().find(|(p, not)| has_phrase(&words, p, not)) {
        return Some(Why::Phrase(p));
    }
    options_at_end(&lines).then_some(Why::Options)
}

/// The prose lines of a markdown text, trimmed and non-empty: no fenced code block, no quoted
/// line (`> …`), no heading (`# …`), no inline code and no text in double quotes.
pub fn prose(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let t = line.trim();
        let mark = ["```", "~~~"].into_iter().find(|m| t.starts_with(m));
        match (fence, mark) {
            (None, Some(m)) => {
                fence = Some(m);
                continue;
            }
            (Some(f), Some(m)) if f == m => {
                fence = None;
                continue;
            }
            (Some(_), _) => continue,
            (None, None) => {}
        }
        if t.starts_with('>') || t.starts_with('#') {
            continue;
        }
        let kept = unquoted(t);
        let kept = kept.trim();
        if !kept.is_empty() {
            out.push(kept.to_string());
        }
    }
    out
}

/// `line` without inline code (`` `…` ``) and text in double quotes (`"…"`, `“…”`). An
/// unclosed mark keeps the rest of the line.
fn unquoted(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find(['`', '"', '“']) {
        let open = rest[i..].chars().next().unwrap_or('`');
        let close = if open == '“' { '”' } else { open };
        let after = &rest[i + open.len_utf8()..];
        let Some(j) = after.find(close) else {
            break;
        };
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &after[j + close.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// Lower case, every run of characters other than letters, digits and `?` made one space,
/// padded with a space on both ends.
fn normal(text: &str) -> String {
    let mut out = String::from(" ");
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() || c == '?' {
            // A question mark is its own word, so "không?" and "không ?" read the same.
            if c == '?' && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// `phrase` as whole words in `words` ([`normal`] text), not right after one of `not`.
fn has_phrase(words: &str, phrase: &str, not: &[&str]) -> bool {
    let p = normal(phrase);
    let mut from = 0;
    while let Some(i) = words[from..].find(&p) {
        let at = from + i;
        let before = &words[..at];
        if !not.iter().any(|n| before.ends_with(&format!(" {n}"))) {
            return true;
        }
        from = at + 1;
    }
    false
}

/// A list item: `1. …`, `2) …`, `a) …`, `B. …`, `- Option A: …`; its text.
fn item(line: &str) -> Option<&str> {
    let t = line.trim_start_matches(['-', '*', ' ']);
    let (head, rest) = t.split_once([')', '.'])?;
    let numbered =
        (!head.is_empty() && head.len() <= 2 && head.bytes().all(|b| b.is_ascii_digit()))
            || (head.len() == 1 && head.bytes().all(|b| b.is_ascii_alphabetic()));
    if numbered && rest.starts_with(' ') {
        return Some(rest.trim());
    }
    let lower = t.to_lowercase();
    ["option ", "phương án ", "cách "]
        .iter()
        .any(|p| lower.starts_with(p))
        .then_some(t)
}

/// The prose ends with two or more list items (at most two lines after them) and a cue word
/// ([`OPTION_CUES`]) stands in the line above them, in the lines after them or in an item.
fn options_at_end(lines: &[String]) -> bool {
    let Some(last_item) = lines.iter().rposition(|l| item(l).is_some()) else {
        return false;
    };
    if lines.len() - 1 - last_item > 2 {
        return false;
    }
    let mut first = last_item;
    while first > 0 && item(&lines[first - 1]).is_some() {
        first -= 1;
    }
    if last_item - first < 1 {
        return false;
    }
    let near: Vec<&String> = lines[first.saturating_sub(1)..].iter().collect();
    let words = normal(
        &near
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    );
    OPTION_CUES.iter().any(|c| has_phrase(&words, c, &[]))
}

// ---- the last turn's text -----------------------------------------------------------------------

/// The text of the last assistant message in a claude transcript (JSON lines), read from at
/// most the last [`TRANSCRIPT_TAIL`] bytes; `None` when the turn has none or the file cannot be
/// read. A human prompt below every assistant text ends the search.
pub fn last_assistant_text(transcript: &Path) -> Option<String> {
    if !transcript.is_absolute() {
        return None;
    }
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(away::nofollow())
        .open(transcript)
        .ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let start = meta.len().saturating_sub(TRANSCRIPT_TAIL);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.take(TRANSCRIPT_TAIL).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // A cut first line is no entry.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    for line in lines.iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        match v["type"].as_str() {
            Some("assistant") => {
                let texts: Vec<&str> = v["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect();
                if !texts.is_empty() {
                    return Some(texts.join("\n"));
                }
            }
            Some("user") if v["message"]["content"].is_string() => return None,
            _ => {}
        }
    }
    None
}

/// The last assistant text on a claude screen at its idle input box: from the last `●` row
/// above the box down to the box's upper rule, without the bullet and the indent. `None`: no
/// input box, or the user's prompt (`> …`) is below every `●` row.
pub fn screen_turn(rows: &[&str]) -> Option<String> {
    use super::limits::{PROMPTS, is_rule, strip};
    let end = rows
        .iter()
        .rposition(|r| !r.trim().is_empty())
        .map_or(0, |i| i + 1);
    let rows = &rows[..end];
    let input = (1..rows.len()).rev().find(|&r| {
        strip(rows[r])
            .1
            .strip_prefix(PROMPTS)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            && is_rule(rows[r - 1])
    })?;
    let above = &rows[..input - 1];
    let mut start = None;
    for (i, r) in above.iter().enumerate().rev() {
        let t = r.trim_start();
        if t.starts_with('●') {
            start = Some(i);
            break;
        }
        if t.starts_with(PROMPTS) {
            return None;
        }
    }
    let start = start?;
    let mut lines: Vec<&str> = above[start..].iter().map(|r| r.trim()).collect();
    if let Some(first) = lines.first_mut() {
        *first = first.trim_start_matches('●').trim_start();
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

// ---- the cap ------------------------------------------------------------------------------------

/// What the hook does with a turn that asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Block the stop with [`NUDGE_STOP`].
    Block,
    /// [`STOP_CAP`] blocks within [`STOP_WINDOW`] already: let it stop, and count it.
    Pass,
}

/// Session → the unix seconds of its recent blocks.
pub type Stops = BTreeMap<String, Vec<u64>>;

/// The cap's decision for `session` at unix second `now`; a block is recorded in `stops`. Old
/// times (and times in the future) go first; at most [`STOPS_SESSIONS`] sessions are kept.
pub fn decide(stops: &mut Stops, session: &str, now: u64) -> Verdict {
    let window = STOP_WINDOW.as_secs();
    for times in stops.values_mut() {
        times.retain(|&t| t <= now && now - t < window);
    }
    stops.retain(|_, t| !t.is_empty());
    let times = stops.entry(session.to_string()).or_default();
    if times.len() >= STOP_CAP {
        return Verdict::Pass;
    }
    times.push(now);
    while stops.len() > STOPS_SESSIONS {
        let oldest = stops
            .iter()
            .min_by_key(|(_, t)| t.last().copied().unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => stops.remove(&k),
            None => break,
        };
    }
    Verdict::Block
}

fn read_stops(path: &Path) -> Stops {
    let read = || -> Option<Stops> {
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(away::nofollow())
            .open(path)
            .ok()?;
        if !f.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        f.take(STOPS_MAX + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > STOPS_MAX {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    };
    read().unwrap_or_default()
}

/// A session id usable as a key: claude's ids are UUIDs; anything else is one shared key.
fn session_key(v: &Value) -> String {
    v["session_id"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .unwrap_or("unknown")
        .to_string()
}

// ---- the hook -----------------------------------------------------------------------------------

/// The hook's answer to Stop input `input` with the away state file `state` at unix second
/// `now`: the block JSON, or `None` (let it stop; no output). Counts the block or the let-through
/// stop in the state file and the block in [`STOPS_FILE`] under the state lock.
pub fn stop_answer(input: &[u8], state: &Path, now: u64) -> Option<String> {
    if input.len() as u64 > STOP_INPUT_MAX {
        return None;
    }
    // A missing file is off; one that is there but cannot be read fails closed (away), as the
    // PreToolUse hook does: the cap still ends any loop.
    if matches!(away::saved_of(state), SavedRead::Missing)
        || matches!(away::saved_of(state), SavedRead::Read(s) if !s.on)
    {
        return None;
    }
    let v: Value = serde_json::from_slice(input).ok()?;
    if v["hook_event_name"].as_str().is_some_and(|e| e != "Stop") {
        return None;
    }
    let text = match v["last_assistant_message"].as_str() {
        Some(t) => t.to_string(),
        None => last_assistant_text(Path::new(v["transcript_path"].as_str()?))?,
    };
    asks_the_user(&text)?;
    let session = session_key(&v);
    let stops_path = state.with_file_name(STOPS_FILE);
    for _ in 0..LOCK_TRIES {
        let done = away::with_lock(state, || {
            let saved = away::saved_of(state);
            if let SavedRead::Read(s) = saved
                && !s.on
            {
                return None;
            }
            let mut stops = read_stops(&stops_path);
            let verdict = decide(&mut stops, &session, now);
            if verdict == Verdict::Block {
                let body = serde_json::to_vec(&stops).unwrap_or_default();
                // Without the record the cap cannot hold: no block then.
                away::write_private(&stops_path, &body).ok()?;
            }
            if let SavedRead::Read(s) = saved {
                let s = match verdict {
                    Verdict::Block => Saved {
                        stopped: s.stopped.saturating_add(1),
                        ..s
                    },
                    Verdict::Pass => Saved {
                        passed: s.passed.saturating_add(1),
                        ..s
                    },
                };
                let _ = away::write_saved(state, &s);
            }
            Some(verdict)
        });
        match done {
            Ok(Some(verdict)) => {
                return (verdict == Some(Verdict::Block))
                    .then(|| json!({"decision": "block", "reason": NUDGE_STOP}).to_string());
            }
            Ok(None) => std::thread::sleep(LOCK_PAUSE),
            // The lock file cannot be opened: no record, so no block.
            Err(_) => return None,
        }
    }
    None
}

/// `vr-ide --ai-away-stop-hook <state>` (claude's Stop hook): while away, a turn that ends by
/// asking the user gets the block JSON on stdout; anything else gets no output. Never blocks
/// past the cap, on input it cannot read, or when the lock stays busy. Always exit 0.
pub fn run_stop_hook(state: &Path) -> i32 {
    let mut input = Vec::new();
    if std::io::stdin()
        .take(STOP_INPUT_MAX + 1)
        .read_to_end(&mut input)
        .is_err()
    {
        return 0;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Some(answer) = stop_answer(&input, state, now) {
        let mut out = std::io::stdout();
        let _ = out.write_all(answer.as_bytes()).and_then(|()| out.flush());
    }
    0
}
