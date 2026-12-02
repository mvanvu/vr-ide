//! What a claude session's screen shows, read from its terminal grid: a dialog that waits on the
//! user ([`dialog`]), the text in claude's input box ([`input_text`], [`input_empty`]) and
//! claude's idle point ([`idle`]: quiet, the idle input box empty, no dialog, no turn running,
//! an idle footer). The planned restart ([`super::restart`]) waits for the idle point; the
//! ai-dev-team shortcuts ([`super::team_cmds`]) never type over a draft or into a dialog.

use std::time::Instant;

/// Rows from the bottom of the screen a dialog is looked for in.
const DIALOG_ROWS: usize = 40;

/// A dialog that waits on the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    /// "Do you want to …?" / "Would you like to proceed?" with numbered Yes / No choices.
    Permission,
    /// The AskUserQuestion widget.
    Question,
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
/// input footer below its first choice; claude replaces the input box with the dialog). A
/// permission dialog has an accepting choice (`Yes…`, `Allow…`), a declining one (`No…`,
/// `Deny…`; Esc picks it) and its question right above the choices ([`question`]) or one of
/// [`TITLES`] over them. Wording checked against claude 2.1.334 (each shape has a fixture in
/// `ai_claude_screen_tests.rs`), plus the AskUserQuestion widget's `Type something.` /
/// `Chat about this` rows. A reply that lists numbered choices is never one: it has no cursor
/// and the input box stands under it.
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
    let word = |w: &str| choices.iter().any(|c| starts_word(c, w));
    let accepts = word("Yes") || word("Allow");
    let declines = word("No") || word("Deny");
    let headed = asks_above(&last[..first]) || titled_above(&last[..first]);
    (headed && accepts && declines).then_some(Dialog::Permission)
}

/// `c` is the word `w` or starts with it followed by something other than a letter or digit:
/// `No`, `No, keep planning`, `Deny (esc)`; never `Not now` or `None`.
fn starts_word(c: &str, w: &str) -> bool {
    c.strip_prefix(w)
        .is_some_and(|rest| rest.chars().next().is_none_or(|ch| !ch.is_alphanumeric()))
}

/// Titles of claude 2.1.334 permission dialogs that put no question right above their choices:
/// EnterPlanMode's box, ExitPlanMode's (`Exit plan mode?`, `Ready to code?`) and Claude in
/// Chrome's `Claude in Chrome wants to <action> on <site>` (choices `Allow` / `Deny (esc)`).
const TITLES: &[&str] = &[
    "Enter plan mode?",
    "Exit plan mode?",
    "Ready to code?",
    "Claude in Chrome wants to ",
    "Use skill ",
];

/// Rows above the choices a dialog's title is looked for in.
const TITLE_ROWS: usize = 16;

/// One of [`TITLES`] stands within [`TITLE_ROWS`] rows above the choices, with no input row and
/// no reply bullet (`●`) between: the title of the dialog the choices belong to.
fn titled_above(above: &[&str]) -> bool {
    above
        .iter()
        .rev()
        .take(TITLE_ROWS)
        .take_while(|r| !input_row(r) && !clean(r).starts_with('●'))
        .any(|r| {
            let t = clean(r);
            TITLES.iter().any(|title| t.starts_with(title))
        })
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

/// A permission or plan question row: `Do you want to …?` (a command, an edit, a new file, a
/// fetch, a connection outside the sandbox), `Called as "…". Do you want to proceed?` (an MCP
/// skill), `… Would you like to proceed?` (the plan), `Use skill "…"?`.
fn question(t: &str) -> bool {
    question_start(t) && t.contains('?')
}

/// Asks to proceed, anywhere in the row.
const PROCEED: &[&str] = &["Do you want to proceed", "Would you like to proceed"];

fn question_start(t: &str) -> bool {
    t.starts_with("Do you want to")
        || t.starts_with("Use skill ")
        || PROCEED.iter().any(|p| t.contains(p))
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

/// claude's input box on screen: the prompt row (right under a rule) and its lower rule (within
/// four rows below), searched from the bottom.
fn input_box(rows: &[&str]) -> Option<(usize, usize)> {
    let first = rows.len().saturating_sub(super::limits::WINDOW);
    (first.max(1)..rows.len()).rev().find_map(|r| {
        let rest = super::limits::strip(rows[r])
            .1
            .strip_prefix(super::limits::PROMPTS)?;
        let lower = rows[r + 1..]
            .iter()
            .take(4)
            .position(|row| super::limits::is_rule(row))?;
        (super::limits::is_rule(rows[r - 1]) && (rest.is_empty() || rest.starts_with(' ')))
            .then_some((r, r + 1 + lower))
    })
}

/// The text on the prompt row of claude's input box, if the box is on screen. A draft can go on
/// below that row: [`input_empty`] says whether the whole box is empty.
pub fn input_text<'a>(rows: &[&'a str]) -> Option<&'a str> {
    let rows = drawn(rows);
    let (r, _) = input_box(rows)?;
    super::limits::strip(rows[r])
        .1
        .strip_prefix(super::limits::PROMPTS)
        .map(str::trim)
}

/// Whether claude's input box holds nothing: the prompt row and every row down to the box's
/// lower rule are blank. `None` when the box is not on screen.
pub fn input_empty(rows: &[&str]) -> Option<bool> {
    let rows = drawn(rows);
    let (r, lower) = input_box(rows)?;
    Some(input_text(rows) == Some("") && rows[r + 1..lower].iter().all(|row| blank(row)))
}

/// The session's screen as rows, or `None` while it is scrolled back (the rows are not the
/// screen then).
pub(crate) fn screen(s: &super::AiSession) -> Option<(Vec<String>, usize)> {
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
pub(crate) fn idle(s: &super::AiSession, now: Instant) -> bool {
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
        && input_empty(&rows) == Some(true)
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
