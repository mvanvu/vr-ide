//! Run report (R1, spec item 13, AC-T15, USER-13): when a team board is all done, vr-ide code
//! writes `.ai-dev-team/workspace/run-report.md` with every row and its state, what is left,
//! each account's recorded usage and every account switch with its time, from, to and reason.
//! No model is asked anything: the report is built from vr-ide's own records only.
//!
//! - **Sources.** The main board of the workspace folder, read through the board store as a
//!   viewer (`Access::ReadOnly`: its markdown, plus the runtime fields vr-ide keeps in its JSON
//!   when it orchestrated: verdicts and merges), and the run log of vr-ide's own state folder
//!   ([`super::run_log`]). Nothing of an account's folder or another program's store is read.
//! - **This run only (D154).** The log is one per machine, so the report keeps the events from
//!   the latest [`Event::Run`] vr-ide logged when `/team` started in this folder; without one,
//!   from the first task start on the board; without that, every event, and it says so. It
//!   always says how far back the log goes, so a start the size cap rotated out shows.
//! - **Trigger.** [`tick`] looks at the main board of each local workspace folder at most once
//!   per [`POLL`] (two `stat`s); when its files changed and every row is finished
//!   ([`all_done`]), and the report is missing or older than the board, the report is written.
//!   A notice names it only when the board has just become all done (or was found so at the
//!   first look: finished while vr-ide was closed); a later change of a finished board rewrites
//!   it quietly. `/team report` and "Team: Run Report" ([`command`]) rebuild it on demand and
//!   open it in a tab.
//! - **No local paths in the report.** It is a file in the repository; why the log could not be
//!   read (which may name the user's folders) goes into a notice only.
//! - **Local only.** A remote window does nothing here; the place table refuses the command
//!   there (`team.report`, and `/team` as a whole).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::App;
use crate::i18n::{self, Lang};
use crate::orch::board::{Board, Row, Status};
use crate::orch::board_md::escape_cell;
use crate::orch::merge::PHASE_MERGED;
use crate::orch::store::{self, Access, BoardStore, MAIN_FEATURE};

use super::limits::Zone;
use super::run_log::{self, Event, Log, Reason};
use super::usage;

/// The report's file name under `.ai-dev-team/workspace/`.
pub const REPORT: &str = "run-report.md";
/// Least time between two looks at the boards.
pub const POLL: Duration = Duration::from_secs(5);

/// Stamps of the two board files (markdown, runtime JSON).
type Stamp = [Option<(u64, i64, i64)>; 2];

/// The trigger's state in a window.
#[derive(Debug, Default)]
pub struct Watch {
    polled: Option<Instant>,
    /// The board files' stamps per workspace folder at the last look.
    seen: BTreeMap<PathBuf, Stamp>,
    /// Whether the board of each workspace folder was all done at the last look.
    done: BTreeMap<PathBuf, bool>,
    /// A run-log write failed and got its notice (once per window).
    pub(crate) log_warned: bool,
}

/// Every row is finished (done, dropped or split) and at least one is done. A row whose status
/// cannot be read is not finished.
pub fn all_done(board: &Board) -> bool {
    let finished = |r: &Row| {
        matches!(
            r.status_kind(),
            Some(Status::Done | Status::Dropped | Status::Split)
        )
    };
    board.rows.iter().all(finished)
        && board
            .rows
            .iter()
            .any(|r| r.status_kind() == Some(Status::Done))
}

/// `2026-12-01 07:56` in `zone` (with ` UTC` when the zone is not known).
fn when(at: i64, zone: &Zone) -> String {
    let local = at + zone.offset(at);
    let (y, m, d) = usage::civil_from_days(local.div_euclid(86_400));
    let hm = local.rem_euclid(86_400);
    let mut s = format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        hm / 3600,
        hm % 3600 / 60
    );
    if !zone.known {
        s.push_str(" UTC");
    }
    s
}

fn pct(p: Option<f64>) -> String {
    p.map_or_else(|| "—".to_string(), |p| format!("{}%", usage::shown(p)))
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// One account's usage over the log.
#[derive(Debug, Default)]
struct Use {
    samples: usize,
    first: i64,
    last: i64,
    five_last: Option<f64>,
    five_peak: Option<f64>,
    week_last: Option<f64>,
    week_peak: Option<f64>,
}

fn peak(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// What a report is built from.
pub struct Input<'a> {
    /// The main board, or why there is none.
    pub board: Result<&'a Board, String>,
    /// The run log; `None` when it could not be read (why goes into a notice, never into the
    /// report: it may name the user's folders).
    pub log: Option<&'a Log>,
    /// The workspace folder's key ([`crate::orch::mon_store::repo_key`]), which its
    /// [`Event::Run`]s carry.
    pub repo: Option<&'a str>,
    /// Prompts refused in the away period under way.
    pub refused: u32,
    /// When the report is built.
    pub now: i64,
}

/// From when the report takes the log's events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    /// The latest team start of this folder.
    Run(i64),
    /// No team start of it is in the log: the first task start on the board.
    Board(i64),
    /// No start time is known: every event.
    All,
}

fn since(log: &Log, repo: Option<&str>, board: Option<&Board>) -> Since {
    let run = repo.and_then(|key| {
        log.events
            .iter()
            .filter_map(|e| match e {
                Event::Run { at, repo } if repo == key => Some(*at),
                _ => None,
            })
            .max()
    });
    if let Some(at) = run {
        return Since::Run(at);
    }
    let started = board
        .and_then(|b| b.rows.iter().filter_map(|r| r.runtime.started_at).min())
        .and_then(|t| i64::try_from(t).ok());
    started.map_or(Since::All, Since::Board)
}

/// The report's markdown, in `lang`, times in `zone`.
pub fn build(lang: Lang, input: &Input<'_>, zone: &Zone) -> String {
    let mut out = String::new();
    let board = input.board.as_ref().map(|b| *b).map_err(String::as_str);
    let _ = writeln!(out, "# {}\n", i18n::t(lang, "run_report.title"));
    let _ = writeln!(
        out,
        "{}\n",
        i18n::tf(
            lang,
            "run_report.generated",
            &[("when", &when(input.now, zone))]
        )
    );
    let events: Option<Vec<&Event>> = input.log.map(|log| {
        let from = since(log, input.repo, board.ok());
        let scope = match from {
            Since::Run(at) => i18n::tf(lang, "run_report.scope_run", &[("when", &when(at, zone))]),
            Since::Board(at) => {
                i18n::tf(lang, "run_report.scope_board", &[("when", &when(at, zone))])
            }
            Since::All => i18n::t(lang, "run_report.scope_all").to_string(),
        };
        let held = match log.events.iter().map(Event::at).min() {
            Some(at) => i18n::tf(lang, "run_report.log_from", &[("when", &when(at, zone))]),
            None => i18n::t(lang, "run_report.log_empty").to_string(),
        };
        let _ = writeln!(out, "{scope} {held}\n");
        log.events
            .iter()
            .filter(|e| match from {
                Since::Run(t) | Since::Board(t) => e.at() >= t,
                Since::All => true,
            })
            .collect()
    });
    tasks(&mut out, lang, board, zone);
    waiting(&mut out, lang, board.ok(), input.refused);
    let (Some(log), Some(events)) = (input.log, events) else {
        let _ = writeln!(
            out,
            "## {}\n\n{}\n",
            i18n::t(lang, "run_report.usage_title"),
            i18n::t(lang, "run_report.log_unreadable")
        );
        return out;
    };
    usage_table(&mut out, lang, &events, zone);
    switches(&mut out, lang, &events, zone);
    if log.skipped > 0 {
        let _ = writeln!(
            out,
            "{}\n",
            i18n::tf(lang, "run_report.log_skipped", &[("n", &log.skipped)])
        );
    }
    out
}

/// What waits for the user: the prompts refused while away and the blocked rows.
fn waiting(out: &mut String, lang: Lang, board: Option<&Board>, refused: u32) {
    let _ = writeln!(out, "## {}\n", i18n::t(lang, "run_report.waiting_title"));
    let mut any = false;
    if refused > 0 {
        let _ = writeln!(
            out,
            "- {}",
            i18n::tf(lang, "run_report.waiting_refused", &[("n", &refused)])
        );
        any = true;
    }
    for r in board.iter().flat_map(|b| &b.rows) {
        if r.status_kind() == Some(Status::Blocked) {
            let _ = writeln!(
                out,
                "- {} — {} — {}",
                escape_cell(&r.id),
                escape_cell(&r.task),
                escape_cell(&r.status)
            );
            any = true;
        }
    }
    if any {
        out.push('\n');
    } else {
        let _ = writeln!(out, "{}\n", i18n::t(lang, "run_report.waiting_none"));
    }
}

fn tasks(out: &mut String, lang: Lang, board: Result<&Board, &str>, zone: &Zone) {
    let board = match board {
        Ok(b) => b,
        Err(e) => {
            let e = escape_cell(e);
            let _ = writeln!(
                out,
                "## {}\n\n{}\n",
                i18n::t(lang, "run_report.tasks_title"),
                i18n::tf(lang, "run_report.no_board", &[("error", &e)])
            );
            return;
        }
    };
    let left: Vec<&Row> = board
        .rows
        .iter()
        .filter(|r| {
            !matches!(
                r.status_kind(),
                Some(Status::Done | Status::Dropped | Status::Split)
            )
        })
        .collect();
    let done = board
        .rows
        .iter()
        .filter(|r| r.status_kind() == Some(Status::Done))
        .count();
    let _ = writeln!(
        out,
        "## {}\n\n{}\n",
        i18n::t(lang, "run_report.tasks_title"),
        i18n::tf(
            lang,
            "run_report.tasks_count",
            &[
                ("total", &board.rows.len()),
                ("done", &done),
                ("left", &left.len())
            ]
        )
    );
    let head = [
        i18n::t(lang, "run_report.col_id"),
        i18n::t(lang, "run_report.col_task"),
        i18n::t(lang, "run_report.col_status"),
        i18n::t(lang, "run_report.col_rounds"),
        i18n::t(lang, "run_report.col_review"),
        i18n::t(lang, "run_report.col_qc"),
        i18n::t(lang, "run_report.col_merge"),
        i18n::t(lang, "run_report.col_started"),
        i18n::t(lang, "run_report.col_finished"),
    ];
    table_head(out, &head);
    let at = |t: Option<u64>| {
        t.and_then(|t| i64::try_from(t).ok())
            .map_or_else(String::new, |t| when(t, zone))
    };
    for r in &board.rows {
        let rt = &r.runtime;
        let verdict = |v: &Option<crate::orch::board::Verdict>| {
            v.as_ref().map_or_else(String::new, |v| v.verdict.clone())
        };
        let merged = rt.merge.as_ref().filter(|m| m.phase == PHASE_MERGED);
        let merge = match (&rt.merge, &rt.commit) {
            (Some(m), _) if m.phase == PHASE_MERGED => {
                format!(
                    "{} {}",
                    m.phase,
                    short(m.gated.as_deref().unwrap_or(&m.tip))
                )
            }
            (Some(m), _) => m.phase.clone(),
            (None, Some(c)) => short(c).to_string(),
            (None, None) => String::new(),
        };
        table_row(
            out,
            &[
                r.id.clone(),
                r.task.clone(),
                r.status.clone(),
                r.rounds.to_string(),
                verdict(&rt.review),
                verdict(&rt.qc),
                merge,
                at(rt.started_at),
                // A row is done for vr-ide when its gated merge landed.
                at(merged.map(|m| m.at)),
            ],
        );
    }
    let _ = writeln!(out, "\n## {}\n", i18n::t(lang, "run_report.left_title"));
    if left.is_empty() {
        let _ = writeln!(out, "{}\n", i18n::t(lang, "run_report.left_none"));
    } else {
        for r in left {
            let _ = writeln!(
                out,
                "- {} — {} — {}",
                escape_cell(&r.id),
                escape_cell(&r.task),
                escape_cell(&r.status)
            );
        }
        out.push('\n');
    }
}

fn usage_table(out: &mut String, lang: Lang, events: &[&Event], zone: &Zone) {
    let _ = writeln!(out, "## {}\n", i18n::t(lang, "run_report.usage_title"));
    let mut by: BTreeMap<String, Use> = BTreeMap::new();
    for ev in events {
        let Event::Usage {
            at,
            tool,
            account,
            five_hour,
            seven_day,
        } = ev
        else {
            continue;
        };
        let u = by
            .entry(usage::account_name(tool, account.as_deref()))
            .or_insert_with(|| Use {
                first: *at,
                ..Default::default()
            });
        u.samples += 1;
        u.first = u.first.min(*at);
        u.last = u.last.max(*at);
        u.five_last = five_hour.or(u.five_last);
        u.week_last = seven_day.or(u.week_last);
        u.five_peak = peak(u.five_peak, *five_hour);
        u.week_peak = peak(u.week_peak, *seven_day);
    }
    if by.is_empty() {
        let _ = writeln!(out, "{}\n", i18n::t(lang, "run_report.usage_none"));
        return;
    }
    let head = [
        i18n::t(lang, "run_report.col_account"),
        i18n::t(lang, "run_report.col_samples"),
        i18n::t(lang, "run_report.col_five_last"),
        i18n::t(lang, "run_report.col_five_peak"),
        i18n::t(lang, "run_report.col_week_last"),
        i18n::t(lang, "run_report.col_week_peak"),
        i18n::t(lang, "run_report.col_first"),
        i18n::t(lang, "run_report.col_last"),
    ];
    table_head(out, &head);
    for (who, u) in &by {
        table_row(
            out,
            &[
                who.clone(),
                u.samples.to_string(),
                pct(u.five_last),
                pct(u.five_peak),
                pct(u.week_last),
                pct(u.week_peak),
                when(u.first, zone),
                when(u.last, zone),
            ],
        );
    }
    out.push('\n');
}

fn switches(out: &mut String, lang: Lang, events: &[&Event], zone: &Zone) {
    let _ = writeln!(out, "## {}\n", i18n::t(lang, "run_report.switch_title"));
    let mut any = false;
    for ev in events {
        let Event::Switch {
            at,
            tool,
            from,
            to,
            reason,
            team,
            away,
            limited_until,
            from_five_hour,
            from_seven_day,
        } = ev
        else {
            continue;
        };
        if !any {
            let head = [
                i18n::t(lang, "run_report.col_time"),
                i18n::t(lang, "run_report.col_from"),
                i18n::t(lang, "run_report.col_to"),
                i18n::t(lang, "run_report.col_reason"),
                i18n::t(lang, "run_report.col_from_usage"),
            ];
            table_head(out, &head);
            any = true;
        }
        let mut why = match reason {
            Reason::Limit => match limited_until {
                Some(t) => i18n::tf(
                    lang,
                    "run_report.reason_limit_until",
                    &[("until", &when(*t, zone))],
                ),
                None => i18n::t(lang, "run_report.reason_limit").to_string(),
            },
            Reason::User => i18n::t(lang, "run_report.reason_user").to_string(),
        };
        if *team {
            let _ = write!(why, " ({})", i18n::t(lang, "run_report.team_workers"));
        }
        if *away {
            let _ = write!(why, " ({})", i18n::t(lang, "run_report.while_away"));
        }
        let from_use = if from_five_hour.is_some() || from_seven_day.is_some() {
            i18n::tf(
                lang,
                "run_report.from_usage",
                &[
                    ("five", &pct(*from_five_hour)),
                    ("week", &pct(*from_seven_day)),
                ],
            )
        } else {
            String::new()
        };
        table_row(
            out,
            &[
                when(*at, zone),
                usage::account_name(tool, from.as_deref()),
                usage::account_name(tool, to.as_deref()),
                why,
                from_use,
            ],
        );
    }
    if any {
        out.push('\n');
    } else {
        let _ = writeln!(out, "{}\n", i18n::t(lang, "run_report.switch_none"));
    }
}

fn table_head(out: &mut String, head: &[&str]) {
    let cells: Vec<String> = head.iter().map(|h| escape_cell(h)).collect();
    let _ = writeln!(out, "| {} |", cells.join(" | "));
    let _ = writeln!(out, "|{}", "---|".repeat(head.len()));
}

fn table_row(out: &mut String, cells: &[String]) {
    let cells: Vec<String> = cells.iter().map(|c| escape_cell(c)).collect();
    let _ = writeln!(out, "| {} |", cells.join(" | "));
}

/// The main board of `repo` through the store as a viewer, or why there is none.
fn read_board(repo: &Path) -> Result<Board, String> {
    // place: local-only (callers pass a local folder; the store is the orchestrator's)
    let s = BoardStore::open(repo, MAIN_FEATURE, Access::ReadOnly).map_err(|e| e.to_string())?;
    s.board()
        .cloned()
        .ok_or_else(|| "no task board".to_string())
}

/// A report written.
#[derive(Debug)]
pub struct Written {
    pub path: PathBuf,
    /// Why the run log could not be read (for a notice; the report only says that it could not).
    pub log_error: Option<String>,
}

/// Builds the report of `repo` from its board and the run log of `state` and writes it.
/// `refused`: prompts refused in the away period under way.
pub fn write(
    repo: &Path,
    state: Option<&Path>,
    lang: Lang,
    refused: u32,
    now: i64,
    zone: &Zone,
) -> Result<Written, String> {
    let board = read_board(repo);
    let log = match state {
        Some(state) => run_log::read(state),
        None => Ok(Log::default()),
    };
    let key = crate::orch::mon_store::repo_key(repo).ok();
    let text = build(
        lang,
        &Input {
            board: board.as_ref().map_err(Clone::clone),
            log: log.as_ref().ok(),
            repo: key.as_deref(),
            refused,
            now,
        },
        zone,
    );
    store::write_team_file(repo, REPORT, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Written {
        path: repo
            .join(store::TEAM_DIR)
            .join(store::WORKSPACE_DIR)
            .join(REPORT),
        log_error: log.err(),
    })
}

/// Prompts refused in the away period under way (none while away mode is off: turning it off
/// already said how many were refused).
fn refused_now(app: &mut App) -> u32 {
    if super::away::is_on(app) {
        app.away.denied
    } else {
        0
    }
}

/// The local workspace folders, the start folder first, each once.
fn local_repos(app: &App) -> Vec<PathBuf> {
    let mut out = vec![super::start_folder(app)];
    for r in app.workspace.roots() {
        if let Some(p) = r.local() {
            let p = p.as_path().to_path_buf();
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The board stamp of `repo`: its markdown and JSON main board files.
fn board_stamp(repo: &Path) -> Stamp {
    let (json, md) = store::board_names(MAIN_FEATURE).unwrap_or_default();
    [
        store::team_file_stamp(repo, &md),
        store::team_file_stamp(repo, &json),
    ]
}

/// Whether this window reports its local folders: not while an SSH place is active, nor in an
/// SSH-only window (no local folder, no LOCAL session).
fn reports_here(app: &App) -> bool {
    app.active_place().is_local()
        && (super::uses_local_state(app)
            || app.workspace.roots().iter().any(|r| r.local().is_some()))
}

/// `/team report` and "Team: Run Report": rebuilds the report of the workspace folder that has
/// a team board (the start folder first) and opens it in a tab.
pub fn command(app: &mut App) -> Result<(), String> {
    if !reports_here(app) {
        return Ok(());
    }
    let repo = local_repos(app)
        .into_iter()
        .find(|r| board_stamp(r).iter().any(Option::is_some))
        .ok_or_else(|| app.t("run_report.no_team_board").to_string())?;
    let state = app.ai.state_dir.clone();
    let refused = refused_now(app);
    let w = write(
        &repo,
        state.as_deref(),
        app.lang(),
        refused,
        usage::now_secs(),
        Zone::local(),
    )
    .map_err(|e| app.tf("run_report.write_failed", &[("error", &e)]))?;
    app.open_path(&w.path).map_err(|e| e.to_string())?;
    app.info(app.tf("run_report.written", &[("path", &w.path.display())]));
    if let Some(e) = w.log_error {
        app.warn(app.tf("run_report.log_read_failed", &[("error", &e)]));
    }
    app.dirty = true;
    Ok(())
}

/// The UI tick: at most once per [`POLL`], each local workspace folder whose main board changed
/// and is all done gets its report when it has none newer than the board; the notice comes only
/// when the board has just become all done. True when a notice was added.
pub fn tick(app: &mut App, now: Instant) -> bool {
    if !reports_here(app) {
        return false;
    }
    let w = &mut app.ai.run_report;
    if w.polled
        .is_some_and(|t| now.saturating_duration_since(t) < POLL)
    {
        return false;
    }
    w.polled = Some(now);
    let mut changed = false;
    for repo in local_repos(app) {
        let stamp = board_stamp(&repo);
        if stamp.iter().all(Option::is_none) {
            continue;
        }
        if app.ai.run_report.seen.get(&repo) == Some(&stamp) {
            continue;
        }
        app.ai.run_report.seen.insert(repo.clone(), stamp);
        let done = read_board(&repo).is_ok_and(|b| all_done(&b));
        let was = app.ai.run_report.done.insert(repo.clone(), done);
        if !done {
            continue;
        }
        let newest = stamp.iter().flatten().map(|s| (s.1, s.2)).max();
        let report = store::team_file_stamp(&repo, REPORT).map(|s| (s.1, s.2));
        if report.is_some() && report >= newest {
            continue;
        }
        // A finished board changed again (a runtime field, the leader's last edit): the report
        // follows it without another notice.
        let became = was != Some(true);
        let state = app.ai.state_dir.clone();
        let refused = refused_now(app);
        let mut texts = Vec::new();
        match write(
            &repo,
            state.as_deref(),
            app.lang(),
            refused,
            usage::now_secs(),
            Zone::local(),
        ) {
            Ok(w) if became => {
                texts.push(app.tf("run_report.done_written", &[("path", &w.path.display())]));
                if let Some(e) = w.log_error {
                    texts.push(app.tf("run_report.log_read_failed", &[("error", &e)]));
                }
            }
            Ok(_) => {}
            Err(e) => texts.push(app.tf("run_report.write_failed", &[("error", &e)])),
        }
        for text in texts {
            // Not an info notice: the user may be away, and it must still be there after.
            app.warn(text);
            changed = true;
        }
    }
    changed
}

/// Appends `ev` to the run log of this window's state folder; a failure is said once.
pub(crate) fn record(app: &mut App, ev: &Event) {
    let Some(state) = app.ai.state_dir.clone() else {
        return;
    };
    if let Err(e) = run_log::append(&state, ev)
        && !app.ai.run_report.log_warned
    {
        app.ai.run_report.log_warned = true;
        app.warn(app.tf("run_report.log_failed", &[("error", &e)]));
    }
}

/// Logs that vr-ide started a team for the local folder `root` (D154): the run report of that
/// folder covers the events from here on.
pub(crate) fn record_run(app: &mut App, root: &Path) {
    // place: local-only (`/team` is refused in a remote window and while an SSH place is active)
    let Ok(repo) = crate::orch::mon_store::repo_key(root) else {
        return;
    };
    let ev = Event::Run {
        at: usage::now_secs(),
        repo,
    };
    record(app, &ev);
}

#[cfg(test)]
#[path = "run_report_tests.rs"]
mod tests;
