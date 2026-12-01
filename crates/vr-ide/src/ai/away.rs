//! Away mode (AW-1; USER-9, USER-11, USER-12, USER-13): while the user is away no AI session
//! vr-ide hosts may stop and wait on them. vr-ide enforces it itself, it never asks the model
//! to comply:
//!
//! 1. Settings: every claude session vr-ide starts while away gets, in vr-ide's own
//!    `--settings` file (never the user's files, USER-4), `permissions.defaultMode = "dontAsk"`
//!    (claude 2.1.332: "Don't prompt for permissions, deny if not pre-approved") and a
//!    PreToolUse hook, `vr-ide --ai-away-hook <state>/ai-away`, that denies `AskUserQuestion`
//!    and `ExitPlanMode` with [`REASON`]. The hook reads the away state on every call, so a
//!    session started while away asks again once the user is back. Running sessions get their
//!    settings file rewritten in place on every toggle; claude 2.1.332 does not watch its
//!    `--settings` file (its change detector skips `flagSettings`), so for them the next two
//!    parts carry the rule.
//! 2. PTY fallback: the screen of every running claude session is read; a permission dialog
//!    ("Do you want to …?" / "Would you like to proceed?" with numbered Yes / No choices) or
//!    the AskUserQuestion widget ("Type something." among numbered choices) is answered with
//!    Esc (claude's "No, and tell Claude what to do differently (esc)" / cancel), never with a
//!    choice key or Enter; once it is gone vr-ide types [`NUDGE`] and Enter. Rate-limited per
//!    session ([`ANSWER_GAP`]), one notice per away period.
//! 3. The toggle: "AI: Away Mode" (`ai.away`), the user's own words typed into an AI tab
//!    ([`phrase`]), kept in `<state>/ai-away` (all windows follow it), shown in the status bar.
//!    Turning it off restores the settings of every session and says how many prompts were
//!    refused; a run that started with the away settings keeps `dontAsk` (claude reads them
//!    once), so vr-ide restarts it on its conversation by id at its next idle point.
//!    The state file is written under a lock from its own current values: a refusal only adds
//!    to the count, only a toggle writes `on`.
//!
//! A remote window's sessions run on the server: no settings file of theirs is reachable, so
//! they get the PTY fallback only and one place notice says so.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::App;
use crate::cli::AI_AWAY_HOOK_FLAG;
use crate::commands::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::places::{PlaceId, SshWorkspace};

pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    name: "ai.away",
    title: "AI: Away Mode",
    run: toggle_cmd,
}];

/// The away state in the state folder: `{"on":bool,"denied":n}`.
pub const STATE_FILE: &str = "ai-away";
/// Bytes of the state file read at most.
const STATE_MAX: u64 = 4096;
/// Bytes of the hook's input read at most.
const HOOK_INPUT_MAX: u64 = 1024 * 1024;
/// The tools the hook denies while away.
pub const DENIED_TOOLS: &[&str] = &["AskUserQuestion", "ExitPlanMode"];
/// The PreToolUse matcher naming them.
pub const HOOK_MATCHER: &str = "AskUserQuestion|ExitPlanMode";
/// The mode claude gets while away.
pub const AWAY_MODE: &str = "dontAsk";
/// What the hook tells the model.
pub const REASON: &str = "The user is away (away mode). Do not ask; decide yourself, record the \
    choice, and list anything only the user can do in the return report.";
/// The line vr-ide types after it refused a dialog on screen. No digit and no `y`-only word:
/// nothing in it can pick a choice of a dialog that might show meanwhile.
pub const NUDGE: &str = "The user is away (away mode). The last step needed the user's \
    permission and vr-ide refused it. Do not wait for the user: go on without that step, decide \
    yourself, and list the step that needs permission in the return report.";
/// Between two refusals of one session.
pub const ANSWER_GAP: Duration = Duration::from_secs(2);
/// After Esc (the dialog closing) and after typing the line, before the next key.
pub const SETTLE: Duration = Duration::from_millis(300);
/// A session's screen is read at most this often.
pub const READ_GAP: Duration = Duration::from_millis(250);
/// The state file is looked at for other windows' changes at most this often.
pub const SYNC_GAP: Duration = Duration::from_secs(1);
/// Esc presses on one dialog that stays before vr-ide gives up on it (it says so once).
const MAX_TRIES: u8 = 3;
/// Characters of a typed line kept for the phrase check.
const LINE_MAX: usize = 512;
/// Rows from the bottom of the screen a dialog is looked for in.
const DIALOG_ROWS: usize = 40;

/// The away state and what enforces it.
#[derive(Debug, Default)]
pub struct Away {
    pub on: bool,
    /// Prompts refused since away mode was turned on (kept in the state file).
    pub denied: u32,
    loaded: bool,
    /// (mtime s, mtime ns, size, inode) of the state file when last read or written.
    seen: Option<(i64, i64, u64, u64)>,
    synced_at: Option<Instant>,
    /// Settings file → the away state written into it.
    applied: BTreeMap<PathBuf, bool>,
    /// The line being typed into an AI tab.
    line: String,
    /// Per session serial: the fallback's state.
    watches: BTreeMap<u64, Watch>,
    /// The refusal notice of this away period was shown.
    noticed: bool,
    /// The remote-session notice of this away period was shown.
    remote_noticed: bool,
    /// Serials of the sessions already listed as waiting for their SSH workspace to reconnect
    /// (plan ssh-ws m5); a session leaves the set once its place is live again, so a later drop
    /// is said again.
    waiting: BTreeSet<u64>,
    /// Settings files whose tool started with away's keys in them: claude keeps `dontAsk` for
    /// the whole run, so those runs are restarted once away mode is off.
    started_away: BTreeSet<PathBuf>,
    /// Per session serial: a restart without the away settings under way.
    pub(crate) restarts: BTreeMap<u64, Restart>,
    /// This window's toggle, not yet in the state file (its lock was busy).
    owed_toggle: Option<bool>,
    /// Prompts this window refused that are not yet in the state file's count.
    owed_denied: u32,
    /// When a failed state write was last said ([`WARN_GAP`]).
    warned_at: Option<Instant>,
}

/// A failed state write is said at most this often (it is retried every tick).
pub const WARN_GAP: Duration = Duration::from_secs(600);
/// A session still not restarted this long after away mode went off gets one notice asking the
/// user to restart it.
pub const RESTART_NOTICE: Duration = Duration::from_secs(600);

/// A session restarted without the away settings (away turned off): at its next idle point it
/// is hung up, then started again on its conversation by id.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Restart {
    /// When the run was hung up, and when it was killed after [`END_WAIT`].
    ending: Option<(Instant, Option<Instant>)>,
    read_at: Option<Instant>,
    /// When away mode went off for it.
    planned: Option<Instant>,
    /// The "restart it yourself" notice was shown ([`RESTART_NOTICE`]).
    noticed: bool,
    /// Planned because a workspace root it was started with is gone (P4-6): kept when away
    /// mode goes on again.
    pub(crate) roots: bool,
}

/// What one session's fallback did last.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Watch {
    pub step: Step,
    /// When the step began.
    pub at: Option<Instant>,
    pub tries: u8,
    read_at: Option<Instant>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing under way.
    #[default]
    Idle,
    /// Esc was sent; waiting for the dialog to close.
    Refused,
    /// The line was typed; Enter follows once nothing shows a dialog.
    Typed,
    /// The dialog stayed after [`MAX_TRIES`] Esc presses: left alone until it goes.
    Stuck,
}

/// What the fallback sends to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Send {
    Esc,
    Nudge,
    Enter,
}

impl Send {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Send::Esc => b"\x1b",
            Send::Nudge => NUDGE.as_bytes(),
            Send::Enter => b"\r",
        }
    }
}

/// A dialog that waits on the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    /// "Do you want to …?" / "Would you like to proceed?" with numbered Yes / No choices.
    Permission,
    /// The AskUserQuestion widget.
    Question,
}

// ---- the decision (pure) ----------------------------------------------------------------------

/// The fallback's next step for a session whose screen shows `dialog` (or not) at `now`. While a
/// dialog shows the answer is Esc or nothing: never a choice key, the line or Enter.
pub fn next(w: &mut Watch, dialog: bool, now: Instant) -> Option<Send> {
    let elapsed = w.at.map(|t| now.saturating_duration_since(t));
    let waited = |gap: Duration| elapsed.is_none_or(|d| d >= gap);
    match w.step {
        Step::Idle if dialog && waited(ANSWER_GAP) => {
            *w = Watch {
                step: Step::Refused,
                at: Some(now),
                tries: 1,
                ..*w
            };
            Some(Send::Esc)
        }
        Step::Idle => None,
        Step::Refused if dialog => {
            if !waited(ANSWER_GAP) {
                None
            } else if w.tries >= MAX_TRIES {
                w.step = Step::Stuck;
                None
            } else {
                w.tries += 1;
                w.at = Some(now);
                Some(Send::Esc)
            }
        }
        Step::Refused if waited(SETTLE) => {
            w.step = Step::Typed;
            w.at = Some(now);
            Some(Send::Nudge)
        }
        Step::Refused => None,
        // A dialog came back over the typed line: Esc it first (the line waits in the input).
        Step::Typed if dialog => {
            w.step = Step::Idle;
            w.at = None;
            None
        }
        Step::Typed if waited(SETTLE) => {
            w.step = Step::Idle;
            w.at = Some(now);
            Some(Send::Enter)
        }
        Step::Typed => None,
        Step::Stuck if !dialog => {
            w.step = Step::Idle;
            w.at = Some(now);
            None
        }
        Step::Stuck => None,
    }
}

/// The row without box borders and padding.
fn clean(row: &str) -> &str {
    row.trim_matches(|c: char| {
        c.is_whitespace() || ('\u{2500}'..='\u{257f}').contains(&c) || c == '|'
    })
}

/// A numbered choice row (`❯ 1. Yes`, `  3. No, and tell Claude …`): whether claude's select
/// cursor `❯` marks it, and its text.
fn choice(row: &str) -> Option<(bool, &str)> {
    let t = clean(row);
    let marked = t.starts_with('❯');
    let t = t.strip_prefix(['❯', '>', '›']).map_or(t, str::trim_start);
    let (n, rest) = t.split_once(". ")?;
    (!n.is_empty() && n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| (marked, rest.trim()))
}

/// claude's idle input box or its footer: a prompt row that is not a numbered choice
/// (`❯ `, `> text`), or `? for shortcuts`.
fn input_row(row: &str) -> bool {
    let t = clean(row);
    t.contains("? for shortcuts") || (t.starts_with(['❯', '>', '›']) && choice(row).is_none())
}

/// The dialog among the last rows of a claude screen, if one waits on the user: its choices
/// include one under claude's select cursor `❯`, and it is the bottom block (no input box or
/// input footer below its first choice; claude replaces the input box with the dialog). Wording
/// checked against claude 2.1.332: the permission prompt's choices `Yes` / `Yes, …` / `No, and
/// tell Claude what to do differently (esc)`, the plan prompt's `Would you like to proceed?`,
/// and the AskUserQuestion widget's `Type something.` / `Chat about this` rows. A reply that
/// lists numbered choices is never one: it has no cursor and the input box stands under it.
pub fn dialog(rows: &[&str]) -> Option<Dialog> {
    let rows = drawn(rows);
    let last = &rows[rows.len().saturating_sub(DIALOG_ROWS)..];
    // The choice under claude's cursor, the lowest one: the dialog's choice block holds it.
    let m = last
        .iter()
        .rposition(|r| choice(r).is_some_and(|(marked, _)| marked))?;
    // Two choice rows are one block when at most CHOICE_GAP rows lie between them and each is
    // part of a choice (a description, a rule between choices): not blank, not a question,
    // not an input row. A reply's own numbered list, a diff's "1. item" rows or an echoed
    // prompt above the dialog are other blocks.
    let joined = |a: usize, b: usize| {
        b - a <= CHOICE_GAP + 1
            && last[a + 1..b]
                .iter()
                .all(|r| !blank(r) && !question_part(clean(r)) && !input_row(r))
    };
    let choice_rows: Vec<usize> = (0..last.len())
        .filter(|&r| choice(last[r]).is_some())
        .collect();
    let at = choice_rows.iter().position(|&r| r == m)?;
    let mut lo = at;
    while lo > 0 && joined(choice_rows[lo - 1], choice_rows[lo]) {
        lo -= 1;
    }
    let mut hi = at;
    while hi + 1 < choice_rows.len() && joined(choice_rows[hi], choice_rows[hi + 1]) {
        hi += 1;
    }
    let first = choice_rows[lo];
    // The bottom block: claude replaces its input box with the dialog.
    if last[first..].iter().any(|r| input_row(r)) {
        return None;
    }
    let choices: Vec<&str> = choice_rows[lo..=hi]
        .iter()
        .filter_map(|&r| choice(last[r]).map(|(_, t)| t))
        .collect();
    let has = |p: &str| choices.iter().any(|c| c.starts_with(p));
    if has("Type something")
        && (has("Chat about this") || last[first..].iter().any(|r| r.contains("Esc to cancel")))
    {
        return Some(Dialog::Question);
    }
    (asks_above(&last[..first]) && has("Yes") && has("No")).then_some(Dialog::Permission)
}

/// Rows a question may be wrapped over at a narrow width (a long file path).
const QUESTION_ROWS: usize = 4;

/// The permission question ends right above the choice block (at most two blank rows
/// between); wrapped over up to [`QUESTION_ROWS`] rows, its rows are joined first.
fn asks_above(above: &[&str]) -> bool {
    let mut end = above.len();
    for _ in 0..2 {
        if end > 0 && blank(above[end - 1]) {
            end -= 1;
        }
    }
    (1..=QUESTION_ROWS.min(end)).any(|k| {
        let part = &above[end - k..end];
        !part.iter().any(|r| blank(r) || rule(r))
            && question(&part.iter().map(|r| clean(r)).collect::<Vec<_>>().join(" "))
    })
}

/// Rows of other text allowed between two choices of one block.
const CHOICE_GAP: usize = 3;

/// A permission or plan question row.
fn question(t: &str) -> bool {
    question_start(t) && t.contains('?')
}

fn question_start(t: &str) -> bool {
    t.starts_with("Do you want to") || t.starts_with("Would you like to proceed")
}

/// A row that is (part of) a question, wrapped or not: never inside a choice block.
fn question_part(t: &str) -> bool {
    question_start(t) || t.ends_with('?')
}

/// A rule drawn across (`──────`), as between the question widget's choices.
fn rule(row: &str) -> bool {
    let t = row.trim();
    !t.is_empty() && t.chars().all(|c| ('\u{2500}'..='\u{257f}').contains(&c))
}

/// Nothing in the row but spaces and box sides.
fn blank(row: &str) -> bool {
    clean(row).is_empty() && !rule(row)
}

/// The rows down to the last one with something drawn (claude draws from the top: the blank rows
/// under its output are no part of it).
fn drawn<'a, 'b>(rows: &'b [&'a str]) -> &'b [&'a str] {
    let end = rows
        .iter()
        .rposition(|r| !r.trim().is_empty())
        .map_or(0, |i| i + 1);
    &rows[..end]
}

/// The text in claude's input box (the prompt row right under a rule, a rule within four rows
/// below it), if the box is on screen.
pub fn input_text<'a>(rows: &[&'a str]) -> Option<&'a str> {
    let rows = drawn(rows);
    let first = rows.len().saturating_sub(super::limits::WINDOW);
    (first.max(1)..rows.len()).rev().find_map(|r| {
        let rest = super::limits::strip(rows[r])
            .1
            .strip_prefix(super::limits::PROMPTS)?;
        let boxed = super::limits::is_rule(rows[r - 1])
            && rows[r + 1..]
                .iter()
                .take(4)
                .any(|row| super::limits::is_rule(row));
        (boxed && (rest.is_empty() || rest.starts_with(' '))).then(|| rest.trim())
    })
}

/// The start of [`NUDGE`] as it shows in the input box (one row at any usable width).
const NUDGE_MARK: &str = "The user is away (away mode).";

/// The away line is typed into the input box already (sent earlier, not submitted).
fn nudge_in_input(rows: &[&str]) -> bool {
    input_text(rows).is_some_and(|t| t.starts_with(NUDGE_MARK))
}

/// Lower case without Vietnamese marks (`đ` is `d`), words split on anything else.
pub fn fold(text: &str) -> String {
    const GROUPS: &[(&str, char)] = &[
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ìíỉĩị", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("đ", 'd'),
    ];
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        // A mark typed as its own (combining) character.
        if ('\u{300}'..='\u{36f}').contains(&c) {
            continue;
        }
        let c = GROUPS
            .iter()
            .find(|(set, _)| set.contains(c))
            .map_or(c, |&(_, base)| base);
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

/// What a line the user typed says about away mode: `Some(false)` for "ngưng treo máy",
/// "tôi quay lại", "tôi ở máy"; `Some(true)` for "treo máy". The phrase must be the whole line
/// (trimmed; case, marks and punctuation do not matter), never part of a longer one.
pub fn phrase(line: &str) -> Option<bool> {
    match fold(line).as_str() {
        "ngung treo may" | "toi quay lai" | "toi o may" => Some(false),
        "treo may" => Some(true),
        _ => None,
    }
}

/// `settings` with away mode's keys when `hook` names the hook command, without them when
/// `None`; other keys (statusLine, an allow list) stay. `None` back: nothing changes.
pub fn edit_settings(settings: &Value, hook: Option<&str>) -> Option<Value> {
    let mut v = settings.clone();
    let obj = v.as_object_mut()?;
    // Ours: a PreToolUse entry whose command runs the away hook.
    let ours = |e: &Value| {
        e["hooks"].as_array().is_some_and(|hs| {
            hs.iter().any(|h| {
                h["command"]
                    .as_str()
                    .is_some_and(|c| c.contains(AI_AWAY_HOOK_FLAG))
            })
        })
    };
    let perms = obj.entry("permissions").or_insert_with(|| json!({}));
    let hooks_entry;
    if let Some(cmd) = hook {
        perms
            .as_object_mut()?
            .insert("defaultMode".into(), json!(AWAY_MODE));
        hooks_entry = Some(json!({
            "matcher": HOOK_MATCHER,
            "hooks": [{ "type": "command", "command": cmd }],
        }));
    } else {
        let p = perms.as_object_mut()?;
        if p.get("defaultMode").and_then(Value::as_str) == Some(AWAY_MODE) {
            p.remove("defaultMode");
        }
        hooks_entry = None;
    }
    if obj
        .get("permissions")
        .and_then(Value::as_object)
        .is_some_and(|p| p.is_empty())
    {
        obj.remove("permissions");
    }
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    let h = hooks.as_object_mut()?;
    let pre = h.entry("PreToolUse").or_insert_with(|| json!([]));
    let list = pre.as_array_mut()?;
    list.retain(|e| !ours(e));
    list.extend(hooks_entry);
    if list.is_empty() {
        h.remove("PreToolUse");
    }
    if obj
        .get("hooks")
        .and_then(Value::as_object)
        .is_some_and(|h| h.is_empty())
    {
        obj.remove("hooks");
    }
    (v != *settings).then_some(v)
}

/// The hook's answer to PreToolUse input `input`: the deny JSON for a denied tool, else `None`
/// (no opinion; claude goes on as it would).
pub fn hook_answer(input: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(input).ok()?;
    let tool = v["tool_name"].as_str()?;
    DENIED_TOOLS.contains(&tool).then(|| {
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": REASON,
            }
        })
        .to_string()
    })
}

// ---- the state file -----------------------------------------------------------------------------

/// The state file under the local state folder (the window is LOCAL's; away mode is the
/// window's, never an SSH place's). `None` while the window holds an SSH place and no LOCAL
/// session (D160, SEC-R19): away mode then lives in its memory only, and a toggle made then is
/// written once a LOCAL session is there ([`flush`]).
fn state_path(app: &App) -> Option<PathBuf> {
    if !super::uses_local_state(app) {
        return None;
    }
    app.ai.state_dir.as_ref().map(|d| d.join(STATE_FILE))
}

fn stamp(m: &std::fs::Metadata) -> (i64, i64, u64, u64) {
    (m.mtime(), m.mtime_nsec(), m.size(), m.ino())
}

/// What the state file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateRead {
    /// No file: away mode was never turned on here (off).
    Missing,
    /// (on, denied).
    Read(bool, u32),
    /// There but not a readable state: a link, not a regular file, over [`STATE_MAX`], bad
    /// JSON. The hook treats it as away (it fails closed); a window keeps what it had.
    Unreadable,
}

/// Reads the state file without following a link.
pub fn state_of(path: &Path) -> StateRead {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return StateRead::Missing,
        Err(_) => return StateRead::Unreadable,
        Ok(m) if !m.file_type().is_file() => return StateRead::Unreadable,
        Ok(_) => {}
    }
    let parsed = (|| {
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(nofollow())
            .open(path)
            .ok()?;
        if !f.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        f.take(STATE_MAX + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > STATE_MAX {
            return None;
        }
        let v: Value = serde_json::from_slice(&bytes).ok()?;
        let on = v["on"].as_bool()?;
        let denied = v["denied"]
            .as_u64()
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX));
        Some((on, denied))
    })();
    match parsed {
        Some((on, denied)) => StateRead::Read(on, denied),
        // Gone between the two looks: off, as a missing file.
        None if std::fs::symlink_metadata(path).is_err() => StateRead::Missing,
        None => StateRead::Unreadable,
    }
}

/// The state file's (on, denied); `None`: missing or unreadable.
pub fn read_state(path: &Path) -> Option<(bool, u32)> {
    match state_of(path) {
        StateRead::Read(on, denied) => Some((on, denied)),
        _ => None,
    }
}

/// What a state write did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrote {
    /// The file now holds (on, denied).
    Done(bool, u32),
    /// Not written now: another window holds the lock, or the change does not apply to what
    /// the file holds (a count added to an unreadable file). Tried again on the next tick.
    Later,
}

/// Runs `f` on what the state file holds under `<state>/ai-away.lock` and writes what it
/// returns. The lock is tried once, without waiting (the UI thread never blocks on another
/// window): a busy lock, or `f` returning `None`, writes nothing ([`Wrote::Later`]).
fn update_state(
    path: &Path,
    f: impl FnOnce(StateRead) -> Option<(bool, u32)>,
) -> io::Result<Wrote> {
    let lock_path = path.with_file_name(format!("{STATE_FILE}.lock"));
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(nofollow())
        .open(&lock_path)?;
    if rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err() {
        return Ok(Wrote::Later);
    }
    let Some((on, denied)) = f(state_of(path)) else {
        return Ok(Wrote::Later);
    };
    write_state(path, on, denied)?;
    Ok(Wrote::Done(on, denied))
    // The lock goes with `lock`.
}

fn nofollow() -> i32 {
    rustix::fs::OFlags::NOFOLLOW.bits() as i32
}

/// Writes the state through a private temp file and a rename (a link there is replaced).
pub fn write_state(path: &Path, on: bool, denied: u32) -> io::Result<()> {
    let tmp = path.with_file_name(format!("{STATE_FILE}.tmp{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(nofollow())
        .open(&tmp)?;
    let body = json!({ "on": on, "denied": denied }).to_string();
    let res = f
        .write_all(body.as_bytes())
        .and_then(|()| f.sync_all())
        .and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Reads the state file once (and again when another window changed it).
fn load(app: &mut App) -> bool {
    let Some(path) = state_path(app) else {
        app.away.loaded = true;
        return false;
    };
    // This window's own toggle is not written yet: it wins over what the file says until it is.
    if app.away.owed_toggle.is_some() {
        app.away.loaded = true;
        return false;
    }
    let stamp_now = std::fs::symlink_metadata(&path).ok().map(|m| stamp(&m));
    if app.away.loaded && stamp_now == app.away.seen {
        return false;
    }
    app.away.loaded = true;
    app.away.seen = stamp_now;
    let (on, denied) = match state_of(&path) {
        StateRead::Read(on, denied) => (on, denied),
        StateRead::Missing => (false, 0),
        // Not this window's to guess: it keeps what it had.
        StateRead::Unreadable => return false,
    };
    let changed = on != app.away.on;
    app.away.on = on;
    // What this window refused and could not write yet still counts.
    let denied = denied.saturating_add(app.away.owed_denied);
    app.away.denied = denied;
    if changed {
        app.away.watches.clear();
        app.away.noticed = false;
        app.away.remote_noticed = false;
        app.away.waiting.clear();
        if on {
            app.away.restarts.retain(|_, r| r.roots);
        } else {
            // Another window turned it off: this window's runs started away restart too.
            let restarting = plan_restarts(app);
            if restarting > 0 {
                app.info(app.tf(
                    "away.off_restart",
                    &[("n", &denied), ("sessions", &restarting)],
                ));
            }
        }
    }
    changed
}

/// Writes the state file through [`update_state`]. `Some((on, denied))`: written (other windows'
/// counts included); `None`: not now (a busy lock, a count for an unreadable file) or never (a
/// remote window, no state folder, a failed write: one notice). The caller keeps what is owed.
fn save(app: &mut App, f: impl FnOnce(StateRead) -> Option<(bool, u32)>) -> Option<(bool, u32)> {
    let path = state_path(app)?;
    match update_state(&path, f) {
        Ok(Wrote::Done(on, denied)) => {
            // The file says what this window does not know yet (another window toggled): the
            // next sync reads it instead of taking it as this window's own write.
            app.away.seen = if on == app.away.on {
                std::fs::symlink_metadata(&path).ok().map(|m| stamp(&m))
            } else {
                None
            };
            Some((on, denied))
        }
        Ok(Wrote::Later) => None,
        Err(e) => {
            // Retried every tick: said at most once per WARN_GAP.
            let now = Instant::now();
            if app
                .away
                .warned_at
                .is_none_or(|t| now.saturating_duration_since(t) >= WARN_GAP)
            {
                app.away.warned_at = Some(now);
                app.warn(app.tf("away.not_saved", &[("error", &e)]));
            }
            None
        }
    }
}

/// `n` more prompts refused by this window: owed to the file's count and added there under the
/// lock, now or on a later tick. `on` is never written on this path: the file's own value is
/// kept, and an unreadable file is left alone (the count waits) — a window that missed
/// another's toggle cannot undo it.
pub(crate) fn add_denied(app: &mut App, n: u32) {
    app.away.denied = app.away.denied.saturating_add(n);
    app.away.owed_denied = app.away.owed_denied.saturating_add(n);
    flush(app);
}

/// Writes what this window owes the state file: its toggle first, then its refusals. Each
/// write tries the lock once; what could not be written waits for the next tick.
fn flush(app: &mut App) {
    if app.ai.state_dir.is_none() {
        app.away.owed_toggle = None;
        app.away.owed_denied = 0;
        return;
    }
    // An SSH-only window (D160) keeps what it owes: the user's toggle waits in memory and the
    // first pass with a LOCAL session writes it before the file is read (USER-13).
    if state_path(app).is_none() {
        return;
    }
    if let Some(on) = app.away.owed_toggle {
        let owed = app.away.owed_denied;
        let local = app.away.denied;
        // The summary counts every window: the file's count plus what this one still owes.
        let written = save(app, |cur| {
            let denied = match cur {
                _ if on => 0,
                StateRead::Read(_, d) => d.saturating_add(owed),
                _ => local,
            };
            Some((on, denied))
        });
        let Some((_, denied)) = written else {
            return;
        };
        app.away.owed_toggle = None;
        app.away.owed_denied = 0;
        app.away.denied = denied;
        return;
    }
    let n = app.away.owed_denied;
    if n == 0 {
        return;
    }
    let written = save(app, |cur| match cur {
        StateRead::Read(on, d) => Some((on, d.saturating_add(n))),
        _ => None,
    });
    if let Some((_, denied)) = written {
        app.away.owed_denied = 0;
        app.away.denied = denied;
    }
}

/// Away mode is on (the state file is read first when it was not yet).
pub fn is_on(app: &mut App) -> bool {
    if !app.away.loaded {
        load(app);
    }
    app.away.on
}

// ---- toggling -----------------------------------------------------------------------------------

fn toggle_cmd(app: &mut App, _: CmdArgs) -> CmdResult {
    let on = !is_on(app);
    set(app, on);
    Ok(())
}

/// Turns away mode on or off for this vr-ide: the state file, every session's settings, a
/// notice (off: how many prompts were refused meanwhile).
pub fn set(app: &mut App, on: bool) {
    if is_on(app) == on {
        return;
    }
    // Written now when the lock is free, else on a later tick; until then the window follows
    // its own toggle, not the file. The summary is the count of every window as the file holds
    // it (when the write waits: the file read without the lock plus what this window still owes);
    // a new away period starts at zero.
    app.away.owed_toggle = Some(on);
    flush(app);
    let mut denied = app.away.denied;
    if !on && app.away.owed_toggle.is_some() {
        // The write waits for the lock: the file's count (read without it) plus what this
        // window still owes is every window's, not this window's last view of it.
        if let Some(path) = state_path(app)
            && let StateRead::Read(_, d) = state_of(&path)
        {
            denied = d.saturating_add(app.away.owed_denied);
        }
    }
    app.away.on = on;
    if on {
        app.away.denied = 0;
        app.away.owed_denied = 0;
    }
    app.away.watches.clear();
    app.away.noticed = false;
    app.away.remote_noticed = false;
    app.away.waiting.clear();
    sync_settings(app);
    if on {
        // Back away before they restarted: they still hold the away settings. A restart for a
        // removed workspace root (P4-6) is still due.
        app.away.restarts.retain(|_, r| r.roots);
        app.info(app.t("away.on"));
    } else {
        let restarting = plan_restarts(app);
        if restarting > 0 {
            app.info(app.tf(
                "away.off_restart",
                &[("n", &denied), ("sessions", &restarting)],
            ));
        } else {
            app.info(app.tf("away.off", &[("n", &denied)]));
        }
    }
    app.dirty = true;
}

/// Keys or a paste sent to an AI tab, as the bytes sent: a finished line saying the user is away
/// or back toggles away mode.
pub fn typed(app: &mut App, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let mut chars = text.chars();
    let mut lines = Vec::new();
    while let Some(c) = chars.next() {
        let line = &mut app.away.line;
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some('O') => {
                    chars.next();
                }
                _ => {}
            },
            '\u{7f}' | '\u{8}' => {
                line.pop();
            }
            // ctrl+u / ctrl+c clear the input in claude.
            '\u{15}' | '\u{3}' => line.clear(),
            '\r' | '\n' => lines.push(std::mem::take(line)),
            c if c.is_control() => {}
            c if line.chars().count() < LINE_MAX => line.push(c),
            _ => {}
        }
    }
    for l in lines {
        if let Some(on) = phrase(&l) {
            set(app, on);
        }
    }
}

// ---- settings -----------------------------------------------------------------------------------

/// The hook command for this vr-ide: `'<exe>' --ai-away-hook '<state>/ai-away'`; `None` when a
/// path cannot be named in a shell command.
fn hook_command(app: &App) -> Option<String> {
    let exe = match app.ai.usage_exe.clone() {
        Some(e) => e,
        None => std::env::current_exe().ok()?,
    };
    let state = state_path(app)?;
    let ok = |p: &Path| {
        p.to_str()
            .filter(|s| p.is_absolute() && !s.chars().any(|c| c.is_control() || c == '\\'))
            .map(str::to_owned)
    };
    Some(format!(
        "{} {AI_AWAY_HOOK_FLAG} {}",
        super::usage::shell_quote(&ok(&exe)?),
        super::usage::shell_quote(&ok(&state)?)
    ))
}

/// Writes the current away state into one settings file; true when it holds it now.
fn apply(app: &App, settings: &Path, on: bool) -> bool {
    let hook = if on {
        match hook_command(app) {
            Some(h) => Some(h),
            None => return false,
        }
    } else {
        None
    };
    super::usage::rewrite_settings(settings, |v| edit_settings(v, hook.as_deref())).is_ok()
}

/// A claude settings file of a new session (`--settings <file>`): away's keys go in before the
/// tool starts. Called right after the file is made.
pub fn on_prepared(app: &mut App, files: &super::usage::SessionFiles) {
    if files.args.first().is_none_or(|a| a != "--settings") || !is_on(app) {
        return;
    }
    if apply(app, &files.settings, true) {
        app.away.applied.insert(files.settings.clone(), true);
        app.away.started_away.insert(files.settings.clone());
    }
}

/// Away mode went off: every running local session whose tool started with the away settings
/// is to be restarted at its next idle point ([`restarts`]). Returns how many.
fn plan_restarts(app: &mut App) -> usize {
    let away = &mut app.away;
    let mut n = 0;
    for s in &app.ai.sessions {
        let started_away = s
            .usage_files
            .as_ref()
            .is_some_and(|f| away.started_away.contains(&f.settings));
        if started_away && s.running() && !s.tab.is_remote() {
            n += 1;
            away.restarts.entry(s.serial).or_insert_with(|| Restart {
                planned: Some(Instant::now()),
                ..Restart::default()
            });
        }
    }
    n
}

/// Session `serial` was started with a workspace root that is gone (P4-6, D141): it is
/// restarted on its conversation at its next idle point ([`restarts`]), so its new argv and
/// settings no longer name that root. A remote or ended session is left alone.
pub(crate) fn plan_roots_restart(app: &mut App, serial: u64) {
    let Some(s) = app.ai.sessions.iter().find(|s| s.serial == serial) else {
        return;
    };
    if !s.running() || s.tab.is_remote() {
        return;
    }
    app.away
        .restarts
        .entry(serial)
        .or_insert_with(|| Restart {
            planned: Some(Instant::now()),
            ..Restart::default()
        })
        .roots = true;
}

/// Every open session's settings file holds the current state (a file never written by away
/// mode holds "off").
fn sync_settings(app: &mut App) {
    let on = app.away.on;
    let files: Vec<PathBuf> = app
        .ai
        .sessions
        .iter()
        .filter_map(|s| s.usage_files.as_ref())
        .filter(|f| f.args.first().is_some_and(|a| a == "--settings"))
        .map(|f| f.settings.clone())
        .collect();
    app.away.applied.retain(|p, _| files.contains(p));
    app.away.started_away.retain(|p| files.contains(p));
    for f in files {
        if app.away.applied.get(&f).copied().unwrap_or(false) != on && apply(app, &f, on) {
            app.away.applied.insert(f, on);
        }
    }
}

// ---- the loop -----------------------------------------------------------------------------------

/// One loop pass: the state other windows wrote, the settings files, and while away the
/// fallback on every claude session's screen. True when something must be redrawn.
pub fn tick(app: &mut App, now: Instant) -> bool {
    let mut dirty = false;
    // What a busy lock kept from the file goes first.
    if app.away.owed_toggle.is_some() || app.away.owed_denied > 0 {
        flush(app);
    }
    // The state file is read on the first pass after a LOCAL session is there.
    let reads = super::uses_local_state(app);
    if reads
        && (!app.away.loaded
            || app
                .away
                .synced_at
                .is_none_or(|t| now.saturating_duration_since(t) >= SYNC_GAP))
    {
        app.away.synced_at = Some(now);
        dirty |= load(app);
    }
    sync_settings(app);
    if app.away.on {
        dirty |= fallback(app, now);
    }
    if !app.away.restarts.is_empty() {
        dirty |= restarts(app, now);
    }
    dirty
}

/// The session's screen as rows, or `None` while it is scrolled back (the rows are not the
/// screen then).
fn screen(s: &super::AiSession) -> Option<(Vec<String>, usize)> {
    let grid = s.tab.grid_now();
    (grid.scroll_offset == 0).then(|| {
        (
            (0..grid.rows).map(|r| grid.row_text(r)).collect(),
            grid.cols,
        )
    })
}

/// claude's idle point, by the account switch's rules (SEC-30): quiet for a second, its idle
/// input box on screen ([`super::switch::start_screen`]) with nothing typed in it, no dialog
/// and no turn running.
fn idle(s: &super::AiSession, now: Instant) -> bool {
    if !s.running() || !s.limit_watch.quiet(now) {
        return false;
    }
    let Some((rows, cols)) = screen(s) else {
        return false;
    };
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    dialog(&rows).is_none()
        && !rows.iter().any(|r| r.contains("esc to interrupt"))
        && super::switch::start_screen(&s.tool, &rows, cols) == super::switch::Shown::Ready
        && input_text(&rows) == Some("")
        && footer_idle(&rows, s.usage.as_ref())
}

/// The footer under claude's input box (the rows after the box's lower rule) shows nothing but
/// what an idle claude shows there: an allow-list, so any other row — a background task, agent
/// or shell pill in whatever wording, a notice, a row cut by a narrow panel — means "not idle"
/// and the session is not restarted (the restart could end work vr-ide cannot see).
pub fn footer_idle(rows: &[&str], usage: Option<&super::usage::Usage>) -> bool {
    let rows = drawn(rows);
    let is_rule = super::limits::is_rule;
    let Some(input) = (1..rows.len()).rev().find(|&r| {
        super::limits::strip(rows[r])
            .1
            .strip_prefix(super::limits::PROMPTS)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            && is_rule(rows[r - 1])
    }) else {
        return false;
    };
    let Some(lower) = rows[input + 1..].iter().position(|r| is_rule(r)) else {
        return false;
    };
    rows[input + 2 + lower..]
        .iter()
        .all(|r| idle_footer_row(r, usage))
}

/// One footer row of an idle claude: empty, or parts (split on `·` and wide gaps) each of which
/// is `? for shortcuts`, a mode hint (`⏵⏵ accept edits on (shift+tab to cycle)`), or a piece
/// of vr-ide's own statusLine row (`Opus 5.5 · 5h 63%`: the session's reported model, `5h N%`).
fn idle_footer_row(row: &str, usage: Option<&super::usage::Usage>) -> bool {
    let model = usage.and_then(|u| u.model.as_deref());
    row.split('·')
        .flat_map(|p| p.split("  "))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .all(|p| {
            p == "? for shortcuts"
                || mode_hint(p)
                || five_hour(p)
                || model.is_some_and(|m| p == m.trim())
        })
}

/// claude's permission mode hint: one of [`MODE_INDICATORS`] followed by ` on`, after an
/// optional mode glyph, before an optional `(shift+tab to cycle)`.
fn mode_hint(p: &str) -> bool {
    let t = p
        .strip_suffix("(shift+tab to cycle)")
        .map_or(p, str::trim_end);
    let t = t.trim_start_matches(['⏵', '⏸', '⏩', '⏭', '▶', ' ']);
    t.strip_suffix(" on")
        .is_some_and(|w| MODE_INDICATORS.contains(&w))
}

/// claude 2.1.332's permission mode indicators (`indicator:"…"` in its binary); the footer
/// shows one followed by ` on`. Any other text there is not an idle footer.
const MODE_INDICATORS: &[&str] = &[
    "accept edits",
    "auto mode",
    "bypass permissions",
    "don't ask",
    "manual mode",
    "plan mode",
];

/// `5h N%` of vr-ide's statusLine row.
fn five_hour(p: &str) -> bool {
    p.strip_prefix("5h ")
        .and_then(|r| r.strip_suffix('%'))
        .is_some_and(|n| !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Moves each planned restart on: at the session's idle point (and once its conversation id is
/// known) the run is hung up; once it has exited (killed after [`super::switch::END_WAIT`]) it is
/// started again on that conversation by id, as Enter on an exited session does, so the new
/// settings file has no away keys. A switch under way goes first; a run that ended by itself is
/// left to the user; one that does not end is given up with a notice.
fn restarts(app: &mut App, now: Instant) -> bool {
    use super::switch::{END_WAIT, KILL_WAIT};
    let mut dirty = false;
    let mut stuck = Vec::new();
    let serials: Vec<u64> = app.away.restarts.keys().copied().collect();
    for serial in serials {
        let Some(i) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
            app.away.restarts.remove(&serial);
            continue;
        };
        let s = &app.ai.sessions[i];
        if s.switch.busy() {
            continue;
        }
        let Some(r) = app.away.restarts.get_mut(&serial) else {
            continue;
        };
        match r.ending {
            None => {
                if !s.running() {
                    app.away.restarts.remove(&serial);
                    continue;
                }
                if r.read_at
                    .is_some_and(|t| now.saturating_duration_since(t) < READ_GAP)
                {
                    continue;
                }
                r.read_at = Some(now);
                if s.session_id().is_none() || !idle(s, now) {
                    // Not restartable for RESTART_NOTICE: one notice asks the user to do it.
                    let late = r
                        .planned
                        .is_some_and(|t| now.saturating_duration_since(t) >= RESTART_NOTICE);
                    if late && !r.noticed {
                        r.noticed = true;
                        stuck.push((i, r.roots));
                    }
                    continue;
                }
                r.ending = Some((now, None));
                s.tab.hang_up();
            }
            Some((_, _)) if !s.running() => {
                app.away.restarts.remove(&serial);
                start_again(app, i);
                dirty = true;
            }
            Some((since, None)) => {
                if now.saturating_duration_since(since) >= END_WAIT {
                    r.ending = Some((since, Some(now)));
                    s.tab.force_kill();
                }
            }
            Some((_, Some(at))) => {
                if now.saturating_duration_since(at) >= KILL_WAIT {
                    let roots = r.roots;
                    app.away.restarts.remove(&serial);
                    let label = app.ai.label(i);
                    let text = if roots {
                        app.tf("ai_roots.restart_failed", &[("session", &label)])
                    } else {
                        app.tf("away.restart_failed", &[("session", &label)])
                    };
                    app.warn(text);
                    dirty = true;
                }
            }
        }
    }
    for (i, roots) in stuck {
        let label = app.ai.label(i);
        let text = if roots {
            app.tf("ai_roots.restart_stuck", &[("session", &label)])
        } else {
            app.tf("away.restart_stuck", &[("session", &label)])
        };
        app.warn(text);
        dirty = true;
    }
    dirty
}

/// Starts session `i`'s tool again in its tab on its conversation (the run has exited): a local
/// claude tab after its snapshot check, as Enter does.
fn start_again(app: &mut App, i: usize) {
    let s = &app.ai.sessions[i];
    let (team, serial, tool) = (s.team, s.serial, s.tool.clone());
    if !super::team_start::needs_check(app, &tool, team) {
        super::restart_in(app, i, super::spawn::Kind::Ordinary);
        return;
    }
    if super::team_start::waits_for(app, serial) {
        return;
    }
    if let Err(e) = super::team_start::check(app, super::team_start::Then::Restart { serial }) {
        app.error(e);
    }
}

/// Whether the program of a tab on `place` can be reached now: LOCAL always; an SSH place only
/// while it is live (connected, or reconnecting under its supervisor). A place no longer in the
/// window is not.
fn place_live(app: &App, place: PlaceId) -> bool {
    place.is_local() || app.places.ssh(place).is_some_and(SshWorkspace::is_live)
}

/// Reads each running claude session's screen (at most every [`READ_GAP`]) and answers a dialog
/// that waits on the user. A session whose SSH workspace is not live gets nothing (its screen is
/// what the link last drew, not what waits now): it is listed once as waiting for the reconnect
/// and is answered again once its place is live (plan ssh-ws m5).
fn fallback(app: &mut App, now: Instant) -> bool {
    let serials: Vec<u64> = app.ai.sessions.iter().map(|s| s.serial).collect();
    app.away.watches.retain(|k, _| serials.contains(k));
    // Decided by code from each tab's own place, before the loop takes the sessions.
    let live: Vec<bool> = app
        .ai
        .sessions
        .iter()
        .map(|s| place_live(app, s.tab.place()))
        .collect();
    let mut refused = Vec::new();
    let mut waiting = Vec::new();
    let mut remote = false;
    for (i, s) in app.ai.sessions.iter().enumerate() {
        if s.tool != "claude" || !s.running() {
            continue;
        }
        if !live[i] {
            // What was under way starts over once the place is back.
            app.away.watches.remove(&s.serial);
            waiting.push((i, s.serial));
            continue;
        }
        remote |= s.tab.is_remote();
        let w = app.away.watches.entry(s.serial).or_default();
        if w.read_at
            .is_some_and(|t| now.saturating_duration_since(t) < READ_GAP)
        {
            continue;
        }
        w.read_at = Some(now);
        let Some((rows, _)) = screen(s) else {
            continue;
        };
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let shown = dialog(&rows).is_some();
        let before = w.step;
        let Some(send) = next(w, shown, now) else {
            continue;
        };
        match send {
            Send::Esc if before == Step::Idle => refused.push(i),
            // The line is in the input box already (typed before a dialog came back over it):
            // it is not typed twice; Enter follows as usual.
            Send::Nudge if nudge_in_input(&rows) => continue,
            Send::Enter => {
                // The screen again, right before Enter: a dialog that showed since the read
                // above would take Enter as its highlighted choice. It is Esc'd first instead.
                // What is left is the time between this read and the write below; after Esc
                // claude waits at its input box with no turn running, so nothing of its own
                // can open a dialog in that gap.
                let again = screen(s).is_none_or(|(rows, _)| {
                    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
                    dialog(&rows).is_some()
                });
                if again {
                    w.step = Step::Idle;
                    w.at = None;
                    continue;
                }
            }
            _ => {}
        }
        let _ = s.tab.write(send.bytes());
    }
    let mut dirty = false;
    if remote && !app.away.remote_noticed {
        app.away.remote_noticed = true;
        app.warn(app.t("away.remote"));
        dirty = true;
    }
    dirty |= note_waiting(app, &waiting);
    if refused.is_empty() {
        return dirty;
    }
    add_denied(app, refused.len() as u32);
    if !app.away.noticed {
        app.away.noticed = true;
        let label = app.ai.label(refused[0]);
        app.warn(app.tf("away.refused", &[("session", &label)]));
    }
    true
}

/// One notice listing the sessions (index, serial) that newly wait for their SSH workspace to
/// reconnect; the ones live again leave the list. True when a notice was shown.
fn note_waiting(app: &mut App, waiting: &[(usize, u64)]) -> bool {
    let new: Vec<usize> = waiting
        .iter()
        .filter(|(_, serial)| !app.away.waiting.contains(serial))
        .map(|(i, _)| *i)
        .collect();
    app.away.waiting = waiting.iter().map(|(_, serial)| *serial).collect();
    if new.is_empty() {
        return false;
    }
    let labels: Vec<String> = new.iter().map(|i| app.ai.label(*i)).collect();
    let text = app.tf("away_place.waiting", &[("sessions", &labels.join(", "))]);
    app.warn(text);
    true
}

/// The status bar's mark while away.
pub fn status_text(app: &App) -> Option<String> {
    app.away.on.then(|| format!(" {} ", app.t("away.status")))
}

// ---- the hook -----------------------------------------------------------------------------------

/// `vr-ide --ai-away-hook <state>` (claude's PreToolUse hook): while the state file says away
/// (or is there but unreadable: a link, too big, bad JSON), a denied tool gets the deny JSON on
/// stdout; anything else, and everything once the file says off or is missing, gets no output.
/// Always exit 0.
pub fn run_hook(state: &Path) -> i32 {
    let mut input = Vec::new();
    if std::io::stdin()
        .take(HOOK_INPUT_MAX)
        .read_to_end(&mut input)
        .is_err()
    {
        return 0;
    }
    // A missing file is off; one that is there but cannot be read fails closed (away).
    let away = match state_of(state) {
        StateRead::Missing => false,
        StateRead::Read(on, _) => on,
        StateRead::Unreadable => true,
    };
    if !away {
        return 0;
    }
    if let Some(answer) = hook_answer(&input) {
        let mut out = std::io::stdout();
        let _ = out.write_all(answer.as_bytes()).and_then(|()| out.flush());
    }
    0
}
