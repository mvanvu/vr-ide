//! The Monitor view of the AI panel (P3 M8/M9, AC-M8, AC-M12): the state header, the findings,
//! the proposals and the user-level overrides as one list, and a detail pane per item; a proposal
//! committed to the run's pull request branch shows that branch or pull request and its commit
//! (D-WS2-8, AC-M1). State, data, keys and the confirm dialog live in `ai::monitor_tab`; this
//! file only draws (the footer names the action keys only where they can act).
//!
//! Every text drawn here is written by the monitor model, by agents or by hand (a finding's
//! quote is a digest line, a rationale is model prose): it is data (SEC-M3) and goes through
//! `ui::safe_text::sanitize` before it is measured or drawn. The diff is rendered by code from
//! the proposal's validated edits, never from the model's prose.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::ai::monitor_tab::{self, FindingState, Item, JobKind, MonitorTab};
use crate::app::App;
use crate::orch::mon_model::{
    FindingClass, FindingRecord, MrPhase, PrRun, PrRunState, Proposal, ProposalKind,
    ProposalRecord, ProposalState, PushState,
};
use crate::orch::mon_override::{Dropped, Entry};
use crate::orch::mon_pr::short;
use crate::orch::mon_store::MonitorFile;
use crate::orch::mon_validate::{DiffKind, DiffLine, is_safety_line};
use crate::theme::Theme;
use crate::ui::orch_board::truncate;
use crate::ui::safe_text::sanitize;

/// Lines of a landing's gate log shown, from its end.
const GATE_TAIL: usize = 12;
/// Longest a gate-log line is kept before it is drawn.
const GATE_LINE: usize = 400;
/// Most diff lines built for the detail (a proposal holds at most 8 edits of 4 KiB).
const DIFF_MAX: usize = 400;

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

/// A text for one list cell: its line breaks are spaces first (a break escaped by `sanitize`
/// would show as `^J`), then it is sanitized.
fn row_text(s: &str) -> String {
    sanitize(&s.replace('\n', " "))
}

/// `s` cut into pieces of at most `w` cells, at spaces; only a word longer than `w` is cut in
/// the middle (an empty text is one empty piece).
fn wrap(s: &str, w: usize) -> Vec<String> {
    if w == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut used = 0;
    // `pending` is the run of spaces before the next word, kept only when the word fits after it.
    let mut pending = String::new();
    let mut word = String::new();
    let mut flush =
        |cur: &mut String, used: &mut usize, pending: &mut String, word: &mut String| {
            if word.is_empty() {
                return;
            }
            let ww = width_of(word);
            let pw = width_of(pending);
            if *used + pw + ww <= w {
                cur.push_str(pending);
                cur.push_str(word);
                *used += pw + ww;
            } else {
                if !cur.is_empty() {
                    out.push(std::mem::take(cur));
                }
                *used = 0;
                if ww <= w {
                    cur.push_str(word);
                    *used = ww;
                } else {
                    // A token longer than the line: the only hard cut.
                    for c in word.chars() {
                        let cw = width_of(c.encode_utf8(&mut [0; 4]));
                        if *used + cw > w && !cur.is_empty() {
                            out.push(std::mem::take(cur));
                            *used = 0;
                        }
                        cur.push(c);
                        *used += cw;
                    }
                }
            }
            pending.clear();
            word.clear();
        };
    for c in s.chars() {
        if c == ' ' {
            flush(&mut cur, &mut used, &mut pending, &mut word);
            pending.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut cur, &mut used, &mut pending, &mut word);
    // Spaces left at the end of the text, or all of an empty-looking text, keep what fits.
    if cur.is_empty() && !pending.is_empty() {
        cur = pending.chars().take(w).collect();
    }
    out.push(cur);
    out
}

/// The zone the times are shown in; under test a flag makes it unknown.
fn zone() -> &'static crate::ai::limits::Zone {
    #[cfg(test)]
    if tests_unknown_zone::get() {
        static UNKNOWN: std::sync::OnceLock<crate::ai::limits::Zone> = std::sync::OnceLock::new();
        return UNKNOWN.get_or_init(crate::ai::limits::Zone::unknown);
    }
    crate::ai::limits::Zone::local()
}

#[cfg(test)]
pub(crate) mod tests_unknown_zone {
    use std::cell::Cell;
    thread_local!(static UNKNOWN: Cell<bool> = const { Cell::new(false) });
    pub fn get() -> bool {
        UNKNOWN.with(|u| u.get())
    }
    pub fn set(v: bool) {
        UNKNOWN.with(|u| u.set(v));
    }
}

/// `HH:MM` of a unix time in the zone vr-ide runs in.
fn clock(at: i64) -> String {
    let hm = (at + zone().offset(at)).rem_euclid(86_400);
    format!("{:02}:{:02}", hm / 3600, hm % 3600 / 60)
}

// ---------------------------------------------------------------- labels and styles

fn proposal_state(app: &App, s: ProposalState) -> &'static str {
    match s {
        ProposalState::Waiting => app.t("orch_monitor.p_waiting"),
        ProposalState::Approved => app.t("orch_monitor.p_approved"),
        ProposalState::Applying => app.t("orch_monitor.p_applying"),
        ProposalState::GateFailed => app.t("orch_monitor.p_gate_failed"),
        ProposalState::Stale => app.t("orch_monitor.p_stale"),
        ProposalState::Merged => app.t("orch_monitor.p_merged"),
        ProposalState::PushFailed => app.t("orch_monitor.p_push_failed"),
        ProposalState::Override => app.t("orch_monitor.p_override"),
        ProposalState::Task => app.t("orch_monitor.p_task"),
        ProposalState::Rejected => app.t("orch_monitor.p_rejected"),
        ProposalState::InPr => app.t("orch_monitor.p_in_pr"),
    }
}

fn proposal_style(s: ProposalState, theme: &Theme) -> Style {
    match s {
        ProposalState::Waiting => theme.attention,
        ProposalState::Approved | ProposalState::Applying => Style::default().fg(theme.ai_accent()),
        ProposalState::GateFailed | ProposalState::Stale | ProposalState::PushFailed => theme.error,
        ProposalState::Merged
        | ProposalState::Override
        | ProposalState::Task
        | ProposalState::InPr => theme.ok,
        ProposalState::Rejected => theme.dim,
    }
}

fn finding_state(app: &App, s: FindingState) -> &'static str {
    match s {
        FindingState::Plain => "",
        FindingState::ForYou => app.t("orch_monitor.f_you"),
        FindingState::Done => app.t("orch_monitor.f_done"),
        FindingState::Declined => app.t("orch_monitor.f_declined"),
        FindingState::Open => app.t("orch_monitor.f_open"),
        FindingState::Unacked => app.t("orch_monitor.f_unacked"),
    }
}

fn finding_style(s: FindingState, theme: &Theme) -> Style {
    match s {
        FindingState::Plain | FindingState::Declined => theme.dim,
        FindingState::ForYou => theme.attention,
        FindingState::Done => theme.ok,
        FindingState::Open => theme.warning,
        FindingState::Unacked => theme.error.add_modifier(Modifier::BOLD),
    }
}

fn class_label(app: &App, c: FindingClass) -> &'static str {
    match c {
        FindingClass::RunFix => app.t("orch_monitor.c_run_fix"),
        FindingClass::Rules => app.t("orch_monitor.c_rules"),
        FindingClass::Note => app.t("orch_monitor.c_note"),
    }
}

fn kind_label(app: &App, k: ProposalKind) -> &'static str {
    match k {
        ProposalKind::Text => app.t("orch_monitor.k_text"),
        ProposalKind::Code => app.t("orch_monitor.k_code"),
    }
}

fn dest_label(app: &App, p: &Proposal) -> &'static str {
    match p.destination {
        crate::orch::mon_model::Destination::Repo => app.t("orch_monitor.dest_repo"),
        crate::orch::mon_model::Destination::Override => app.t("orch_monitor.dest_override"),
    }
}

/// The phase as its wire name (`gate-failed`, `push-failed`, …).
fn phase_name(p: MrPhase) -> String {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

// ---------------------------------------------------------------- the diff

/// The unified-diff-shaped lines of a proposal, built by code from its validated edits: the
/// removed lines (`old`), then the added ones (`new`), per edit, bounded. The monitor's prose is
/// not in it. `safety` marks the removed lines the safety lexicon flags (only for a `safety`
/// proposal).
pub fn edits_diff(p: &Proposal) -> Vec<(DiffLine, bool)> {
    let mut out: Vec<(DiffLine, bool)> = Vec::new();
    let line = |kind, text: String, mark: bool| (DiffLine { kind, text }, mark);
    'edits: for (i, e) in p.edits.iter().enumerate() {
        let head = [
            line(DiffKind::File, format!("--- a/{}", e.target), false),
            line(DiffKind::File, format!("+++ b/{}", e.target), false),
            line(
                DiffKind::Hunk,
                format!("@@ edit {} of {} @@", i + 1, p.edits.len()),
                false,
            ),
        ];
        let removed = e.old.split('\n').map(|l| {
            let mark = p.safety && is_safety_line(l);
            line(DiffKind::Removed, format!("-{l}"), mark)
        });
        let added = e
            .new
            .split('\n')
            .map(|l| line(DiffKind::Added, format!("+{l}"), false));
        for l in head.into_iter().chain(removed).chain(added) {
            if out.len() >= DIFF_MAX {
                out.push(line(DiffKind::Note, "diff cut".into(), false));
                break 'edits;
            }
            out.push(l);
        }
    }
    out
}

// ---------------------------------------------------------------- detail lines

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Title,
    Label,
    Plain,
    Dim,
    Band,
    Diff(DiffKind),
    Marked,
}

/// One logical line of the detail: its look, whether a long text wraps (else it is cut), and the
/// raw text (sanitized when drawn).
struct DLine {
    look: Look,
    wrap: bool,
    text: String,
    /// Vr-ide's own mark after a cut line; it stays on screen when the text is cut to the width.
    tail: String,
}

fn dl(look: Look, wrap: bool, text: impl Into<String>) -> DLine {
    DLine {
        look,
        wrap,
        text: text.into(),
        tail: String::new(),
    }
}

fn text_lines(out: &mut Vec<DLine>, look: Look, text: &str) {
    for l in text.split('\n') {
        out.push(dl(look, true, l));
    }
}

fn finding_lines(app: &App, f: &FindingRecord) -> Vec<DLine> {
    let x = &f.finding;
    let mut out = vec![
        dl(
            Look::Title,
            false,
            app.tf(
                "orch_monitor.d_finding",
                &[
                    ("id", &x.id),
                    ("class", &class_label(app, x.class)),
                    ("rule", &x.rule_ref),
                ],
            ),
        ),
        dl(
            Look::Dim,
            false,
            app.tf("orch_monitor.d_by", &[("actor", &x.actor), ("at", &x.at)]),
        ),
    ];
    let state = monitor_tab::finding_state(f);
    if state != FindingState::Plain {
        let ack = match &f.ack {
            Some(a) if !a.reason.is_empty() => {
                format!("{} ({})", finding_state(app, state), a.reason)
            }
            _ => finding_state(app, state).to_string(),
        };
        out.push(dl(
            Look::Plain,
            true,
            format!("{}: {ack}", app.t("orch_monitor.d_ack")),
        ));
    }
    out.push(dl(Look::Plain, false, ""));
    out.push(dl(
        Look::Label,
        false,
        app.tf("orch_monitor.d_evidence", &[("line", &x.line_id)]),
    ));
    text_lines(&mut out, Look::Dim, &x.quote);
    out.push(dl(Look::Plain, false, ""));
    out.push(dl(Look::Label, false, app.t("orch_monitor.d_text")));
    text_lines(&mut out, Look::Plain, &x.text);
    if !x.instruction.is_empty() {
        out.push(dl(Look::Plain, false, ""));
        out.push(dl(Look::Label, false, app.t("orch_monitor.d_instruction")));
        text_lines(&mut out, Look::Plain, &x.instruction);
    }
    out
}

fn proposal_lines(app: &App, file: &MonitorFile, r: &ProposalRecord) -> Vec<DLine> {
    let p = &r.proposal;
    let mut out = vec![
        dl(
            Look::Title,
            false,
            app.tf(
                "orch_monitor.d_proposal",
                &[
                    ("id", &p.id),
                    ("state", &proposal_state(app, r.state)),
                    ("kind", &kind_label(app, p.kind)),
                ],
            ),
        ),
        dl(
            Look::Plain,
            true,
            app.tf("orch_monitor.d_dest", &[("dest", &dest_label(app, p))]),
        ),
        dl(
            Look::Plain,
            true,
            app.tf(
                "orch_monitor.d_targets",
                &[("files", &p.targets.join(", "))],
            ),
        ),
    ];
    if !p.findings.is_empty() {
        out.push(dl(
            Look::Dim,
            true,
            app.tf("orch_monitor.d_cites", &[("ids", &p.findings.join(", "))]),
        ));
    }
    if let Some(reason) = &r.reject_reason {
        out.push(dl(
            Look::Plain,
            true,
            app.tf("orch_monitor.d_reject", &[("reason", reason)]),
        ));
    }
    if p.safety {
        // Wrapped, never cut: the warning must be readable whole on a narrow panel.
        out.push(dl(Look::Band, true, app.t("orch_monitor.band")));
    }
    out.push(dl(Look::Plain, false, ""));
    out.push(dl(Look::Label, true, app.t("orch_monitor.d_diff")));
    for (d, mark) in edits_diff(p) {
        if mark {
            let mut line = dl(Look::Marked, true, d.text);
            line.tail = format!("  ◀ {}", app.t("orch_monitor.safety_flag"));
            out.push(line);
        } else {
            out.push(dl(Look::Diff(d.kind), false, d.text));
        }
    }
    // The evidence: the digest lines the cited findings quote.
    for id in &p.findings {
        let Some(f) = file.findings.iter().find(|f| f.finding.id == *id) else {
            continue;
        };
        out.push(dl(Look::Plain, false, ""));
        out.push(dl(
            Look::Label,
            false,
            app.tf("orch_monitor.d_evidence", &[("line", &f.finding.line_id)]),
        ));
        text_lines(&mut out, Look::Dim, &f.finding.quote);
    }
    out.push(dl(Look::Plain, false, ""));
    // D-WS2-8 (AC-M1): the pull request branch and commit that hold the proposal now.
    let held = file.pr.holding(&p.id);
    if let Some((run, c)) = held {
        out.push(dl(
            Look::Label,
            true,
            if run.url.is_some() {
                app.tf(
                    "orch_monitor.d_pr",
                    &[
                        ("where", &pr_where(app, run)),
                        ("commit", &short(&c.commit)),
                    ],
                )
            } else {
                app.tf(
                    "orch_monitor.d_branch",
                    &[
                        ("where", &pr_where(app, run)),
                        ("commit", &short(&c.commit)),
                    ],
                )
            },
        ));
    }
    let gate_tail = |out: &mut Vec<DLine>, log: &str| {
        let lines: Vec<&str> = log.lines().collect();
        let from = lines.len().saturating_sub(GATE_TAIL);
        for l in &lines[from..] {
            let cut: String = l.chars().take(GATE_LINE).collect();
            out.push(dl(Look::Dim, true, cut));
        }
    };
    match file
        .mrs
        .iter()
        .filter(|m| m.proposal == p.id)
        .max_by_key(|m| m.n)
    {
        Some(m) => {
            out.push(dl(
                Look::Label,
                false,
                app.tf(
                    "orch_monitor.d_gate",
                    &[
                        ("mr", &format!("MR-{}", m.n)),
                        ("phase", &phase_name(m.phase)),
                    ],
                ),
            ));
            gate_tail(&mut out, &m.gate_log);
        }
        None => match file.pr.gate_logs.get(&p.id) {
            // The plugin check refused its commit to the pull request branch.
            Some(log) => {
                out.push(dl(Look::Label, false, app.t("orch_monitor.d_gate_pr")));
                gate_tail(&mut out, log);
            }
            None if held.is_none() => {
                out.push(dl(Look::Dim, false, app.t("orch_monitor.d_no_gate")))
            }
            None => {}
        },
    }
    if !p.rationale.is_empty() {
        out.push(dl(Look::Plain, false, ""));
        out.push(dl(Look::Label, true, app.t("orch_monitor.d_rationale")));
        text_lines(&mut out, Look::Dim, &p.rationale);
    }
    out
}

/// Where a pull request run's commits are (AC-M1): its pull request's address, else its branch
/// (pushed without a pull request, or kept local when the push was refused or not tried yet).
fn pr_where(app: &App, run: &PrRun) -> String {
    match (&run.url, run.push) {
        (Some(url), _) => sanitize(url),
        (None, PushState::Pushed) => run.branch.clone(),
        (None, PushState::Refused | PushState::Untried) => {
            app.tf("orch_monitor.pr_local", &[("branch", &run.branch)])
        }
    }
}

/// The pull request number at the end of a `.../pull/7` address.
fn pr_number(url: &str) -> Option<String> {
    let (head, num) = url.trim_end_matches('/').rsplit_once('/')?;
    (head.ends_with("/pull") && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()))
        .then(|| num.to_string())
}

/// The run the header names: this runtime's run when it has an open branch, else the newest
/// open run of the store (a viewer window has no runtime run of its own).
fn header_run<'a>(app: &App, file: &'a MonitorFile) -> Option<&'a PrRun> {
    let mine = app
        .orch
        .get()
        .and_then(|o| o.monitor_run_key())
        .and_then(|k| file.pr.open_run(&k));
    mine.or_else(|| {
        file.pr
            .runs
            .iter()
            .rev()
            .find(|r| r.state == PrRunState::Open)
    })
}

fn override_lines(app: &App, e: &Entry) -> Vec<DLine> {
    let mut out = vec![
        dl(
            Look::Title,
            false,
            app.tf("orch_monitor.d_override", &[("n", &e.n)]),
        ),
        dl(Look::Plain, false, ""),
    ];
    text_lines(&mut out, Look::Plain, e.text.trim_end());
    out
}

fn dropped_lines(app: &App, d: &Dropped) -> Vec<DLine> {
    vec![
        dl(Look::Title, false, app.t("orch_monitor.d_dropped")),
        dl(
            Look::Plain,
            true,
            app.tf("orch_monitor.o_why", &[("reason", &d.reason.text())]),
        ),
        dl(Look::Plain, false, ""),
        dl(Look::Dim, true, d.heading.clone()),
    ]
}

/// The list text of an override: its `Target:` line, else its heading.
fn override_rest(e: &Entry) -> String {
    let line = e
        .text
        .lines()
        .find(|l| l.starts_with("Target: "))
        .or_else(|| e.text.lines().next())
        .unwrap_or_default();
    row_text(line)
}

fn style_of(look: Look, theme: &Theme) -> Style {
    match look {
        Look::Title => theme.text.add_modifier(Modifier::BOLD),
        Look::Label => theme.dim.add_modifier(Modifier::BOLD),
        Look::Plain => theme.text,
        Look::Dim => theme.dim,
        Look::Band => theme
            .warning
            .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        Look::Marked => theme
            .git_deleted
            .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        Look::Diff(DiffKind::File) => theme.dim.add_modifier(Modifier::BOLD),
        Look::Diff(DiffKind::Hunk) => Style::default().fg(theme.ai_accent()),
        Look::Diff(DiffKind::Added) => theme.git_added,
        Look::Diff(DiffKind::Removed) => theme.git_deleted,
        Look::Diff(DiffKind::Context) => theme.text,
        Look::Diff(DiffKind::Note) => theme.dim,
    }
}

// ---------------------------------------------------------------- drawing

fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, max: usize, style: Style) {
    buf.set_stringn(x, y, text, max, style);
}

pub fn render(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let base = theme.text;
    let w = usize::from(area.width);
    for y in area.y..area.y + area.height {
        put(buf, area.x, y, &" ".repeat(w), w, base);
    }
    let Some(tab) = &app.ai.monitor else {
        return;
    };
    let watch = &app.ai.mon_watch;
    let file = watch.file();
    let last = area.y + area.height - 1;

    // Header: the title and the switch, then the last scan and when the next is due, as short as
    // a narrow panel needs: with the dots between the parts when they fit, else without.
    let state = &file.state;
    let title = format!(
        "{} {}",
        app.t("orch_monitor.title"),
        if state.on {
            app.t("orch_monitor.on")
        } else {
            app.t("orch_monitor.off")
        }
    );
    let scan = match state.last_scan {
        Some(at) if state.on => {
            let due = at + crate::orch::mon_run::SCAN_EVERY;
            app.tf(
                "orch_monitor.scan_next",
                &[("at", &clock(at)), ("due", &clock(due))],
            )
        }
        Some(at) => app.tf("orch_monitor.last_scan", &[("at", &clock(at))]),
        None => app.t("orch_monitor.no_scan").to_string(),
    };
    // An unknown zone is named once after the times, not after each.
    let scan = if zone().known || state.last_scan.is_none() {
        scan
    } else {
        format!("{scan} UTC")
    };
    let mut head = format!(" {title} · {scan}");
    if width_of(&head) > w {
        head = format!(" {title} {scan}");
    }
    let bold = base.add_modifier(Modifier::BOLD);
    let mut y = area.y;
    if width_of(&head) > w {
        // Still too wide: the scan times get their own row, whole.
        put(buf, area.x, y, &truncate(&format!(" {title}"), w), w, bold);
        y += 1;
        put(buf, area.x, y, &truncate(&format!(" {scan}"), w), w, bold);
    } else {
        put(buf, area.x, y, &truncate(&head, w), w, bold);
    }
    y += 1;

    // Counts, and why the view cannot change anything when another vr-ide orchestrates.
    if y <= last {
        let n: [(&str, &dyn std::fmt::Display); 3] = [
            ("findings", &file.findings.len()),
            ("proposals", &file.proposals.len()),
            ("waiting", &monitor_tab::waiting(file)),
        ];
        let mut counts = app.tf("orch_monitor.counts", &n);
        // The short form leads with the waiting number, so a narrow panel never hides it.
        if width_of(&counts) > w.saturating_sub(2) {
            counts = app.tf("orch_monitor.counts_short", &n);
        }
        put(
            buf,
            area.x + 1,
            y,
            &truncate(&counts, w.saturating_sub(2)),
            w,
            theme.dim,
        );
        y += 1;
        // D-WS2-8 (AC-M1): the pull request (or branch) the run's proposals are committed to.
        if let Some(run) = header_run(app, file)
            && y <= last
        {
            let place = pr_where(app, run);
            let count = run.commits.len();
            let head = match (&run.url, run.url.as_deref().and_then(pr_number)) {
                (Some(_), Some(num)) => app.tf(
                    "orch_monitor.pr_header_num",
                    &[("num", &num), ("n", &count), ("where", &place)],
                ),
                (Some(_), None) => app.tf(
                    "orch_monitor.pr_header",
                    &[("where", &place), ("n", &count)],
                ),
                // No pull request: it is a branch, not one.
                (None, _) => app.tf(
                    "orch_monitor.pr_header_branch",
                    &[("where", &place), ("n", &count)],
                ),
            };
            put(
                buf,
                area.x + 1,
                y,
                &truncate(&head, w.saturating_sub(2)),
                w,
                theme.dim,
            );
            y += 1;
        }
        let viewer = app
            .orch
            .get()
            .is_some_and(|o| o.role() == crate::orch::runtime::Role::Viewer);
        // The reason is on its own row so a narrow panel does not cut it.
        if viewer && y <= last {
            put(
                buf,
                area.x + 1,
                y,
                &truncate(app.t("orch_monitor.viewer"), w.saturating_sub(2)),
                w,
                theme.warning,
            );
            y += 1;
        }
        // The check or landing that runs now, and an overrides file that could not be read.
        let busy = watch.busy().map(|(id, kind)| {
            let id = sanitize(id);
            match kind {
                JobKind::Check => app.tf("orch_monitor.busy_check", &[("id", &id)]),
                JobKind::Switch => app.tf("orch_monitor.busy_switch", &[("id", &id)]),
                JobKind::Apply => app.tf("orch_monitor.busy_apply", &[("id", &id)]),
                JobKind::Revert => app.tf("orch_monitor.busy_revert", &[("id", &id)]),
            }
        });
        let unread = watch.overrides_error().map(|e| {
            app.tf(
                "orch_monitor.override_unreadable",
                &[("error", &sanitize(e))],
            )
        });
        for line in [busy, unread].into_iter().flatten() {
            if y > last {
                break;
            }
            put(
                buf,
                area.x + 1,
                y,
                &truncate(&line, w.saturating_sub(2)),
                w,
                theme.warning,
            );
            y += 1;
        }
    }

    // Footer: the keys (the action keys only where they can act).
    let hint = monitor_tab::hint(app, tab.detail);
    if last > y {
        put(
            buf,
            area.x + 1,
            last,
            &truncate(hint, w.saturating_sub(2)),
            w,
            theme.dim,
        );
    }
    let body_end = if last > y { last } else { last + 1 };
    if y >= body_end {
        return;
    }
    let room = usize::from(body_end - y);
    tab.page.set(room);

    if let Some(e) = watch.error() {
        let text = app.tf("orch_monitor.unreadable", &[("error", &sanitize(e))]);
        put(
            buf,
            area.x + 1,
            y,
            &truncate(&text, w.saturating_sub(2)),
            w,
            theme.error,
        );
        return;
    }
    let items = monitor_tab::rows(watch);
    if items.is_empty() {
        put(
            buf,
            area.x + 1,
            y,
            &truncate(app.t("orch_monitor.empty"), w.saturating_sub(2)),
            w,
            theme.dim,
        );
        return;
    }
    let selected = tab.selected.min(items.len() - 1);
    if tab.detail {
        draw_detail(buf, area, y, room, app, tab, file, items[selected], theme);
    } else {
        draw_list(buf, area, y, room, app, tab, &items, selected, theme);
    }
}

enum Row<'a> {
    Head(String),
    Item(usize, Item<'a>),
}

#[allow(clippy::too_many_arguments)]
fn draw_list(
    buf: &mut Buffer,
    area: Rect,
    y0: u16,
    room: usize,
    app: &App,
    tab: &MonitorTab,
    items: &[Item<'_>],
    selected: usize,
    theme: &Theme,
) {
    let w = usize::from(area.width);
    // The id column fits the longest id (entry numbers grow, OVR-10 and on), within bounds.
    let id_w = items
        .iter()
        .map(|it| item_id(it).chars().count())
        .max()
        .unwrap_or(0)
        .clamp(ID_MIN, ID_MAX);
    // A heading opens each section: findings, proposals, overrides (kept and left out).
    let section = |i: &Item<'_>| match i {
        Item::Finding(_) => 0,
        Item::Proposal(_) => 1,
        Item::Override(_) | Item::Dropped(_) => 2,
    };
    let mut rows: Vec<Row<'_>> = Vec::new();
    let mut sel_row = 0;
    let mut open = None;
    for (i, it) in items.iter().enumerate() {
        let s = section(it);
        if open != Some(s) {
            open = Some(s);
            let n = items.iter().filter(|x| section(x) == s).count();
            let title = match s {
                0 => app.t("orch_monitor.sec_findings"),
                1 => app.t("orch_monitor.sec_proposals"),
                _ => app.t("orch_monitor.sec_overrides"),
            };
            rows.push(Row::Head(format!("{title} ({n})")));
        }
        if i == selected {
            sel_row = rows.len();
        }
        rows.push(Row::Item(i, *it));
    }
    // Keep the selected row in view; a heading above the first item stays with it.
    let mut first = tab.scroll.get().min(rows.len().saturating_sub(1));
    if sel_row < first {
        first = sel_row;
    } else if sel_row >= first + room {
        first = sel_row + 1 - room;
    }
    if sel_row == first && first > 0 && matches!(rows[first - 1], Row::Head(..)) {
        first -= 1;
    }
    tab.scroll.set(first);
    for (n, row) in rows.iter().skip(first).take(room).enumerate() {
        let y = y0 + n as u16;
        match row {
            Row::Head(title) => {
                put(
                    buf,
                    area.x + 1,
                    y,
                    &truncate(title, w.saturating_sub(2)),
                    w,
                    theme.dim.add_modifier(Modifier::BOLD),
                );
            }
            Row::Item(i, it) => {
                let on = *i == selected;
                draw_item(buf, area, y, app, it, on, id_w, theme);
            }
        }
    }
}

/// Narrowest and widest id column of the list.
const ID_MIN: usize = 5;
const ID_MAX: usize = 16;

/// A row's id as the list shows it.
fn item_id(it: &Item<'_>) -> String {
    match it {
        Item::Finding(f) => sanitize(&f.finding.id),
        Item::Proposal(p) => sanitize(&p.proposal.id),
        Item::Override(e) => format!("OVR-{}", e.n),
        Item::Dropped(_) => "—".to_string(),
    }
}

/// One list row: a margin, the id (in a column `id_w` wide), the state, then the kind and
/// what it is about.
#[allow(clippy::too_many_arguments)]
fn draw_item(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    app: &App,
    it: &Item<'_>,
    on: bool,
    id_w: usize,
    theme: &Theme,
) {
    let w = usize::from(area.width);
    let pick = |s: Style| if on { theme.list_selected } else { s };
    if on {
        put(buf, area.x, y, &" ".repeat(w), w, theme.list_selected);
    }
    let (id, state, state_style, rest) = match it {
        Item::Finding(f) => {
            let s = monitor_tab::finding_state(f);
            (
                item_id(it),
                finding_state(app, s).to_string(),
                finding_style(s, theme),
                format!(
                    "{} · {} · {}",
                    class_label(app, f.finding.class),
                    row_text(&f.finding.rule_ref),
                    row_text(&f.finding.text)
                ),
            )
        }
        Item::Proposal(p) => {
            let mut rest = format!(
                "{} · {}",
                kind_label(app, p.proposal.kind),
                match p.proposal.destination {
                    crate::orch::mon_model::Destination::Repo => "D1",
                    crate::orch::mon_model::Destination::Override => "D2",
                }
            );
            if p.proposal.safety {
                rest += &format!(" · {}!", app.t("orch_monitor.safety_flag"));
            }
            // AC-M1: a proposal `in PR` names its commit on the run's branch. It goes before the
            // target path, whose length has no bound, so a narrow panel cuts the path first.
            if p.state == ProposalState::InPr
                && let Some((_, c)) = app.ai.mon_watch.file().pr.holding(&p.proposal.id)
            {
                rest += &format!(" · {}", short(&c.commit));
            }
            if let Some(t) = p.proposal.targets.first() {
                rest += &format!(" · {}", row_text(t));
                if p.proposal.targets.len() > 1 {
                    rest += &format!(" +{}", p.proposal.targets.len() - 1);
                }
            }
            (
                item_id(it),
                proposal_state(app, p.state).to_string(),
                proposal_style(p.state, theme),
                rest,
            )
        }
        Item::Override(e) => (
            item_id(it),
            app.t("orch_monitor.o_kept").to_string(),
            theme.ok,
            override_rest(e),
        ),
        Item::Dropped(d) => (
            item_id(it),
            app.t("orch_monitor.o_dropped").to_string(),
            theme.warning,
            format!(
                "{} · {}",
                app.tf("orch_monitor.o_why", &[("reason", &d.reason.text())]),
                row_text(&d.heading)
            ),
        ),
    };
    const STATE_W: usize = 13;
    let mut x = area.x + 1;
    let end = area.x + area.width;
    let mut cell = |text: &str, width: usize, style: Style, x: &mut u16| {
        let room = usize::from(end.saturating_sub(*x));
        if room == 0 {
            return;
        }
        let cut = truncate(text, width.min(room));
        put(buf, *x, y, &cut, room, style);
        *x += (width + 1) as u16;
    };
    cell(
        &id,
        id_w,
        pick(theme.text.add_modifier(Modifier::BOLD)),
        &mut x,
    );
    cell(&state, STATE_W, pick(state_style), &mut x);
    let room = usize::from(end.saturating_sub(x));
    if room > 0 {
        put(buf, x, y, &truncate(&rest, room), room, pick(theme.text));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_detail(
    buf: &mut Buffer,
    area: Rect,
    y0: u16,
    room: usize,
    app: &App,
    tab: &MonitorTab,
    file: &MonitorFile,
    item: Item<'_>,
    theme: &Theme,
) {
    let w = usize::from(area.width).saturating_sub(2);
    let lines = match item {
        Item::Finding(f) => finding_lines(app, f),
        Item::Proposal(p) => proposal_lines(app, file, p),
        Item::Override(e) => override_lines(app, e),
        Item::Dropped(d) => dropped_lines(app, d),
    };
    // Visual lines: sanitized, then wrapped or cut to the width. The safety band is pinned above
    // the scrolling body so it is on screen at every scroll position.
    let mut pinned: Vec<(String, Look)> = Vec::new();
    let mut visual: Vec<(String, Look)> = Vec::new();
    for l in &lines {
        let text = sanitize(&l.text);
        let into = if l.look == Look::Band {
            &mut pinned
        } else {
            &mut visual
        };
        if l.wrap {
            let mut rows = wrap(&text, w);
            if !l.tail.is_empty() {
                // The mark stays on the last row, or on a row of its own when that is full.
                match rows.last_mut() {
                    Some(last) if last.chars().count() + l.tail.chars().count() <= w => {
                        last.push_str(&l.tail);
                    }
                    _ => rows.push(truncate(l.tail.trim_start(), w)),
                }
            }
            into.extend(rows.into_iter().map(|t| (t, l.look)));
        } else {
            let room = w.saturating_sub(l.tail.chars().count());
            into.push((format!("{}{}", truncate(&text, room), l.tail), l.look));
        }
    }
    // At least one row stays for the body.
    pinned.truncate(room.saturating_sub(1));
    let room = room - pinned.len();
    tab.page.set(room);
    tab.detail_len.set(visual.len());
    let max = visual.len().saturating_sub(room);
    let from = tab.detail_scroll.get().min(max);
    tab.detail_scroll.set(from);
    let rows = pinned
        .iter()
        .chain(visual.iter().skip(from).take(room))
        .enumerate();
    for (n, (text, look)) in rows {
        let y = y0 + n as u16;
        let style = style_of(*look, theme);
        if matches!(look, Look::Band | Look::Marked) {
            put(
                buf,
                area.x,
                y,
                &" ".repeat(usize::from(area.width)),
                usize::from(area.width),
                style,
            );
        }
        put(buf, area.x + 1, y, text, w, style);
    }
}
