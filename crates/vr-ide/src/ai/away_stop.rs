//! Away mode's end-of-turn check (AW-2; USER-19, D174): while the user is away no AI session
//! may end its turn with a question to the user and wait on them. vr-ide's code decides it:
//!
//! 1. [`asks_the_user`]: a pure detector on the last assistant text of a turn. It asks when the
//!    closing sentence of the prose (code blocks, inline code, quotes and headings left out)
//!    ends with `?` or asks with an ask or wait phrase standing where it asks ([`ASK_EN`],
//!    [`ASK_VI`], [`Stand`]; not in a negation or a report of the past), or the prose ends with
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
//!    When another run holds the state lock past [`LOCK_WAIT`] the hook fails closed: it
//!    blocks with the nudge and counts nothing, unless the stop already follows a block
//!    (`stop_hook_active`), which it lets through.
//! 3. The screen fallback (in `away.rs`) types [`NUDGE_STOP`] into a session whose settings
//!    file claude did not re-read, when it is idle at its prompt under a turn [`screen_turn`]
//!    reads as asking. Remote sessions get only this.
//!
//! The cap counts per claude session id in [`STOPS_FILE`] ([`shared_decide`]), shared by the
//! hook and the screen fallback: a session that both reach (claude took the hook in after its
//! start) still gets at most [`STOP_CAP`] forced turns, and a second run of the hook for one stop
//! blocks again without counting ([`Verdict::Again`]). Every new block and nudge adds to
//! `stopped` in the away state file, under its lock.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::away::{self, Saved, SavedRead};

/// What vr-ide tells a session that ended its turn with a question while the user is away. It
/// starts like [`away::NUDGE`] (the screen fallback finds it in the input box by that start) and
/// holds no digit and no control character. It names no team file or task board: an ordinary
/// session goes on with what it was given, or ends with a report, and starts nothing new.
pub const NUDGE_STOP: &str = "The user is away (away mode). Do not ask the user and do not \
    wait for an answer. Continue the work you were already given: decide open points by the \
    recorded rules and write each decision where that work keeps its notes. If that work is \
    finished, end your turn with a short report and no question; do not start new work.";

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
/// How long the hook waits for the state lock (another hook run or window may hold it; on a
/// loaded host a holder's fsync can take seconds). Well under claude's default 60 s hook
/// timeout, so the hook answers itself: past it the turn is blocked without counting.
pub const LOCK_WAIT: Duration = Duration::from_secs(5);
/// The pause between tries of the state lock.
const LOCK_PAUSE: Duration = Duration::from_millis(10);
/// Where an ask phrase must stand in a clause of the closing sentence to ask the user.
#[derive(Debug, Clone, Copy)]
pub enum Stand {
    /// At the start of the clause, after filler words only ([`FILLERS`]): a question or a
    /// request ("Should I …", "Let me know …", "Reply with …").
    Lead,
    /// At the end of the clause ("…, your call.").
    Tail,
    /// Anywhere in the clause ("I am waiting for your …").
    Free,
    /// After a waiting word in the clause ([`WAITS`]: "I need your decision on …") or at the
    /// end of the clause ("Ready, pending your approval."); elsewhere, or after a citing word
    /// ([`CITES`]) and no waiting word in a clause before the last one, it cites a past step of
    /// the user's ("Merged after your approval this morning.", "Per your approval, I merged.").
    Wait,
    /// At the start of the clause, right after one of the first words ("để bạn quyết"), right
    /// before one of the second ("xác nhận giúp"), or in a sentence that reads as a Vietnamese
    /// question ([`PARTICLES`]).
    Ask(&'static [&'static str], &'static [&'static str]),
}

/// English phrases that ask the user or wait on them (lower case, whole words).
pub const ASK_EN: &[(&str, Stand)] = &[
    ("do you want", Stand::Lead),
    ("should i", Stand::Lead),
    ("shall i", Stand::Lead),
    ("would you like", Stand::Lead),
    ("which one", Stand::Lead),
    ("do you prefer", Stand::Lead),
    ("can you confirm", Stand::Lead),
    ("could you confirm", Stand::Lead),
    ("let me know", Stand::Lead),
    ("please confirm", Stand::Lead),
    ("please choose", Stand::Lead),
    ("reply with", Stand::Lead),
    ("tell me which", Stand::Lead),
    ("waiting for you", Stand::Free),
    ("waiting for your", Stand::Free),
    ("awaiting your", Stand::Free),
    ("want me to", Stand::Free),
    ("your call", Stand::Tail),
    // Waits on a step of the user's, wherever they stand in the closing sentence.
    ("once you confirm", Stand::Free),
    ("after you confirm", Stand::Free),
    ("when you confirm", Stand::Free),
    ("waiting on your", Stand::Free),
    ("waiting on you", Stand::Free),
    ("your decision", Stand::Wait),
    ("your approval", Stand::Wait),
    ("your go ahead", Stand::Free),
    ("please advise", Stand::Free),
    ("tell me if", Stand::Free),
    ("tell me whether", Stand::Free),
];

/// Vietnamese phrases that ask the user or wait on them (lower case, whole words, with their
/// marks).
pub const ASK_VI: &[(&str, Stand)] = &[
    ("bạn muốn", Stand::Ask(&[], &[])),
    ("có muốn", Stand::Ask(&["bạn", "anh", "chị", "em"], &[])),
    ("chờ bạn", Stand::Free),
    ("đợi bạn", Stand::Free),
    ("hỏi bạn", Stand::Free),
    ("bạn chọn", Stand::Ask(&["để", "mời", "xin", "hãy"], &[])),
    ("bạn quyết", Stand::Ask(&["để", "mời", "xin", "hãy"], &[])),
    (
        "xác nhận",
        Stand::Ask(
            &[
                "vui lòng",
                "xin",
                "hãy",
                "bạn",
                "anh",
                "chị",
                "cần",
                "mong",
                "giúp",
            ],
            &["giúp", "giùm", "nhé", "nha", "với"],
        ),
    ),
    ("bạn có đồng ý", Stand::Ask(&[], &[])),
    ("bạn thấy sao", Stand::Ask(&[], &[])),
    ("bạn thấy thế nào", Stand::Ask(&[], &[])),
    // Asks to be told back, last: a sentence that also holds one of the above is named by it.
    ("cho tôi biết", Stand::Free),
    ("cho mình biết", Stand::Free),
    ("báo lại", Stand::Free),
    ("báo mình", Stand::Free),
    ("báo tôi", Stand::Free),
];

/// Words that may open a clause before a [`Stand::Lead`] phrase.
const FILLERS: &[&str] = &[
    "so",
    "and",
    "or",
    "also",
    "then",
    "now",
    "just",
    "ok",
    "okay",
    "otherwise",
    "alternatively",
    "but",
    "well",
    "please",
    "vậy",
    "thế",
    "còn",
    "và",
    "hoặc",
    "thì",
    "giờ",
    "vui",
    "lòng",
    "xin",
    "hãy",
    // A question word may open the clause before "would you like" / "do you want".
    "what",
    "how",
    "which",
    "where",
    "when",
];

/// Words before a [`Stand::Wait`] phrase in its clause that make it wait on the user.
const WAITS: &[&str] = &[
    "need", "needs", "require", "requires", "wait", "waits", "waiting", "await", "awaiting",
    "pending", "until", "till", "before", "blocked",
];

/// Words before a [`Stand::Wait`] phrase in a clause before the last one of its sentence that make
/// it cite a past step of the user's ("Based on your decision, I kept …"), unless a [`WAITS`] word
/// stands before it too ("Given that I need your decision, I paused here.").
const CITES: &[&str] = &[
    "based",
    "per",
    "following",
    "with",
    "after",
    "as",
    "by",
    "under",
    "given",
    "according",
];

/// Words before a phrase in its clause that make it a negation or a report of the past ("no
/// need to wait for you", "I was not sure which one", "đã xác nhận", "không cần chờ bạn").
const NOT_ASKING: &[&str] = &[
    "not", "no", "never", "t", "without", "nothing", "nobody", "was", "were", "had", "did",
    "already", "không", "chẳng", "chả", "khỏi", "chưa", "đã", "vừa", "từng",
];

/// The last word of a sentence that makes it a Vietnamese question.
const PARTICLES: &[&str] = &["không", "chưa", "nào", "gì", "sao", "nhỉ", "hả", "chứ"];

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

/// Words in the line above a numbered list that make it a report of what was picked ("I picked
/// option 2:"), not options for the user.
const PICKED: &[&str] = &[
    "picked",
    "chose",
    "chosen",
    "selected",
    "went",
    "used",
    "took",
    "decided",
    "implemented",
    "applied",
    "đã chọn",
    "đã dùng",
    "đã lấy",
    "đã áp dụng",
    "đã quyết định",
];

/// Why a text asks the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The closing sentence ends with a question mark.
    Question,
    /// The closing sentence asks or waits with this phrase.
    Phrase(&'static str),
    /// It ends with numbered options to pick from.
    Options,
}

// ---- the detector (pure) ------------------------------------------------------------------------

/// Whether the last assistant text of a turn asks the user something or waits on them. Only the
/// close of the text counts: its last sentence, or numbered options it ends with. A question
/// earlier in the text that the text goes on past, a phrase in a negation or in a report of what
/// was done, and a list of what was done or picked do not ask.
pub fn asks_the_user(text: &str) -> Option<Why> {
    let lines = prose(text);
    let last = closing(&lines)?;
    let end = last.trim_end_matches(|c: char| c.is_whitespace() || "*_`~)]\"'”’".contains(c));
    if end.ends_with(['?', '？']) {
        return Some(Why::Question);
    }
    if let Some(p) = asking_phrase(&last) {
        return Some(Why::Phrase(p));
    }
    options_at_end(&lines).then_some(Why::Options)
}

/// The last sentence of the prose lines. A line break ends a sentence after a line that ends
/// with a sentence mark or `:`, or before a list item; any other break is a wrapped line.
fn closing(lines: &[String]) -> Option<String> {
    let mut text = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            let prev = lines[i - 1].trim_end();
            let hard = prev.ends_with(['.', '!', '?', ':', ';', '。', '？', '！', '…'])
                || item(l).is_some();
            text.push(if hard { '\n' } else { ' ' });
        }
        text.push_str(l);
    }
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|&(_, n)| n);
        let ends = c == '\n' || (".!?。？！…".contains(c) && next.is_none_or(char::is_whitespace));
        if ends {
            let at = if c == '\n' { i } else { i + c.len_utf8() };
            sentences.push(&text[start..at]);
            start = at;
        }
    }
    sentences.push(&text[start..]);
    sentences
        .into_iter()
        .map(str::trim)
        .rfind(|s| s.chars().any(char::is_alphanumeric))
        .map(str::to_string)
}

/// The ask phrase a closing sentence asks the user with, standing where it must ([`Stand`]),
/// not after a negation or a past-tense word in its clause ([`NOT_ASKING`]).
fn asking_phrase(sentence: &str) -> Option<&'static str> {
    let all = normal(sentence);
    let all: Vec<&str> = all.split_whitespace().filter(|w| *w != "?").collect();
    let question = all.last().is_some_and(|w| PARTICLES.contains(w));
    let clauses: Vec<String> = sentence
        .split([',', ';', ':', '—', '–', '(', ')'])
        .map(normal)
        .filter(|c| c.split_whitespace().any(|w| w != "?"))
        .collect();
    for (n, clause) in clauses.iter().enumerate() {
        let words: Vec<&str> = clause.split_whitespace().filter(|w| *w != "?").collect();
        let last = n + 1 == clauses.len();
        for &(phrase, stand) in ASK_EN.iter().chain(ASK_VI) {
            if stands(&words, phrase, stand, question, last) {
                return Some(phrase);
            }
        }
    }
    None
}

/// `phrase` stands in `words` (one clause) as `stand` asks; `question`: the sentence ends with a
/// Vietnamese question particle; `last`: the clause is the last one of the sentence.
fn stands(words: &[&str], phrase: &str, stand: Stand, question: bool, last: bool) -> bool {
    let p = normal(phrase);
    let p: Vec<&str> = p.split_whitespace().collect();
    if p.is_empty() || words.len() < p.len() {
        return false;
    }
    (0..=words.len() - p.len()).any(|i| {
        if words[i..i + p.len()] != p[..] {
            return false;
        }
        let (before, after) = (&words[..i], &words[i + p.len()..]);
        if before.iter().any(|w| NOT_ASKING.contains(w)) {
            return false;
        }
        let lead = before.iter().all(|w| FILLERS.contains(w));
        match stand {
            Stand::Lead => lead,
            Stand::Tail => after.is_empty(),
            Stand::Free => true,
            Stand::Wait
                if !last
                    && before.iter().any(|w| CITES.contains(w))
                    && !before.iter().any(|w| WAITS.contains(w)) =>
            {
                false
            }
            Stand::Wait => after.is_empty() || before.iter().any(|w| WAITS.contains(w)),
            Stand::Ask(prev, next) => {
                lead || question
                    || prev.iter().any(|w| ends_with_words(before, w))
                    || after.first().is_some_and(|w| next.contains(w))
                    || after.iter().any(|w| matches!(*w, "nào" | "gì"))
            }
        }
    })
}

/// `words` ends with the words of `tail`.
fn ends_with_words(words: &[&str], tail: &str) -> bool {
    let t: Vec<&str> = tail.split_whitespace().collect();
    words.len() >= t.len() && words[words.len() - t.len()..] == t[..]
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

/// `phrase` as whole words in `words` ([`normal`] text).
fn has_phrase(words: &str, phrase: &str) -> bool {
    words.contains(&normal(phrase))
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
/// ([`OPTION_CUES`]) stands in the line above them, in the lines after them or in an item. A
/// line above that reports what was picked ([`PICKED`]) gives no cue.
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
    let intro = first
        .checked_sub(1)
        .map(|i| lines[i].as_str())
        .filter(|l| !PICKED.iter().any(|p| has_phrase(&normal(l), p)));
    let near: Vec<&str> = intro
        .into_iter()
        .chain(lines[first..].iter().map(String::as_str))
        .collect();
    let words = normal(&near.join(" "));
    OPTION_CUES.iter().any(|c| has_phrase(&words, c))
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

/// What the cap does with a turn that asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Block the stop (or type the nudge) with [`NUDGE_STOP`]; a new block, counted.
    Block,
    /// Block it again without counting: the same turn of the session was blocked within
    /// [`SAME_TURN`] (the hook ran twice for one stop).
    Again,
    /// [`STOP_CAP`] blocks within [`STOP_WINDOW`] already: let it stop, and count it.
    Pass,
    /// Let it stop without counting: the session was let stop within [`PASS_SEEN`] already
    /// (the hook let it through, and now the screen fallback sees the same idle turn).
    Passed,
}

/// A second run of the hook for one stop comes within this time of the first.
pub const SAME_TURN: Duration = Duration::from_secs(5);
/// A stop let through is seen by the other path (hook or screen) within this time.
pub const PASS_SEEN: Duration = Duration::from_secs(120);

/// One session's recent blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The unix seconds of its blocks and screen nudges within [`STOP_WINDOW`].
    pub times: Vec<u64>,
    /// The turn the last block was for ([`turn_key`] of its text).
    #[serde(default)]
    pub turn: u64,
    /// The unix second it was last let stop past the cap; 0: never.
    #[serde(default)]
    pub passed: u64,
}

/// Claude session id → its record. One count per session, whoever acts on it: the Stop hook
/// (however many times claude runs it) and the screen fallback of every window share it.
pub type Stops = BTreeMap<String, Record>;

/// A stable key of a turn's text (FNV-1a): the same in every process of every build.
pub fn turn_key(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The cap's decision for `session`'s turn `turn` at unix second `now`; a new block or pass is
/// recorded in `stops`. Old times (and times in the future) go first; at most
/// [`STOPS_SESSIONS`] sessions are kept.
pub fn decide(stops: &mut Stops, session: &str, turn: u64, now: u64) -> Verdict {
    let window = STOP_WINDOW.as_secs();
    for r in stops.values_mut() {
        r.times.retain(|&t| t <= now && now - t < window);
        if r.passed > now || now - r.passed >= window {
            r.passed = 0;
        }
    }
    stops.retain(|_, r| !r.times.is_empty() || r.passed != 0);
    let r = stops.entry(session.to_string()).or_default();
    let last = r.times.last().copied();
    if r.turn == turn && last.is_some_and(|t| now - t < SAME_TURN.as_secs()) {
        return Verdict::Again;
    }
    if r.times.len() >= STOP_CAP {
        if r.passed != 0 && now - r.passed < PASS_SEEN.as_secs() {
            return Verdict::Passed;
        }
        r.passed = now;
        return Verdict::Pass;
    }
    r.times.push(now);
    r.turn = turn;
    while stops.len() > STOPS_SESSIONS {
        let oldest = stops
            .iter()
            .min_by_key(|(_, r)| r.times.last().copied().unwrap_or(r.passed))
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

/// Whether `id` is usable as a key: claude's ids are UUIDs.
pub fn valid_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A session id usable as a key; anything else is one shared key.
fn session_key(v: &Value) -> String {
    v["session_id"]
        .as_str()
        .filter(|s| valid_key(s))
        .unwrap_or("unknown")
        .to_string()
}

/// The cap's decision for claude session `session`'s turn `turn` at unix second `now`, read and
/// recorded in [`STOPS_FILE`] next to the away state file `state` under the state lock.
/// `hook`: the Stop hook, which also lets the stop through once away is off and counts the
/// decision in the state file (a window's screen fallback counts its own). The hook process
/// waits up to [`LOCK_WAIT`] for a busy lock; the screen fallback runs on the UI thread and
/// tries once. `Ok(None)`: let it stop (away is off) or no record could be kept, so no block;
/// `Err(Busy)`: the lock stayed busy, nothing was decided or recorded.
pub fn shared_decide(
    state: &Path,
    session: &str,
    turn: u64,
    now: u64,
    hook: bool,
) -> Result<Option<Verdict>, Busy> {
    if !valid_key(session) {
        return Ok(None);
    }
    let stops_path = state.with_file_name(STOPS_FILE);
    let deadline = std::time::Instant::now() + if hook { LOCK_WAIT } else { Duration::ZERO };
    loop {
        let done = away::with_lock(state, || {
            let saved = away::saved_of(state);
            if hook
                && let SavedRead::Read(s) = saved
                && !s.on
            {
                return None;
            }
            let mut stops = read_stops(&stops_path);
            let verdict = decide(&mut stops, session, turn, now);
            if matches!(verdict, Verdict::Block | Verdict::Pass) {
                let body = serde_json::to_vec(&stops).unwrap_or_default();
                // Without the record the cap cannot hold: no block then.
                away::write_private(&stops_path, &body).ok()?;
            }
            if hook && let SavedRead::Read(s) = saved {
                let s = match verdict {
                    Verdict::Block => Some(Saved {
                        stopped: s.stopped.saturating_add(1),
                        ..s
                    }),
                    Verdict::Pass => Some(Saved {
                        passed: s.passed.saturating_add(1),
                        ..s
                    }),
                    Verdict::Again | Verdict::Passed => None,
                };
                if let Some(s) = s {
                    let _ = away::write_saved(state, &s);
                }
            }
            Some(verdict)
        });
        match done {
            Ok(Some(verdict)) => return Ok(verdict),
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(LOCK_PAUSE),
            Ok(None) => return Err(Busy),
            // The lock file cannot be opened: no record, so no block.
            Err(_) => return Ok(None),
        }
    }
}

/// The state lock stayed busy for every try of [`shared_decide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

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
    let block = match shared_decide(state, &session_key(&v), turn_key(&text), now, true) {
        Ok(Some(verdict)) => matches!(verdict, Verdict::Block | Verdict::Again),
        Ok(None) => false,
        // Another run holds the lock past [`LOCK_WAIT`]: fail closed, uncounted, so the cap is
        // decided on the next stop. A stop that already follows a block goes through, so a lock
        // held for good costs at most one block per stop.
        Err(Busy) => v["stop_hook_active"].as_bool() != Some(true),
    };
    block.then(|| json!({"decision": "block", "reason": NUDGE_STOP}).to_string())
}

/// `vr-ide --ai-away-stop-hook <state>` (claude's Stop hook): while away, a turn that ends by
/// asking the user gets the block JSON on stdout; anything else gets no output. Never blocks
/// past the cap or on input it cannot read; a lock that stays busy past [`LOCK_WAIT`] blocks
/// without counting, once per stop (`stop_hook_active` lets it through). Always exit 0.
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
