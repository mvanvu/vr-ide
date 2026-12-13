//! DC6 tests: the Disk Cleanup view, its command and its passes (02_plan-cleanup.md §3,
//! AC-C1', AC-C3). Fake categories record what they were asked to clean; the state folder is a
//! tempdir; the clock and machine readings are fakes, so no real tool ever runs. Every test
//! name starts with `cleanup_view`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::app_tests::test_app;
use crate::cleanup::log::Log;
use crate::cleanup::probe::{Battery, Psi};
use crate::cleanup::throttle::Throttle;
use crate::ui::dialog::Outcome as Answer;

const ROOT: &str = "/home/user/DEV/shop";

// ---- fakes ------------------------------------------------------------------------------------

/// Time that moves only when someone sleeps.
struct FakeClock {
    base: Instant,
    off: Mutex<Duration>,
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.base + *self.off.lock().unwrap()
    }
    fn sleep(&self, d: Duration) {
        *self.off.lock().unwrap() += d;
        // Lets the UI thread of a test see the pass between its steps.
        std::thread::yield_now();
    }
}

/// A quiet machine.
struct QuietProbes;

impl Probes for QuietProbes {
    fn free_bytes(&self, _: &Path) -> Option<u64> {
        Some(100 << 30)
    }
    fn load1(&self) -> Option<f32> {
        Some(0.1)
    }
    fn cores(&self) -> usize {
        8
    }
    fn psi(&self) -> Psi {
        Psi {
            io: Some(1.0),
            cpu: Some(2.0),
        }
    }
    fn battery(&self) -> Option<Battery> {
        None
    }
}

/// A quiet machine whose commit after a removal takes `hang` (a `syncfs` behind much dirty
/// data); Stop ends it early only when `stop_ends_it`, as the real commit's wait does.
struct SlowCommit {
    hang: Duration,
    stop_ends_it: bool,
    commits: AtomicUsize,
    committing: AtomicBool,
}

impl Probes for SlowCommit {
    fn free_bytes(&self, path: &Path) -> Option<u64> {
        QuietProbes.free_bytes(path)
    }
    fn commit_frees(&self, _: &Path, stop: &AtomicBool) {
        self.commits.fetch_add(1, Ordering::SeqCst);
        self.committing.store(true, Ordering::SeqCst);
        let until = Instant::now() + self.hang;
        while Instant::now() < until && !(self.stop_ends_it && stop.load(Ordering::Relaxed)) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn load1(&self) -> Option<f32> {
        QuietProbes.load1()
    }
    fn cores(&self) -> usize {
        QuietProbes.cores()
    }
    fn psi(&self) -> Psi {
        QuietProbes.psi()
    }
    fn battery(&self) -> Option<Battery> {
        QuietProbes.battery()
    }
}

/// A category that lists what it was given and records every clean.
struct FakeCat {
    ids: &'static [&'static str],
    listings: Vec<Listing>,
    cleaned: Mutex<Vec<String>>,
    /// Outcome by item key (default Done).
    outcomes: Vec<(String, Outcome)>,
    /// `clean` waits for Stop and answers Stopped.
    hold: AtomicBool,
    /// `clean` started (for a test that presses Stop meanwhile).
    started: AtomicBool,
    /// `scan` waits for Stop (a scan that is still running when the user leaves).
    hold_scan: AtomicBool,
    /// `scan` started.
    scan_started: AtomicBool,
    /// What [`Category::reading`] reports (None: not measured); a Done clean takes `frees` of
    /// the item's estimate (in percent) off it.
    used: Mutex<Option<u64>>,
    frees: u64,
    /// How often `reading` was called.
    reads: AtomicUsize,
    /// Bytes something else frees on the same daemon or disk during each `clean`, whatever it
    /// answers (another writer).
    drift: u64,
    /// [`Category::costly_reading`].
    costly: bool,
    /// `reading` is free space read the way projects and tool caches read it
    /// ([`cat::free_reading`]: a commit through the probes after the removal).
    disk: AtomicBool,
}

impl FakeCat {
    fn new(ids: &'static [&'static str], listings: Vec<Listing>) -> &'static FakeCat {
        Box::leak(Box::new(FakeCat::build(ids, listings)))
    }

    fn build(ids: &'static [&'static str], listings: Vec<Listing>) -> FakeCat {
        FakeCat {
            ids,
            listings,
            cleaned: Mutex::new(Vec::new()),
            outcomes: Vec::new(),
            hold: AtomicBool::new(false),
            started: AtomicBool::new(false),
            hold_scan: AtomicBool::new(false),
            scan_started: AtomicBool::new(false),
            used: Mutex::new(None),
            frees: 100,
            reads: AtomicUsize::new(0),
            drift: 0,
            costly: false,
            disk: AtomicBool::new(false),
        }
    }

    fn cleaned(&self) -> Vec<String> {
        self.cleaned.lock().unwrap().clone()
    }
}

impl Category for FakeCat {
    fn ids(&self) -> &'static [&'static str] {
        self.ids
    }
    fn scan(&self, cx: &Cx, _: &mut Throttle, log: &mut Log) -> Vec<Listing> {
        log.line(engine::now_secs(), "fake: scan");
        self.scan_started.store(true, Ordering::SeqCst);
        if self.hold_scan.load(Ordering::SeqCst) {
            let until = Instant::now() + Duration::from_secs(10);
            while !cx.ctx.stop.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.listings.clone()
    }
    fn clean(&self, cx: &Cx, item: &Item, _: &mut Throttle, log: &mut Log) -> Outcome {
        log.line(engine::now_secs(), &format!("fake: clean {}", item.key));
        self.started.store(true, Ordering::SeqCst);
        if self.hold.load(Ordering::SeqCst) {
            let until = Instant::now() + Duration::from_secs(10);
            while !cx.ctx.stop.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Outcome::Stopped;
        }
        self.cleaned.lock().unwrap().push(item.key.clone());
        let end = self
            .outcomes
            .iter()
            .find(|(k, _)| *k == item.key)
            .map_or(Outcome::Done, |(_, o)| o.clone());
        if let Some(u) = self.used.lock().unwrap().as_mut() {
            *u = u.saturating_sub(self.drift);
        }
        if end == Outcome::Done
            && let Some(u) = self.used.lock().unwrap().as_mut()
        {
            *u = u.saturating_sub(item.bytes / 100 * self.frees);
        }
        end
    }
    fn reading(&self, cx: &Cx, _: &Item, _: Instant, when: Moment) -> Option<cat::Reading> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.disk.load(Ordering::SeqCst) {
            return cat::free_reading(cx, Path::new("/home/user/DEV"), when);
        }
        self.used
            .lock()
            .unwrap()
            .map(|u| cat::Reading::Used(u, "unix:///run/docker.sock".into()))
    }
    fn costly_reading(&self) -> bool {
        self.costly
    }
}

fn item(category: &'static str, key: &str, label: &str, bytes: u64, selected: bool) -> Item {
    Item {
        category,
        key: key.into(),
        label: label.into(),
        count: 1,
        bytes,
        up_to: false,
        age: None,
        argv: vec![
            OsString::from("/usr/bin/docker"),
            "image".into(),
            "rm".into(),
            key.into(),
        ],
        selected,
        blocked: None,
    }
}

fn listing(id: &'static str, items: Vec<Item>) -> Listing {
    Listing {
        id,
        row: Row::Items(items),
    }
}

const GIB: u64 = 1 << 30;

/// The docker fake: the dangling row (auto, "up to"), one stopped container without a
/// measured size (ask) and two tagged images (ask).
fn docker_fake() -> &'static FakeCat {
    let mut dangling = item("docker_dangling", "dangling", "", 4 * GIB, true);
    dangling.count = 12;
    dangling.up_to = true;
    dangling.argv = [
        "/usr/bin/docker",
        "image",
        "prune",
        "--force",
        "--filter",
        "until=168h",
    ]
    .map(OsString::from)
    .to_vec();
    let mut stopped = item(
        "docker_stopped",
        "3f2a9c1d0b7e",
        "web-old (nginx:1.19)",
        0,
        false,
    );
    stopped.argv = ["/usr/bin/docker", "container", "rm", "3f2a9c1d0b7e"]
        .map(OsString::from)
        .to_vec();
    FakeCat::new(
        &[
            "docker_dangling",
            "docker_build_cache",
            "docker_stopped",
            "docker_tagged",
        ],
        vec![
            listing("docker_dangling", vec![dangling]),
            listing("docker_stopped", vec![stopped]),
            listing(
                "docker_tagged",
                vec![
                    Item {
                        // D218: an age the category knows, shown before the size.
                        age: Some(12 * 86_400 + 300),
                        ..item(
                            "docker_tagged",
                            "sha256:aa11",
                            "redis:6.2",
                            113 << 20,
                            false,
                        )
                    },
                    item(
                        "docker_tagged",
                        "sha256:bb22",
                        "node:18-alpine",
                        176 << 20,
                        false,
                    ),
                ],
            ),
        ],
    )
}

/// The projects fake (D168): one cargo target removed in-process, one blocked.
fn projects_fake() -> &'static FakeCat {
    let mut target = item(
        "cargo_targets",
        "2049:77:/home/user/DEV/api/target",
        "/home/user/DEV/api/target",
        (23 * GIB) / 10,
        true,
    );
    target.argv = Vec::new();
    target.age = Some(30 * 86_400 + 60);
    let mut blocked = item(
        "cargo_targets",
        "2049:78:/home/user/DEV/shop/target",
        "/home/user/DEV/shop/target",
        GIB,
        false,
    );
    blocked.argv = Vec::new();
    blocked.blocked = Some("open in a vr-ide window".into());
    FakeCat::new(
        &["cargo_targets", "node_modules"],
        vec![listing("cargo_targets", vec![target, blocked])],
    )
}

/// The tools fake: one whole-cache wipe (ask).
fn tools_fake() -> &'static FakeCat {
    let mut pip = item(
        "pip_cache",
        "whole",
        "/home/user/.cache/pip (whole cache)",
        812 << 20,
        false,
    );
    pip.argv = ["/usr/bin/pip", "cache", "purge"]
        .map(OsString::from)
        .to_vec();
    FakeCat::new(
        &["pip_cache", "npm_cache"],
        vec![listing("pip_cache", vec![pip])],
    )
}

struct Rig {
    app: App,
    state: tempfile::TempDir,
    docker: &'static FakeCat,
    projects: &'static FakeCat,
    tools: &'static FakeCat,
}

fn seams(cats: Vec<&'static dyn Category>, state: Option<PathBuf>) -> Seams {
    Seams {
        cats,
        env: ToolEnv::from_vars([("PATH", "/nonexistent")]),
        clock: Arc::new(FakeClock {
            base: Instant::now(),
            off: Mutex::new(Duration::ZERO),
        }),
        probes: Arc::new(QuietProbes),
        state,
    }
}

fn rig_with(docker: &'static FakeCat, projects: &'static FakeCat, tools: &'static FakeCat) -> Rig {
    let state = tempfile::tempdir().unwrap();
    let (mut app, _) = test_app(Path::new(ROOT));
    app.cleanup_ui.seams = Some(seams(
        vec![docker, projects, tools],
        Some(state.path().to_path_buf()),
    ));
    Rig {
        app,
        state,
        docker,
        projects,
        tools,
    }
}

fn rig() -> Rig {
    rig_with(docker_fake(), projects_fake(), tools_fake())
}

/// Polls until `done` (at most 10 s).
fn settle(app: &mut App, done: impl Fn(&App) -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        poll(app);
        if done(app) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn phase(app: &App) -> Option<Phase> {
    app.cleanup_ui.view.as_ref().map(|v| v.phase.clone())
}

fn listed(app: &mut App) {
    assert!(app.run_command(OPEN, CmdArgs::None));
    assert!(
        settle(app, |a| phase(a) == Some(Phase::Listed)),
        "scan ended: {:?}",
        phase(app)
    );
}

/// Takes the run lock of `dir` right after a pass let go of it. A child another test forked
/// while that pass held it keeps a copy until its exec, so the lock can stay held a moment; a
/// lock still held after [`crate::session_tests::eventually`]'s wait fails the test.
fn take_run_lock(dir: &Path) -> lock::RunLock {
    let held = std::cell::OnceCell::new();
    assert!(
        crate::session_tests::eventually(|| lock::RunLock::try_take(dir)
            .unwrap()
            .is_some_and(|l| held.set(l).is_ok())),
        "the run lock let go by the last pass is still held"
    );
    held.into_inner().unwrap()
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn view(app: &App) -> &View {
    app.cleanup_ui.view.as_ref().unwrap()
}

/// The list's index of the item with `key`.
fn at(app: &App, key: &str) -> usize {
    view(app).entries().position(|e| e.item.key == key).unwrap()
}

fn checked_keys(app: &App) -> Vec<String> {
    view(app).checked().into_iter().map(|i| i.key).collect()
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn log_text(state: &Path) -> String {
    let dir = state.join(engine::DIR);
    let mut out = String::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if log::is_log_name(&e.file_name().to_string_lossy()) {
            out.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    out
}

/// Moves the cursor to `key` and presses space.
fn check(app: &mut App, key_of: &str) {
    let n = at(app, key_of);
    app.cleanup_ui.view.as_mut().unwrap().cursor = n;
    key(app, KeyCode::Char(' '));
}

/// The confirm dialog's widget and items.
fn dialog(app: &App) -> (&ConfirmDialog, &Vec<Item>) {
    let d = app.dialog.as_ref().expect("a dialog");
    let DialogWidget::Confirm(w) = &d.widget else {
        panic!("not a confirm dialog");
    };
    let DialogAction::CleanupRun(items) = &d.action else {
        panic!("not the cleanup dialog: {:?}", d.action);
    };
    (w, items)
}

fn answer(app: &mut App, outcome: Answer) {
    let d = app.dialog.take().unwrap();
    crate::commands::dialog::answer(app, d, outcome);
}

// ---- AC-C3: what the list shows -----------------------------------------------------------

/// AC-C3, D128/D129: `auto` items start checked, `ask` items unchecked, both with their size;
/// a blocked row (D168) never becomes checked; `a` toggles only a category's checkable items.
#[test]
fn cleanup_view_lists_auto_checked_ask_unchecked_and_blocked_rows_never_check() {
    let mut r = rig();
    listed(&mut r.app);
    let v = view(&r.app);
    let ids: Vec<&str> = v.groups.iter().map(|g| g.id).collect();
    assert_eq!(
        ids,
        [
            "docker_dangling",
            "docker_stopped",
            "docker_tagged",
            "cargo_targets",
            "pip_cache"
        ]
    );
    assert_eq!(
        checked_keys(&r.app),
        ["dangling", "2049:77:/home/user/DEV/api/target"],
        "auto rows checked, ask rows not"
    );
    // A blocked row stays unchecked by space, by `a` and by a click.
    let blocked = "2049:78:/home/user/DEV/shop/target";
    check(&mut r.app, blocked);
    assert!(!checked_keys(&r.app).contains(&blocked.to_string()));
    key(&mut r.app, KeyCode::Char('a'));
    assert!(!checked_keys(&r.app).contains(&blocked.to_string()));
    assert!(
        !checked_keys(&r.app).contains(&"2049:77:/home/user/DEV/api/target".to_string()),
        "`a` on an all-checked category unchecks its checkable rows"
    );
    key(&mut r.app, KeyCode::Char('a'));
    assert!(checked_keys(&r.app).contains(&"2049:77:/home/user/DEV/api/target".to_string()));
    // An ask row checks and unchecks with space.
    check(&mut r.app, "sha256:aa11");
    assert!(checked_keys(&r.app).contains(&"sha256:aa11".to_string()));
    check(&mut r.app, "sha256:aa11");
    assert!(!checked_keys(&r.app).contains(&"sha256:aa11".to_string()));
    // The scan logged; nothing was cleaned.
    assert!(log_text(r.state.path()).contains("view: scan starts"));
    assert!(r.docker.cleaned().is_empty() && r.projects.cleaned().is_empty());
}

/// AC-C3: an `off` category never appears, even when a category lists it; a hidden category
/// (Unavailable) and an empty one get no rows; one cut by the box reads "not measured".
#[test]
fn cleanup_view_never_shows_an_off_category_or_a_hidden_one() {
    let docker = FakeCat::new(
        &[
            "docker_dangling",
            "docker_build_cache",
            "docker_stopped",
            "docker_tagged",
        ],
        vec![
            listing(
                "docker_tagged",
                vec![item(
                    "docker_tagged",
                    "sha256:cc33",
                    "postgres:15",
                    GIB,
                    false,
                )],
            ),
            Listing {
                id: "docker_stopped",
                row: Row::Unavailable("docker is not installed".into()),
            },
            listing("docker_dangling", Vec::new()),
            Listing {
                id: "docker_build_cache",
                row: Row::NotMeasured,
            },
        ],
    );
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    r.app.settings.cleanup.docker_tagged = vr_config::CleanupMode::Off;
    listed(&mut r.app);
    let v = view(&r.app);
    let ids: Vec<&str> = v.groups.iter().map(|g| g.id).collect();
    assert!(!ids.contains(&"docker_tagged"), "{ids:?}");
    assert!(!ids.contains(&"docker_stopped") && !ids.contains(&"docker_dangling"));
    let cut = v
        .groups
        .iter()
        .find(|g| g.id == "docker_build_cache")
        .unwrap();
    assert!(cut.not_measured && cut.entries.is_empty());
    let screen = text(&mut r.app, 120, 40);
    assert!(!screen.contains("postgres"), "{screen}");
    assert!(
        screen.contains("not measured, press r to scan again"),
        "{screen}"
    );
}

/// D168 and the DC3 note: a project row shows "move aside, then remove <path>", a blocked row
/// its reason, a docker row without a measured size "size unknown", an estimate "up to", every
/// other row its exact argv.
#[test]
fn cleanup_view_row_texts_follow_d168_and_the_size_unknown_note() {
    let lang = Lang::En;
    let p = &projects_fake().listings[0];
    let Row::Items(items) = &p.row else {
        unreachable!()
    };
    assert_eq!(
        action_text(lang, &items[0]),
        "move aside, then remove /home/user/DEV/api/target"
    );
    assert_eq!(
        action_text(lang, &items[1]),
        "blocked: open in a vr-ide window"
    );
    let d = docker_fake();
    let Row::Items(dangling) = &d.listings[0].row else {
        unreachable!()
    };
    let Row::Items(stopped) = &d.listings[1].row else {
        unreachable!()
    };
    assert_eq!(size_text(lang, &dangling[0]), "up to 4.0 GiB");
    assert_eq!(
        action_text(lang, &dangling[0]),
        "/usr/bin/docker image prune --force --filter until=168h"
    );
    assert_eq!(item_label(lang, &dangling[0]), "12 items");
    assert_eq!(size_text(lang, &stopped[0]), "size unknown");
    assert_eq!(size_text(Lang::Vi, &stopped[0]), "chưa rõ dung lượng");
    assert_eq!(short_action(lang, &dangling[0]), "docker image prune");
    let p = projects_fake();
    let Row::Items(targets) = &p.listings[0].row else {
        unreachable!()
    };
    assert_eq!(short_action(lang, &targets[0]), "move aside");
    assert_eq!(short_action(Lang::Vi, &targets[0]), "dời sang bên");
    assert_eq!(
        action_text(lang, &targets[0]),
        "move aside, then remove /home/user/DEV/api/target"
    );
    // D218: the age column reads hours under two days, then days; none when unknown.
    let mut aged = stopped[0].clone();
    assert_eq!(
        age_text(lang, &aged),
        None,
        "the fixture's container has no age"
    );
    for (secs, want) in [
        (59 * 60, "< 1 h old"),
        (5 * 3_600 + 59, "5 h old"),
        (47 * 3_600, "47 h old"),
        (12 * 86_400 + 7, "12 d old"),
    ] {
        aged.age = Some(secs);
        assert_eq!(age_text(lang, &aged).as_deref(), Some(want), "{secs} s");
    }
    assert_eq!(age_text(Lang::Vi, &aged).as_deref(), Some("12 ngày trước"));
    // A hostile label cannot draw control characters.
    let mut hostile = stopped[0].clone();
    hostile.argv.push(OsString::from("x\u{1b}[2J"));
    assert!(!action_text(lang, &hostile).contains('\u{1b}'));
}

// ---- AC-C1': nothing without the confirm ----------------------------------------------------

/// AC-C1', D129: Enter opens the confirm dialog (Cancel first) and removes nothing; Cancel and
/// Esc remove nothing; Remove runs exactly the dialog's items, each through its category, the
/// plan line logged before the category's own lines; one summary notice.
#[test]
fn cleanup_view_removes_nothing_without_the_confirm_and_exactly_the_dialogs_items_after() {
    let mut r = rig();
    listed(&mut r.app);
    check(&mut r.app, "sha256:bb22");
    key(&mut r.app, KeyCode::Enter);
    {
        let (w, items) = dialog(&r.app);
        assert_eq!(w.selected, 1, "Cancel first");
        assert_eq!(w.buttons, ["Remove", "Cancel"]);
        let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "dangling",
                "sha256:bb22",
                "2049:77:/home/user/DEV/api/target"
            ]
        );
    }
    // Enter on the default button cancels.
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
    assert_eq!(phase(&r.app), Some(Phase::Listed));
    // Esc cancels too.
    key(&mut r.app, KeyCode::Enter);
    key(&mut r.app, KeyCode::Esc);
    assert!(r.app.dialog.is_none());
    std::thread::sleep(Duration::from_millis(50));
    poll(&mut r.app);
    assert!(r.docker.cleaned().is_empty() && r.projects.cleaned().is_empty());
    assert!(r.tools.cleaned().is_empty());
    // Remove.
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert_eq!(phase(&r.app), Some(Phase::Running));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert_eq!(r.docker.cleaned(), ["dangling", "sha256:bb22"]);
    assert_eq!(r.projects.cleaned(), ["2049:77:/home/user/DEV/api/target"]);
    assert!(r.tools.cleaned().is_empty(), "unchecked rows stay");
    let log = log_text(r.state.path());
    let plan = log
        .find("view: confirmed 1/3: docker_dangling: dangling")
        .expect(&log);
    let ran = log.find("fake: clean dangling").expect(&log);
    assert!(plan < ran, "the plan line comes first:\n{log}");
    assert!(
        log.contains("/usr/bin/docker image prune --force --filter until=168h"),
        "the exact argv is logged:\n{log}"
    );
    assert!(log.contains("move aside, then remove /home/user/DEV/api/target"));
    let summary: Vec<String> = notices(&r.app)
        .into_iter()
        .filter(|n| n.starts_with("Disk Cleanup: removed"))
        .collect();
    assert_eq!(summary.len(), 1, "{:?}", notices(&r.app));
    assert!(
        summary[0].contains("removed 3 of 3 items"),
        "{}",
        summary[0]
    );
    // Done: nothing can be checked or run until a rescan.
    let v = view(&r.app);
    assert!(v.checked().is_empty());
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
}

/// D129: the dialog names every checked item that was not checked by default (here a tagged
/// image and a whole-cache wipe), with the count and the total; checked defaults are only
/// counted. Many such items: the first ones by name, the rest counted.
#[test]
fn cleanup_view_dialog_names_every_default_unchecked_item_the_user_checked() {
    let mut r = rig();
    listed(&mut r.app);
    check(&mut r.app, "sha256:aa11");
    check(&mut r.app, "whole");
    key(&mut r.app, KeyCode::Enter);
    let (w, items) = dialog(&r.app);
    assert_eq!(items.len(), 4);
    let m = &w.message;
    assert!(m.starts_with("Remove 4 items (up to "), "{m}");
    assert!(m.contains("Not checked by default, checked by you:"), "{m}");
    assert!(
        m.contains("• Docker: unused tagged images: redis:6.2 (113.0 MiB)"),
        "{m}"
    );
    assert!(
        m.contains("• pip cache: /home/user/.cache/pip (whole cache) (812.0 MiB)"),
        "{m}"
    );
    assert!(
        !m.contains("api/target"),
        "a default item is counted, not named: {m}"
    );
    // More than a screen holds: nine default-unchecked items checked by the user.
    let many: Vec<Item> = (0..9)
        .map(|i| {
            item(
                "docker_tagged",
                &format!("sha256:{i:04}"),
                &format!("img{i}:1"),
                1 << 20,
                false,
            )
        })
        .collect();
    let docker = FakeCat::new(
        &[
            "docker_dangling",
            "docker_build_cache",
            "docker_stopped",
            "docker_tagged",
        ],
        vec![listing("docker_tagged", many)],
    );
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    for i in 0..9 {
        check(&mut r.app, &format!("sha256:{i:04}"));
    }
    // The list under the dialog shows its top, so the screen's names below are the dialog's.
    r.app.cleanup_ui.view.as_mut().unwrap().cursor = 0;
    key(&mut r.app, KeyCode::Enter);
    let (w, items) = dialog(&r.app);
    assert_eq!(items.len(), 10);
    // D129 / D218: every one of the nine is named, none is counted away.
    assert_eq!(w.message.matches("\n• ").count(), 9, "{}", w.message);
    for i in 0..9 {
        assert!(
            w.message.contains(&format!(
                "\n• Docker: unused tagged images: img{i}:1 (1.0 MiB)"
            )),
            "img{i} is not named:\n{}",
            w.message
        );
    }
    assert!(!w.message.contains(" more"), "{}", w.message);
    // On a screen too short for the whole message it scrolls: the top first with a cue, the
    // last name after Down, and nothing is cut unseen.
    let top = text(&mut r.app, 80, 14);
    assert!(top.contains("Remove 10 items"), "{top}");
    assert!(top.contains("↑↓ 1–"), "no scroll cue:\n{top}");
    assert!(
        !top.contains("img8:1"),
        "the message fits, the test needs a taller one:\n{top}"
    );
    for _ in 0..20 {
        key(&mut r.app, KeyCode::Down);
    }
    let bottom = text(&mut r.app, 80, 14);
    assert!(
        bottom.contains("img8:1"),
        "the last name is reachable:\n{bottom}"
    );
    assert!(!bottom.contains("Remove 10 items"), "{bottom}");
    assert!(
        bottom.contains("[Remove]") && bottom.contains("[Cancel]"),
        "the buttons stay:\n{bottom}"
    );
    assert!(
        r.app.dialog.is_some(),
        "Down only scrolls, it answers nothing"
    );
}

/// Nothing checked: Enter gives one notice and no dialog.
#[test]
fn cleanup_view_with_nothing_checked_opens_no_dialog() {
    let mut r = rig();
    listed(&mut r.app);
    check(&mut r.app, "dangling");
    check(&mut r.app, "2049:77:/home/user/DEV/api/target");
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
    assert!(notices(&r.app).contains(&"Disk Cleanup: nothing is checked.".to_string()));
}

/// Results per item: a failed item reads failed, the summary warns and counts it.
#[test]
fn cleanup_view_shows_each_result_and_the_summary_counts_failures() {
    let docker = docker_fake();
    let docker: &'static FakeCat = Box::leak(Box::new(FakeCat {
        ids: docker.ids,
        listings: docker.listings.clone(),
        cleaned: Mutex::new(Vec::new()),
        outcomes: vec![(
            "dangling".into(),
            Outcome::Failed("exit 1: daemon not running".into()),
        )],
        hold: AtomicBool::new(false),
        started: AtomicBool::new(false),
        hold_scan: AtomicBool::new(false),
        scan_started: AtomicBool::new(false),
        used: Mutex::new(None),
        frees: 100,
        reads: AtomicUsize::new(0),
        drift: 0,
        costly: false,
        disk: AtomicBool::new(false),
    }));
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    let v = view(&r.app);
    let mark = |k: &str| v.entries().find(|e| e.item.key == k).unwrap().mark.clone();
    assert_eq!(
        mark("dangling"),
        Some(Mark::Ended(Outcome::Failed(
            "exit 1: daemon not running".into()
        )))
    );
    assert_eq!(
        mark("2049:77:/home/user/DEV/api/target"),
        Some(Mark::Ended(Outcome::Done))
    );
    let n = r
        .app
        .notices
        .iter()
        .find(|n| n.text.starts_with("Disk Cleanup: removed"))
        .unwrap();
    assert!(n.text.contains("removed 1 of 2 items"), "{}", n.text);
    assert!(n.text.contains("(1 failed, 0 not run)"), "{}", n.text);
    assert_eq!(n.level, NoticeLevel::Warning);
    let screen = text(&mut r.app, 120, 40);
    assert!(
        screen.contains("failed: exit 1: daemon not running"),
        "{screen}"
    );
}

/// Stop (s) during the run: the running item ends Stopped, the rest are never started.
#[test]
fn cleanup_view_stop_ends_the_run_and_starts_nothing_more() {
    let docker = docker_fake();
    docker.hold.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |_| docker
        .started
        .load(Ordering::SeqCst)));
    // Esc never closes a running view: it stops.
    key(&mut r.app, KeyCode::Esc);
    assert!(r.app.cleanup_ui.view.is_some());
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert!(
        r.projects.cleaned().is_empty(),
        "nothing started after Stop"
    );
    let v = view(&r.app);
    let marks: Vec<Option<Mark>> = v
        .run
        .iter()
        .map(|&(g, e)| v.groups[g].entries[e].mark.clone())
        .collect();
    assert_eq!(
        marks,
        [
            Some(Mark::Ended(Outcome::Stopped)),
            Some(Mark::Ended(Outcome::Stopped))
        ]
    );
    // Done: Esc closes now.
    key(&mut r.app, KeyCode::Esc);
    assert!(r.app.cleanup_ui.view.is_none());
}

/// A confirmed run whose first item holds until Stop, started and running.
fn held_run() -> Rig {
    let docker = docker_fake();
    docker.hold.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |_| docker
        .started
        .load(Ordering::SeqCst)));
    assert_eq!(phase(&r.app), Some(Phase::Running));
    r
}

/// ctrl+q opens the one Quit question (D199); it must name the running cleanup.
fn quit_question_names_the_run(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
    let running = app.t("quit.cleanup_running").to_string();
    let d = app.dialog.as_ref().expect("the quit question");
    assert!(
        matches!(d.action, DialogAction::QuitTerminals),
        "{:?}",
        d.action
    );
    let DialogWidget::Confirm(w) = &d.widget else {
        panic!("not a confirm dialog");
    };
    assert!(w.message.contains(&running), "{}", w.message);
}

/// C-1 (D199, DC6 "a running removal is never left behind unseen"): ctrl+q during a confirmed
/// run asks the one Quit question, which names the run, also while an SSH place hides the
/// view; Cancel leaves the run going. After Quit anyway the exit sequence stops the run and
/// waits for it: the log holds every item's Stopped result and "run ends", and the exit
/// messages say what the run did.
#[test]
fn cleanup_view_quit_during_a_run_names_it_once_and_stops_it_with_its_log() {
    let mut r = held_run();
    quit_question_names_the_run(&mut r.app);
    answer(&mut r.app, Answer::Chosen(1));
    assert!(!r.app.quit);
    assert!(r.app.dialog.is_none());
    assert_eq!(phase(&r.app), Some(Phase::Running), "Cancel stops nothing");

    // An SSH place hides the view: the question still names the run.
    let ssh = r.app.places.test_add("bob@devbox");
    r.app.places.last = ssh;
    assert!(!shown(&r.app));
    quit_question_names_the_run(&mut r.app);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(r.app.quit, "Quit anyway quits");
    assert!(r.app.dialog.is_none(), "one question, never a second");
    assert_eq!(phase(&r.app), Some(Phase::Running));

    r.app.places.last = vr_core::place::PlaceId::LOCAL;
    let recovery = r.state.path().join("recovery");
    let t0 = Instant::now();
    let res = crate::event_loop::exit(Ok(()), &mut r.app, &recovery, &mut || {}, Duration::ZERO);
    assert!(res.is_ok());
    assert!(
        t0.elapsed() < EXIT_WAIT,
        "the stopped run was joined in time"
    );
    assert!(
        r.projects.cleaned().is_empty(),
        "nothing started after Stop"
    );
    let log = log_text(r.state.path());
    for line in [
        "view: result 1/2: Stopped",
        "view: result 2/2: Stopped",
        "view: run ends",
    ] {
        assert!(log.contains(line), "{line:?} in {log}");
    }
    let said = r.app.tf("quit.cleanup_stopped", &[("summary", &"")]);
    assert!(
        r.app
            .exit_messages
            .iter()
            .any(|m| m.starts_with(said.trim_end()) && m.len() > said.trim_end().len()),
        "{:?}",
        r.app.exit_messages
    );
}

/// Puts a [`SlowCommit`] in place of the rig's quiet probes (before the view opens).
fn slow_commit(r: &mut Rig, hang: Duration, stop_ends_it: bool) -> Arc<SlowCommit> {
    let probes = Arc::new(SlowCommit {
        hang,
        stop_ends_it,
        commits: AtomicUsize::new(0),
        committing: AtomicBool::new(false),
    });
    r.app.cleanup_ui.seams.as_mut().unwrap().probes = probes.clone();
    probes
}

/// The dangling row's entry.
fn dangling(app: &App) -> &Entry {
    view(app)
        .entries()
        .find(|e| e.item.key == "dangling")
        .unwrap()
}

/// Review DC re-check: quitting during a removal measured by free space never waits for the
/// file system's commit, even one that would take longer than quit waits: once Stop is set no
/// reading is taken, so the stopped item is not measured and the log gets its result and
/// "run ends" within EXIT_WAIT.
#[test]
fn cleanup_view_quit_during_a_removal_never_waits_for_a_commit() {
    let docker = docker_fake();
    docker.hold.store(true, Ordering::SeqCst);
    docker.disk.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    let probes = slow_commit(&mut r, 2 * EXIT_WAIT, false);
    listed(&mut r.app);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |_| docker
        .started
        .load(Ordering::SeqCst)));
    let t0 = Instant::now();
    shutdown_within(&mut r.app, EXIT_WAIT);
    assert!(t0.elapsed() < EXIT_WAIT, "{:?}", t0.elapsed());
    assert_eq!(
        probes.commits.load(Ordering::SeqCst),
        0,
        "no commit after Stop"
    );
    assert_eq!(
        docker.reads.load(Ordering::SeqCst),
        1,
        "only the reading before the removal"
    );
    let log = log_text(r.state.path());
    for line in [
        "view: result 1/2: Stopped\n",
        "view: result 2/2: Stopped\n",
        "view: run ends",
    ] {
        assert!(log.contains(line), "{line:?} in {log}");
    }
    assert!(!log.contains("(measured)"), "{log}");
    let said = r.app.tf("quit.cleanup_stopped", &[("summary", &"")]);
    assert!(
        r.app
            .exit_messages
            .iter()
            .any(|m| m.starts_with(said.trim_end())),
        "{:?}",
        r.app.exit_messages
    );
    let e = dangling(&r.app);
    assert_eq!(e.mark, Some(Mark::Ended(Outcome::Stopped)));
    assert_eq!(e.freed, None, "a stopped item is not measured");
}

/// Review DC re-check: Stop while the commit after a removal is in flight ends the commit and
/// the run at once; the removed item reads "freed size not measured" (a reading Stop cut is
/// never shown as a size) and the log still gets every result and "run ends".
#[test]
fn cleanup_view_stop_during_a_commit_ends_the_run_at_once_unmeasured() {
    let docker = docker_fake();
    docker.disk.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    let probes = slow_commit(&mut r, Duration::from_secs(30), true);
    listed(&mut r.app);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |_| probes
        .committing
        .load(Ordering::SeqCst)));
    let t0 = Instant::now();
    stop(&mut r.app);
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert!(t0.elapsed() < EXIT_WAIT, "{:?}", t0.elapsed());
    assert_eq!(
        probes.commits.load(Ordering::SeqCst),
        1,
        "the reading after only"
    );
    assert!(
        r.projects.cleaned().is_empty(),
        "nothing started after Stop"
    );
    let e = dangling(&r.app);
    assert_eq!(e.mark, Some(Mark::Ended(Outcome::Done)));
    assert_eq!(e.freed, None);
    let screen = text(&mut r.app, 120, 40);
    assert!(
        screen.contains("removed · freed size not measured"),
        "{screen}"
    );
    let log = log_text(r.state.path());
    for line in [
        "view: result 1/2: Done\n",
        "view: result 2/2: Stopped\n",
        "view: run ends",
    ] {
        assert!(log.contains(line), "{line:?} in {log}");
    }
    assert!(!log.contains("(measured)"), "{log}");
}

/// C-1 (D116): a reload asks nothing, so during a confirmed run it is refused with a warning
/// and the run goes on.
#[test]
fn cleanup_view_reload_during_a_run_is_refused_and_the_run_goes_on() {
    let mut r = held_run();
    r.app.run_command("ide.reload", CmdArgs::None);
    assert!(!r.app.quit);
    assert!(r.app.reload.is_none());
    let want = r.app.t("reload.cleanup_running").to_string();
    assert!(notices(&r.app).contains(&want), "{:?}", notices(&r.app));
    assert_eq!(phase(&r.app), Some(Phase::Running));
    stop(&mut r.app);
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
}

/// SEC-C5: another pass holds the run lock: the scan says so and runs nothing; a run started
/// while it is held removes nothing and warns once.
#[test]
fn cleanup_view_waits_for_another_pass_holding_the_run_lock() {
    let mut r = rig();
    let dir = r.state.path().join(engine::DIR);
    fsx::ensure_state_dir(&dir).unwrap();
    let held = lock::RunLock::try_take(&dir).unwrap().unwrap();
    assert!(r.app.run_command(OPEN, CmdArgs::None));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Busy)));
    let screen = text(&mut r.app, 80, 24);
    assert!(screen.contains("Another cleanup is running"), "{screen}");
    drop(held);
    key(&mut r.app, KeyCode::Char('r'));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    key(&mut r.app, KeyCode::Enter);
    let held = take_run_lock(&dir);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    drop(held);
    assert!(r.docker.cleaned().is_empty() && r.projects.cleaned().is_empty());
    assert!(
        notices(&r.app)
            .iter()
            .any(|n| n.contains("another cleanup is running")),
        "{:?}",
        notices(&r.app)
    );
    assert!(view(&r.app).entries().all(|e| e.mark.is_none()));
}

/// A window without a state folder (tests, no state dir) runs nothing and says why.
#[test]
fn cleanup_view_without_a_state_folder_runs_nothing() {
    let docker = docker_fake();
    let (mut app, _) = test_app(Path::new(ROOT));
    app.cleanup_ui.seams = Some(seams(vec![docker], None));
    assert!(app.run_command(OPEN, CmdArgs::None));
    assert!(matches!(phase(&app), Some(Phase::Failed(_))));
    assert!(!view(&app).busy());
    let screen = text(&mut app, 80, 24);
    assert!(screen.contains("needs vr-ide's state folder"), "{screen}");
}

// ---- entry paths, LocalOnly, keys --------------------------------------------------------------

/// BASE-23 / USER-5: the palette command exists with its title and no default key; the place
/// table marks it LocalOnly.
#[test]
fn cleanup_view_command_is_registered_local_only_and_has_no_default_key() {
    let spec = crate::commands::find(OPEN).unwrap();
    assert_eq!(spec.title, "Disk Cleanup…");
    assert!(!crate::commands::registry::is_pending(OPEN));
    let (app, _) = test_app(Path::new(ROOT));
    assert!(
        app.keymap.keys_for(OPEN).is_empty(),
        "USER-5: no default key"
    );
    assert_eq!(
        crate::place_table::command(OPEN),
        crate::place_table::Where::LocalOnly("Disk Cleanup")
    );
    assert_eq!(
        crate::place::not_available(Lang::Vi, "Disk Cleanup"),
        crate::i18n::tf(
            Lang::Vi,
            "place.not_available",
            &[("feature", &"Dọn ổ đĩa")]
        )
    );
}

/// LocalOnly: with an SSH place active the command is refused with the table's notice and no
/// view opens; a view opened while LOCAL was active is neither drawn nor given keys while the
/// SSH place is active, and comes back with LOCAL.
#[test]
fn cleanup_view_never_opens_draws_or_acts_with_an_ssh_place_active() {
    let mut r = rig();
    let ssh = r.app.places.test_add("bob@devbox");
    r.app.places.last = ssh;
    assert!(!r.app.active_place().is_local());
    r.app.run_command(OPEN, CmdArgs::None);
    assert!(r.app.cleanup_ui.view.is_none());
    let want = crate::place::not_available(r.app.lang(), "Disk Cleanup");
    assert!(notices(&r.app).contains(&want), "{:?}", notices(&r.app));
    // Opened with LOCAL active, then the SSH place becomes active.
    r.app.places.last = vr_core::place::PlaceId::LOCAL;
    listed(&mut r.app);
    assert!(text(&mut r.app, 80, 24).contains("Disk Cleanup"));
    r.app.places.last = ssh;
    assert!(!shown(&r.app));
    let screen = text(&mut r.app, 80, 24);
    assert!(!screen.contains("Clean selected"), "{screen}");
    let before = checked_keys(&r.app);
    key(&mut r.app, KeyCode::Char('a'));
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
    assert_eq!(checked_keys(&r.app), before);
    // The confirm path refuses too.
    let items = view(&r.app).checked();
    confirmed(&mut r.app, items);
    assert_eq!(phase(&r.app), Some(Phase::Listed));
    r.app.places.last = vr_core::place::PlaceId::LOCAL;
    assert!(text(&mut r.app, 80, 24).contains("Clean selected"));
}

/// The view keeps keys from the document under it; ctrl chords and F-keys still reach the
/// keymap (F1: the palette); a paste goes nowhere.
#[test]
fn cleanup_view_keeps_typing_and_pastes_off_the_document_under_it() {
    let (_dir, _path, mut app, _) = crate::app_tests::app_with_file("hello\n");
    let state = tempfile::tempdir().unwrap();
    app.cleanup_ui.seams = Some(seams(vec![docker_fake()], Some(state.path().to_path_buf())));
    listed(&mut app);
    for c in ['x', 'y', 'q'] {
        key(&mut app, KeyCode::Char(c));
    }
    app.handle_paste("pasted");
    assert_eq!(
        app.active_doc().unwrap().buffer.text().to_string(),
        "hello\n"
    );
    key(&mut app, KeyCode::F(1));
    assert!(app.palette.is_some(), "F1 still opens the palette");
}

/// Review fix 1: chords under the view never change the hidden document. In edit mode the line
/// and clipboard chords (ctrl+d deletes a line, ctrl+l duplicates it, ctrl+x, ctrl+v, ctrl+z)
/// and the editor's built-in word deletes do nothing while the view shows; once it is closed
/// the same ctrl+d deletes a line, so the chord is a real one.
#[test]
fn cleanup_view_chords_never_edit_the_document_under_it() {
    let (_dir, _path, mut app, _) = crate::app_tests::app_with_file("one\ntwo\nthree\n");
    assert!(app.edit_mode(), "the test needs edit mode");
    let state = tempfile::tempdir().unwrap();
    app.cleanup_ui.seams = Some(seams(vec![docker_fake()], Some(state.path().to_path_buf())));
    listed(&mut app);
    let body = |app: &App| app.active_doc().unwrap().buffer.text().to_string();
    let ctrl = |code: KeyCode| KeyEvent::new(code, KeyModifiers::CONTROL);
    for (name, k) in [
        ("ctrl+d", ctrl(KeyCode::Char('d'))),
        ("ctrl+l", ctrl(KeyCode::Char('l'))),
        ("ctrl+x", ctrl(KeyCode::Char('x'))),
        ("ctrl+v", ctrl(KeyCode::Char('v'))),
        ("ctrl+z", ctrl(KeyCode::Char('z'))),
        ("ctrl+backspace", ctrl(KeyCode::Backspace)),
        ("ctrl+delete", ctrl(KeyCode::Delete)),
    ] {
        app.handle_key(k);
        assert_eq!(
            body(&app),
            "one\ntwo\nthree\n",
            "{name} edited the hidden document"
        );
        assert!(shown(&app), "{name} closed the view");
    }
    close(&mut app);
    assert!(!shown(&app));
    app.handle_key(ctrl(KeyCode::Char('d')));
    assert_ne!(
        body(&app),
        "one\ntwo\nthree\n",
        "without the view ctrl+d deletes a line (the chord above was a real edit)"
    );
}

/// Review fix 10: Esc during a scan closes the view at once, but the stopped scan holds the
/// run lock until its next batch. It is kept and joined; a view opened meanwhile waits for it
/// ("finishing the last scan…") and then scans, instead of reading "another cleanup is
/// running".
#[test]
fn cleanup_view_esc_during_a_scan_lets_a_reopened_view_scan_after_it() {
    let docker = FakeCat::new(docker_fake().ids, docker_fake().listings.clone());
    docker.hold_scan.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    assert!(r.app.run_command(OPEN, CmdArgs::None));
    let until = Instant::now() + Duration::from_secs(10);
    while !docker.scan_started.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the scan never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    key(&mut r.app, KeyCode::Esc);
    assert!(
        r.app.cleanup_ui.view.is_none(),
        "Esc closes the view at once"
    );
    assert!(
        r.app.cleanup_ui.finishing.is_some(),
        "the stopped scan is kept"
    );
    // Reopened before the stopped scan was joined: the new one waits, it is not "busy".
    docker.hold_scan.store(false, Ordering::SeqCst);
    assert!(r.app.run_command(OPEN, CmdArgs::None));
    assert!(
        view(&r.app).waiting(),
        "the new scan waits for the stopped one"
    );
    let screen = text(&mut r.app, 120, 40);
    assert!(screen.contains("finishing the last scan…"), "{screen}");
    assert!(
        settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)),
        "{:?}",
        phase(&r.app)
    );
    assert!(!view(&r.app).waiting());
    assert!(r.app.cleanup_ui.finishing.is_none(), "joined");
    assert!(
        !notices(&r.app)
            .iter()
            .any(|n| n.contains("another cleanup")),
        "{:?}",
        notices(&r.app)
    );
}

/// Review fix 9 (CWE-117): the plan line logged before a removal shows a tool's id and argv
/// with control and direction characters made visible, so a crafted id can neither start a
/// forged log line nor reorder what a reader of the log sees.
#[test]
fn cleanup_view_plan_line_shows_tool_text_safely() {
    let key_text = "sha256:ev\u{202e}il\nview: confirmed 9/9: forged";
    let mut evil = item("docker_tagged", key_text, "evil:1", 1 << 20, false);
    evil.argv.push(OsString::from("--x\u{1b}[2J"));
    let docker = FakeCat::new(
        &[
            "docker_dangling",
            "docker_build_cache",
            "docker_stopped",
            "docker_tagged",
        ],
        vec![listing("docker_tagged", vec![evil])],
    );
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    check(&mut r.app, key_text);
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    let log = log_text(r.state.path());
    // Each log line is "HH:MM:SS <text>"; the plan lines are the ones whose text starts so.
    let plan: Vec<&str> = log
        .lines()
        .filter(|l| {
            l.split_once(' ').is_some_and(|(_, t)| {
                t.starts_with("view: confirmed ") && !t.starts_with("view: confirmed run:")
            })
        })
        .collect();
    assert_eq!(plan.len(), 2, "the crafted item and the api target:\n{log}");
    let line = plan
        .iter()
        .find(|l| l.contains("docker_tagged"))
        .expect("the crafted item's plan line");
    assert!(
        !line.contains('\u{202e}') && !line.contains('\u{1b}') && !line.contains('\t'),
        "{line}"
    );
    assert!(
        line.contains("\\u{202e}") && line.contains("\\n") && line.contains("\\u{1b}"),
        "made visible: {line}"
    );
    assert!(
        !log.lines().any(|l| l
            .split_once(' ')
            .is_some_and(|(_, t)| t.starts_with("view: confirmed 9/9"))),
        "no forged line:\n{log}"
    );
}

/// Review fix 7: at 80x24 the key help does not fit beside the buttons, so it sits on the rule
/// above them; a list longer than the window says how many items lie below it, and after the
/// cursor moves down, how many above.
#[test]
fn cleanup_view_80x24_keeps_the_key_help_and_says_what_is_out_of_view() {
    let mut app = shown_view("dark");
    let v = app.cleanup_ui.view.as_mut().unwrap();
    // Far more rows than 24 lines hold: twenty more items and twenty pending paths.
    v.add_listing(listing(
        "yarn_cache",
        (0..20)
            .map(|i| {
                item(
                    "yarn_cache",
                    &format!("y{i}"),
                    &format!("/home/user/.cache/yarn/v{i}"),
                    1 << 20,
                    false,
                )
            })
            .collect(),
    ));
    v.pending = (0..20)
        .map(|i| format!("/home/user/DEV/old{i}/.vr-ide-trash-1-{i}"))
        .collect();
    let top = text(&mut app, 80, 24);
    assert!(
        top.contains("space check · a category · enter clean · c all · esc close"),
        "the key help is on screen:\n{top}"
    );
    assert!(top.contains("↓ ") && top.contains(" more"), "{top}");
    assert!(!top.contains("↑ "), "nothing above yet:\n{top}");
    let last = view(&app).count() - 1;
    app.cleanup_ui.view.as_mut().unwrap().cursor = last;
    let down = text(&mut app, 80, 24);
    assert!(down.contains("↑ ") && down.contains(" more"), "{down}");
}

// ---- DC (D-WS2-7, AC-D1..D4): the total, Clean all, measuring, the measured freed size --------

/// A copy of `c` whose `reading` starts at `used` bytes and whose Done cleans take `frees`
/// percent of each item's estimate off it.
fn measured(c: &'static FakeCat, used: u64, frees: u64) -> &'static FakeCat {
    Box::leak(Box::new(FakeCat {
        ids: c.ids,
        listings: c.listings.clone(),
        cleaned: Mutex::new(Vec::new()),
        outcomes: c.outcomes.clone(),
        hold: AtomicBool::new(false),
        started: AtomicBool::new(false),
        hold_scan: AtomicBool::new(false),
        scan_started: AtomicBool::new(false),
        used: Mutex::new(Some(used)),
        frees,
        reads: AtomicUsize::new(0),
        drift: 0,
        costly: c.costly,
        disk: AtomicBool::new(false),
    }))
}

/// The keys of a confirm dialog's run, in run order.
fn keys_of(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.key.as_str()).collect()
}

/// AC-D1: the total sums every item that can be checked, checked or not, and never a blocked
/// row; an estimate or an unknown size makes it "up to"; exact sizes add up exactly and a
/// huge sum saturates instead of wrapping.
#[test]
fn cleanup_view_total_sums_every_cleanable_item_and_never_a_blocked_row() {
    let app = shown_view("dark");
    let v = view(&app);
    assert_eq!(
        keys_of(&v.cleanable()),
        [
            "dangling",
            "3f2a9c1d0b7e",
            "sha256:aa11",
            "sha256:bb22",
            "2049:77:/home/user/DEV/api/target",
            "whole"
        ],
        "every checkable row, the blocked shop target left out"
    );
    assert_eq!(items_size(Lang::En, &v.cleanable()), "up to 7.4 GiB");
    let exact = [
        item("pip_cache", "a", "a", 512 << 20, false),
        item("npm_cache", "b", "b", 512 << 20, true),
    ];
    assert_eq!(items_size(Lang::En, &exact), "1.0 GiB");
    let huge = [
        item("pip_cache", "a", "a", u64::MAX, false),
        item("npm_cache", "b", "b", 1, true),
    ];
    assert_eq!(
        items_size(Lang::En, &huge),
        crate::cleanup::size::size_label(u64::MAX)
    );
    assert_eq!(count_text(Lang::En, 1), "1 item");
    assert_eq!(count_text(Lang::En, 6), "6 items");
    let mut app = shown_view("dark");
    let screen = text(&mut app, 80, 24);
    let total = screen
        .lines()
        .find(|l| l.contains("Total to free"))
        .unwrap_or_else(|| panic!("no total line:\n{screen}"));
    assert!(
        total.contains(" Total to free (6 items)") && total.ends_with("7.4 GiB + unknown "),
        "{total}"
    );
    // Only blocked rows: no total line, no Clean all.
    let (mut app, _) = test_app(Path::new(ROOT));
    let mut v = View::new(seams(Vec::new(), None), 0);
    v.add_listing(projects_fake().listings[0].clone());
    v.groups[0].entries.remove(0);
    v.phase = Phase::Listed;
    app.cleanup_ui.view = Some(v);
    app.focus = Focus::Editor;
    let screen = text(&mut app, 80, 24);
    assert!(!screen.contains("Total to free"), "{screen}");
    assert!(!screen.contains("Clean all"), "{screen}");
    key(&mut app, KeyCode::Char('c'));
    assert!(app.dialog.is_none());
    assert_eq!(phase(&app), Some(Phase::Listed), "nothing runs");
}

/// AC-D2, D128: Clean all takes every checkable item whatever is checked, regenerable ones
/// (checked by default) first, then the data-holding ones; one dialog names each of the
/// latter with its size, Cancel first. Cancel runs nothing; "Only the regenerable ones" runs
/// those; Remove all runs every one in that order. The per-item clean stays.
#[test]
fn cleanup_view_clean_all_runs_regenerable_first_and_asks_once_for_data_items() {
    let mut r = rig();
    listed(&mut r.app);
    // What is checked does not matter: uncheck a default, check nothing else.
    check(&mut r.app, "dangling");
    key(&mut r.app, KeyCode::Char('c'));
    let (buttons, selected, m, items, regen) = {
        let d = r.app.dialog.as_ref().expect("one dialog");
        let DialogWidget::Confirm(w) = &d.widget else {
            panic!("not a confirm dialog");
        };
        let DialogAction::CleanupRunAll { all, regenerable } = &d.action else {
            panic!("not the Clean all dialog: {:?}", d.action);
        };
        (
            w.buttons.clone(),
            w.selected,
            w.message.clone(),
            all.clone(),
            regenerable.clone(),
        )
    };
    assert_eq!(
        keys_of(&items),
        [
            "dangling",
            "2049:77:/home/user/DEV/api/target",
            "3f2a9c1d0b7e",
            "sha256:aa11",
            "sha256:bb22",
            "whole"
        ],
        "regenerable first, then the data-holding ones, each in list order"
    );
    assert_eq!(
        keys_of(&regen),
        ["dangling", "2049:77:/home/user/DEV/api/target"]
    );
    assert_eq!(
        buttons,
        ["Remove all", "Only the regenerable ones", "Cancel"]
    );
    assert_eq!(selected, 2, "Cancel first");
    assert!(
        m.starts_with("Clean all: remove 6 items (7.4 GiB + unknown)?"),
        "{m}"
    );
    assert!(
        m.contains("These may hold data (not checked by default, up to 1.1 GiB):"),
        "{m}"
    );
    for line in [
        "\n• Docker: stopped containers: web-old (nginx:1.19) (size unknown)",
        "\n• Docker: unused tagged images: redis:6.2 (113.0 MiB)",
        "\n• Docker: unused tagged images: node:18-alpine (176.0 MiB)",
        "\n• pip cache: /home/user/.cache/pip (whole cache) (812.0 MiB)",
    ] {
        assert!(m.contains(line), "{line:?} in {m}");
    }
    assert_eq!(
        m.matches("\n• ").count(),
        4,
        "only the data-holding ones: {m}"
    );
    // Enter on the default button cancels: nothing runs.
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
    std::thread::sleep(Duration::from_millis(50));
    poll(&mut r.app);
    assert_eq!(phase(&r.app), Some(Phase::Listed));
    assert!(r.docker.cleaned().is_empty() && r.projects.cleaned().is_empty());
    // Only the regenerable ones.
    key(&mut r.app, KeyCode::Char('c'));
    answer(&mut r.app, Answer::Chosen(1));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert_eq!(r.docker.cleaned(), ["dangling"]);
    assert_eq!(r.projects.cleaned(), ["2049:77:/home/user/DEV/api/target"]);
    assert!(r.tools.cleaned().is_empty());
    // Remove all, after a rescan: every item, in the dialog's order.
    key(&mut r.app, KeyCode::Char('r'));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    key(&mut r.app, KeyCode::Char('c'));
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert_eq!(
        r.docker.cleaned(),
        [
            "dangling",
            "dangling",
            "3f2a9c1d0b7e",
            "sha256:aa11",
            "sha256:bb22"
        ]
    );
    assert_eq!(r.tools.cleaned(), ["whole"]);
    let log = log_text(r.state.path());
    let order: Vec<usize> = [
        "view: confirmed 1/6: docker_dangling",
        "view: confirmed 2/6: cargo_targets",
        "view: confirmed 3/6: docker_stopped",
        "view: confirmed 4/6: docker_tagged: sha256:aa11",
        "view: confirmed 5/6: docker_tagged: sha256:bb22",
        "view: confirmed 6/6: pip_cache",
    ]
    .iter()
    .map(|l| log.find(l).unwrap_or_else(|| panic!("{l:?} in {log}")))
    .collect();
    assert!(order.windows(2).all(|p| p[0] < p[1]), "{log}");
    // The per-item clean stays: Enter after a rescan asks for the checked rows only.
    key(&mut r.app, KeyCode::Char('r'));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    key(&mut r.app, KeyCode::Enter);
    let (_, items) = dialog(&r.app);
    assert_eq!(
        keys_of(items),
        ["dangling", "2049:77:/home/user/DEV/api/target"]
    );
}

/// AC-D2, D129 (review DC M1): with only regenerable items (checked by default) Clean all
/// still asks once, with the count and the total size, Remove all / Cancel and Cancel
/// selected: a stray `c` and Enter remove nothing. Remove all then runs every one of them,
/// unchecked ones too; a blocked row is never run. The button and `c` are the same action.
#[test]
fn cleanup_view_clean_all_with_only_regenerable_items_asks_once_with_the_total() {
    let docker = FakeCat::new(
        &[
            "docker_dangling",
            "docker_build_cache",
            "docker_stopped",
            "docker_tagged",
        ],
        vec![docker_fake().listings[0].clone()],
    );
    let mut npm = item(
        "npm_cache",
        "all",
        "/home/user/.npm/_cacache",
        300 << 20,
        true,
    );
    npm.argv = ["/usr/bin/npm", "cache", "verify"]
        .map(OsString::from)
        .to_vec();
    let tools = FakeCat::new(
        &["pip_cache", "npm_cache"],
        vec![listing("npm_cache", vec![npm])],
    );
    let mut r = rig_with(docker, projects_fake(), tools);
    listed(&mut r.app);
    // Nothing checked: Clean all does not care.
    check(&mut r.app, "dangling");
    check(&mut r.app, "2049:77:/home/user/DEV/api/target");
    check(&mut r.app, "all");
    assert!(view(&r.app).checked().is_empty());
    let total = items_total_size(Lang::En, &view(&r.app).cleanable());
    // A stray `c`, then a stray Enter: the dialog, then Cancel.
    key(&mut r.app, KeyCode::Char('c'));
    let (buttons, selected, m, all, regen) = {
        let d = r
            .app
            .dialog
            .as_ref()
            .expect("one dialog, also with no data-holding row");
        let DialogWidget::Confirm(w) = &d.widget else {
            panic!("not a confirm dialog");
        };
        let DialogAction::CleanupRunAll { all, regenerable } = &d.action else {
            panic!("not the Clean all dialog: {:?}", d.action);
        };
        (
            w.buttons.clone(),
            w.selected,
            w.message.clone(),
            all.clone(),
            regenerable.clone(),
        )
    };
    assert_eq!(buttons, ["Remove all", "Cancel"]);
    assert_eq!(selected, 1, "Cancel selected");
    assert_eq!(
        m,
        format!("Clean all: remove 3 items ({total})? This cannot be undone."),
        "the count and the total, no data list"
    );
    assert!(
        total.starts_with("up to ") || total.ends_with("+ unknown"),
        "{total}"
    );
    assert_eq!(
        keys_of(&all),
        ["dangling", "2049:77:/home/user/DEV/api/target", "all"]
    );
    assert!(regen.is_empty(), "no \"Only the regenerable ones\" choice");
    key(&mut r.app, KeyCode::Enter);
    assert!(r.app.dialog.is_none());
    std::thread::sleep(Duration::from_millis(50));
    poll(&mut r.app);
    assert_eq!(
        phase(&r.app),
        Some(Phase::Listed),
        "Enter on Cancel runs nothing"
    );
    // The second button is Cancel here: answering it runs nothing either.
    key(&mut r.app, KeyCode::Char('c'));
    answer(&mut r.app, Answer::Chosen(1));
    std::thread::sleep(Duration::from_millis(50));
    poll(&mut r.app);
    assert_eq!(phase(&r.app), Some(Phase::Listed));
    assert!(r.docker.cleaned().is_empty() && r.projects.cleaned().is_empty());
    assert!(r.tools.cleaned().is_empty());
    // The button opens the same dialog; Remove all runs every item.
    text(&mut r.app, 120, 40);
    let button = view(&r.app)
        .hits
        .iter()
        .find(|(_, h)| *h == Hit::CleanAll)
        .expect("a Clean all button")
        .0;
    click(&mut r.app, button.x + 1, button.y);
    assert!(r.app.dialog.is_some(), "the button asks too");
    assert_eq!(
        phase(&r.app),
        Some(Phase::Listed),
        "nothing before the answer"
    );
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert_eq!(r.docker.cleaned(), ["dangling"]);
    assert_eq!(r.projects.cleaned(), ["2049:77:/home/user/DEV/api/target"]);
    assert_eq!(r.tools.cleaned(), ["all"]);
    let log = log_text(r.state.path());
    assert!(
        !log.contains("shop/target"),
        "a blocked row never runs:\n{log}"
    );
}

/// AC-D3: each item's freed size is measured around its removal (the category's reading
/// before and after), not taken from the estimate; an item that cannot be measured says so,
/// and the total reads "at least". A run of one category's items reuses the reading after
/// the previous item as the next one's before.
#[test]
fn cleanup_view_reports_the_measured_freed_size_per_item_and_in_total() {
    // Docker measures and frees half of each estimate; projects cannot measure.
    let docker = measured(docker_fake(), 100 * GIB, 50);
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    check(&mut r.app, "sha256:aa11");
    check(&mut r.app, "sha256:bb22");
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    let v = view(&r.app);
    let freed = |k: &str| v.entries().find(|e| e.item.key == k).unwrap().freed;
    let half = |b: u64| b / 100 * 50;
    assert_eq!(freed("dangling"), Some(half(4 * GIB)));
    assert_eq!(freed("sha256:aa11"), Some(half(113 << 20)));
    assert_eq!(freed("sha256:bb22"), Some(half(176 << 20)));
    assert_eq!(freed("2049:77:/home/user/DEV/api/target"), None);
    // dangling before+after, aa11 before+after, bb22 after only (its before is aa11's after).
    assert_eq!(docker.reads.load(Ordering::SeqCst), 5);
    let f = v.freed();
    assert_eq!(
        f,
        Freed {
            bytes: half(4 * GIB) + half(113 << 20) + half(176 << 20),
            measured: 3,
            unmeasured: 1,
        }
    );
    assert_eq!(freed_text(Lang::En, f), "at least 2.1 GiB");
    let screen = text(&mut r.app, 120, 40);
    for want in [
        "removed · freed 2.0 GiB",
        "removed · freed 56.5 MiB",
        "removed · freed 88.0 MiB",
        "removed · freed size not measured",
        "at least 2.1 GiB freed · done: 4 of 4 removed",
    ] {
        assert!(screen.contains(want), "{want:?} in\n{screen}");
    }
    // The freed total is said once, on the title row.
    assert!(!screen.contains("Freed, measured"), "{screen}");
    let n = notices(&r.app)
        .into_iter()
        .find(|n| n.starts_with("Disk Cleanup: removed"))
        .unwrap();
    assert!(
        n.contains("removed 4 of 4 items, at least 2.1 GiB freed"),
        "{n}"
    );
    let log = log_text(r.state.path());
    assert!(
        log.contains(&format!(
            "view: result 1/4: Done, freed {} bytes (measured)",
            half(4 * GIB)
        )),
        "{log}"
    );
    assert!(log.contains("view: result 4/4: Done\n"), "{log}");
    // Nothing measured at all: "not measured", never "0 B".
    let none = Freed {
        bytes: 0,
        measured: 0,
        unmeasured: 2,
    };
    assert_eq!(freed_text(Lang::En, none), "not measured");
    assert_eq!(freed_text(Lang::Vi, none), "chưa đo được");
    let all = Freed {
        bytes: 3 << 20,
        measured: 2,
        unmeasured: 0,
    };
    assert_eq!(freed_text(Lang::En, all), "3.0 MiB");
}

/// AC-D3: a failed item keeps its reason on its row and in the summary; what it freed shows
/// only when something went.
#[test]
fn cleanup_view_failures_keep_their_reason_and_freed_only_when_something_went() {
    let base = docker_fake();
    let failing: &'static FakeCat = Box::leak(Box::new(FakeCat {
        ids: base.ids,
        listings: base.listings.clone(),
        cleaned: Mutex::new(Vec::new()),
        outcomes: vec![(
            "sha256:aa11".into(),
            Outcome::Failed("exit 1: image is being used by a container".into()),
        )],
        hold: AtomicBool::new(false),
        started: AtomicBool::new(false),
        hold_scan: AtomicBool::new(false),
        scan_started: AtomicBool::new(false),
        used: Mutex::new(Some(10 * GIB)),
        frees: 100,
        reads: AtomicUsize::new(0),
        drift: 0,
        costly: false,
        disk: AtomicBool::new(false),
    }));
    let mut r = rig_with(failing, projects_fake(), tools_fake());
    listed(&mut r.app);
    check(&mut r.app, "sha256:aa11");
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    let screen = text(&mut r.app, 120, 40);
    assert!(
        screen.contains("failed: exit 1: image is being used by a container"),
        "{screen}"
    );
    assert!(
        !screen.contains("container · freed"),
        "nothing went, no freed size:\n{screen}"
    );
    let v = view(&r.app);
    let e = v.entries().find(|e| e.item.key == "sha256:aa11").unwrap();
    assert_eq!(e.freed, Some(0), "measured: nothing went");
    let n = notices(&r.app)
        .into_iter()
        .find(|n| n.starts_with("Disk Cleanup: removed"))
        .unwrap();
    assert!(n.contains("(1 failed, 0 not run)"), "{n}");
}

/// AC-D3 (review DC M2): a measured size is never more than the item could free, though
/// another writer freed space on the same daemon meanwhile; an item the category refused (the
/// command changed since the scan) ran nothing, so it shows no freed size at all, and its
/// reading after is not even taken.
#[test]
fn cleanup_view_freed_is_capped_at_the_item_and_never_shown_for_a_refusal() {
    let mut docker = FakeCat::build(docker_fake().ids, docker_fake().listings.clone());
    // Each removal takes three times its estimate off docker's report, and another client
    // frees 1 GiB on the same daemon during every clean.
    *docker.used.get_mut().unwrap() = Some(100 * GIB);
    docker.frees = 300;
    docker.drift = GIB;
    docker.outcomes = vec![(
        "sha256:aa11".into(),
        Outcome::Refused("docker_tagged: the command changed since the scan".into()),
    )];
    let docker: &'static FakeCat = Box::leak(Box::new(docker));
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    check(&mut r.app, "sha256:aa11");
    check(&mut r.app, "sha256:bb22");
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    let v = view(&r.app);
    let freed = |k: &str| v.entries().find(|e| e.item.key == k).unwrap().freed;
    assert_eq!(
        freed("dangling"),
        Some(4 * GIB),
        "capped at its \"up to\" size"
    );
    assert_eq!(
        freed("sha256:aa11"),
        None,
        "refused: nothing ran, nothing freed"
    );
    assert_eq!(freed("sha256:bb22"), Some(176 << 20), "capped at its size");
    // dangling before+after, aa11 before only (refused), bb22 after only (aa11's before
    // still held: nothing ran in between).
    assert_eq!(docker.reads.load(Ordering::SeqCst), 4);
    let screen = text(&mut r.app, 120, 40);
    assert!(
        screen.contains("failed: docker_tagged: the command changed since the scan"),
        "{screen}"
    );
    assert!(!screen.contains("since the scan · freed"), "{screen}");
    assert!(screen.contains("removed · freed 4.0 GiB"), "{screen}");
    assert!(screen.contains("removed · freed 176.0 MiB"), "{screen}");
    let log = log_text(r.state.path());
    let refused = log
        .lines()
        .find(|l| l.contains("view: result 2/4: Refused"))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(!refused.contains("freed"), "{refused}");
}

/// Review DC minor: a costly reading (docker's `system df`) that fails is not taken again in
/// that run, so readings that time out cannot eat the run's box; a failed reading before an
/// item skips the one after it (nothing to compare), for any category.
#[test]
fn cleanup_view_a_failed_costly_reading_stops_that_categorys_readings_for_the_run() {
    let mut docker = FakeCat::build(docker_fake().ids, docker_fake().listings.clone());
    docker.costly = true;
    let docker: &'static FakeCat = Box::leak(Box::new(docker));
    let mut r = rig_with(docker, projects_fake(), tools_fake());
    listed(&mut r.app);
    for k in ["3f2a9c1d0b7e", "sha256:aa11", "sha256:bb22"] {
        check(&mut r.app, k);
    }
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    assert_eq!(
        r.docker.cleaned(),
        ["dangling", "3f2a9c1d0b7e", "sha256:aa11", "sha256:bb22"]
    );
    assert_eq!(
        docker.reads.load(Ordering::SeqCst),
        1,
        "one failed docker reading, then none for the four docker items"
    );
    assert_eq!(
        r.projects.reads.load(Ordering::SeqCst),
        1,
        "a cheap reading that failed before its item is not taken after it"
    );
    let v = view(&r.app);
    assert!(v.entries().all(|e| e.freed.is_none()));
    assert_eq!(v.freed().unmeasured, 5);
}

/// Review DC minor: the key help keeps `r rescan` where it fits (120 columns, beside the
/// buttons in English, on the rule in Vietnamese) and drops it only at 80 columns.
#[test]
fn cleanup_view_key_help_keeps_r_rescan_where_it_fits() {
    let mut app = shown_view("dark");
    let wide = text(&mut app, 120, 40);
    assert!(
        wide.contains("enter clean · c all · r rescan · esc close"),
        "{wide}"
    );
    let narrow = text(&mut app, 80, 24);
    assert!(
        narrow.contains("enter clean · c all · esc close"),
        "{narrow}"
    );
    assert!(!narrow.contains("r rescan"), "{narrow}");
    app.settings.language = Lang::Vi;
    let wide = text(&mut app, 120, 40);
    assert!(
        wide.contains("enter xoá · c tất cả · r quét lại · esc đóng"),
        "{wide}"
    );
    let narrow = text(&mut app, 80, 24);
    assert!(narrow.contains("c tất cả · esc đóng"), "{narrow}");
}

/// AC-D1: while the scan runs, every category it has not reported yet shows "measuring…"
/// and the total reads "so far"; input still works; once the scan ends no "measuring…" is
/// left.
#[test]
fn cleanup_view_shows_measuring_for_categories_the_scan_has_not_reported() {
    let tools = tools_fake();
    tools.hold_scan.store(true, Ordering::SeqCst);
    let mut r = rig_with(docker_fake(), projects_fake(), tools);
    assert!(r.app.run_command(OPEN, CmdArgs::None));
    assert!(settle(&mut r.app, |a| tools
        .scan_started
        .load(Ordering::SeqCst)
        && view(a).groups.len() == 4));
    assert_eq!(view(&r.app).measuring, ["pip_cache", "npm_cache"]);
    let screen = text(&mut r.app, 120, 40);
    let heads: Vec<&str> = screen
        .lines()
        .filter(|l| l.contains("measuring…") && !l.contains("Found so far"))
        .collect();
    assert_eq!(heads.len(), 2, "{screen}");
    assert!(heads[0].starts_with(" pip cache "), "{heads:?}");
    assert!(heads[1].starts_with(" npm cache "), "{heads:?}");
    assert!(
        screen.contains("Found so far (5 items), still measuring…"),
        "{screen}"
    );
    // The UI thread never waits for the scan: keys move the cursor meanwhile.
    key(&mut r.app, KeyCode::Down);
    assert_eq!(view(&r.app).cursor, 1);
    stop(&mut r.app);
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    assert!(view(&r.app).measuring.is_empty());
    let screen = text(&mut r.app, 120, 40);
    assert!(!screen.contains("measuring…"), "{screen}");
    assert!(screen.contains("Total to free (6 items)"), "{screen}");
}

// ---- snapshots ---------------------------------------------------------------------------------

fn screen(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn text(app: &mut App, w: u16, h: u16) -> String {
    let t = screen(app, w, h);
    let buf = t.backend().buffer();
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A view with the fakes' listings, no pass running.
fn shown_view(theme: &str) -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.theme = theme.into();
    let mut v = View::new(seams(Vec::new(), None), 0);
    for c in [docker_fake(), projects_fake(), tools_fake()] {
        for l in c.listings.clone() {
            v.add_listing(l);
        }
    }
    v.pending = vec!["/home/user/DEV/old/.vr-ide-trash-4242-9f3c".into()];
    v.phase = Phase::Listed;
    app.cleanup_ui.view = Some(v);
    app
}

const SNAP_SIZES: [(u16, u16); 2] = [(120, 40), (80, 24)];

/// The list with a blocked project row, a docker row of unknown size, ages (D218), a pending
/// removal, at 120x40 and 80x24; both themes match one snapshot (the text backend draws no
/// colours). The cursor is a colour, so it is checked on the buffer: moved to the blocked row,
/// that row (and no other) is drawn in the selection colours.
#[test]
fn cleanup_view_snapshots_the_list_and_a_blocked_row() {
    for theme in ["dark", "light"] {
        let mut app = shown_view(theme);
        let screen_text = text(&mut app, 120, 40);
        assert!(
            screen_text.contains("12 d old · 113.0 MiB"),
            "the age column:\n{screen_text}"
        );
        assert!(screen_text.contains("30 d old · 2.3 GiB"), "{screen_text}");
        // Review fix 5: the checked dangling row is an estimate, so the selection says "up to".
        assert!(
            screen_text.contains("2 selected · up to 6.3 GiB"),
            "{screen_text}"
        );
        // AC-D1: the total line sums every row that can be checked, checked or not.
        assert!(
            screen_text.contains(" Total to free (6 items)"),
            "{screen_text}"
        );
        for (w, h) in SNAP_SIZES {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("cleanup_view_list_{w}x{h}"), t.backend());
        }
        let n = at(&app, "2049:78:/home/user/DEV/shop/target");
        app.cleanup_ui.view.as_mut().unwrap().cursor = n;
        let selected = crate::theme::Theme::from_name(theme).list_selected.bg;
        let t = screen(&mut app, 120, 40);
        let buf = t.backend().buffer();
        let hot: Vec<String> = (0..buf.area.height)
            .filter(|&y| {
                // The view's rows span the editor area: most of a 120-column screen.
                (0..buf.area.width)
                    .filter(|&x| Some(buf[(x, y)].bg) == selected)
                    .count()
                    >= 60
            })
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        assert_eq!(hot.len(), 1, "{theme}: one highlighted row: {hot:?}");
        assert!(
            hot[0].contains(" -  /home/user/DEV/shop/target"),
            "{theme}: the cursor is on the blocked row: {hot:?}"
        );
    }
}

/// The confirm dialog over the view with two default-unchecked items checked.
#[test]
fn cleanup_view_snapshots_the_confirm_dialog() {
    for theme in ["dark", "light"] {
        let mut app = shown_view(theme);
        for k in ["sha256:aa11", "whole"] {
            let n = at(&app, k);
            app.cleanup_ui.view.as_mut().unwrap().toggle(n);
        }
        ask_confirm(&mut app);
        assert!(app.dialog.is_some());
        for (w, h) in SNAP_SIZES {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("cleanup_view_confirm_{w}x{h}"), t.backend());
        }
    }
}

/// The running run: one item removed, one running (the progress line with the freed size and
/// "throttled: system busy"), one waiting.
#[test]
fn cleanup_view_snapshots_the_running_progress() {
    for theme in ["dark", "light"] {
        let mut app = shown_view(theme);
        let v = app.cleanup_ui.view.as_mut().unwrap();
        let run: Vec<(usize, usize)> = [
            "dangling",
            "sha256:aa11",
            "2049:77:/home/user/DEV/api/target",
        ]
        .iter()
        .map(|k| {
            let n = v.entries().position(|e| e.item.key == *k).unwrap();
            v.position(n).unwrap()
        })
        .collect();
        for (i, &(g, e)) in run.iter().enumerate() {
            // As the product leaves them: items of the run are checked until they end
            // (`Msg::Ended` unchecks), so the ended one shows its result glyph instead.
            let entry = &mut v.groups[g].entries[e];
            entry.checked = i > 0;
            entry.mark = Some(match i {
                0 => Mark::Ended(Outcome::Done),
                1 => Mark::Running,
                _ => Mark::Waiting,
            });
            // AC-D3: the removed one freed what was measured around it.
            entry.freed = (i == 0).then_some(4 * GIB);
        }
        v.run = run;
        v.phase = Phase::Running;
        v.flow = Flow::Slowed;
        let screen_text = text(&mut app, 120, 40);
        // AC-D3: the freed size is the measured one, not the row's "up to" estimate.
        assert!(
            screen_text
                .contains("2/3 docker image rm… · freed so far 4.0 GiB · throttled: system busy"),
            "{screen_text}"
        );
        assert!(
            screen_text.contains(" ✓  12 items"),
            "result glyph:\n{screen_text}"
        );
        assert!(
            screen_text.contains("removed · freed 4.0 GiB"),
            "the measured size on the item:\n{screen_text}"
        );
        assert!(
            !screen_text.contains("Freed so far (measured)"),
            "the freed size is in the title only:\n{screen_text}"
        );
        // The fixture's removed item also has a 4.0 GiB estimate ("up to"), so count the
        // freed forms: once in the title, once on the item's result line.
        assert_eq!(
            screen_text.matches("freed so far 4.0 GiB").count()
                + screen_text.matches("freed 4.0 GiB").count(),
            2,
            "title and item result line:\n{screen_text}"
        );
        assert!(
            screen_text.contains(" [x] redis:6.2"),
            "running, still checked"
        );
        for (w, h) in SNAP_SIZES {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("cleanup_view_running_{w}x{h}"), t.backend());
        }
    }
}

/// Puts the view in a run over `keys`: the first removed, the second running, the rest
/// waiting.
fn mid_run(app: &mut App, keys: &[&str], flow: Flow) {
    let v = app.cleanup_ui.view.as_mut().unwrap();
    let run: Vec<(usize, usize)> = keys
        .iter()
        .map(|k| {
            let n = v.entries().position(|e| e.item.key == *k).unwrap();
            v.position(n).unwrap()
        })
        .collect();
    for (i, &(g, e)) in run.iter().enumerate() {
        let entry = &mut v.groups[g].entries[e];
        entry.checked = i > 0;
        entry.mark = Some(match i {
            0 => Mark::Ended(Outcome::Done),
            1 => Mark::Running,
            _ => Mark::Waiting,
        });
        entry.freed = (i == 0).then_some(4 * GIB);
    }
    v.run = run;
    v.phase = Phase::Running;
    v.flow = flow;
}

/// The title row of an 80-column screen.
fn title_row(app: &mut App) -> String {
    text(app, 80, 24).lines().nth(1).unwrap().to_string()
}

/// AC-C1' at 80x24 in both languages: with a project folder running while throttled, the
/// count, the measured freed size and the throttle reason all stay on the title row; the
/// running item's action is what gives way (a long action is cut, and left out when too little
/// room is left). A project folder's action is the short "move aside" (its row shows the path),
/// and an action cut to fit carries one "…", not two.
#[test]
fn cleanup_view_80x24_progress_keeps_the_freed_size_and_the_throttle_reason() {
    const RUN: [&str; 2] = ["dangling", "2049:77:/home/user/DEV/api/target"];
    let cases = [
        (
            Lang::En,
            "2/2 move aside… · freed so far 4.0 GiB · throttled: system busy",
            "2/2 move aside… · freed so far 4.0 GiB",
        ),
        (
            Lang::Vi,
            "2/2 dời sang bên… · đã giải phóng 4.0 GiB · đang giảm tốc: máy bận",
            "2/2 dời sang bên… · đã giải phóng 4.0 GiB",
        ),
    ];
    for (lang, throttled, running) in cases {
        let mut app = shown_view("dark");
        app.settings.language = lang;
        mid_run(&mut app, &RUN, Flow::Slowed);
        let row = title_row(&mut app);
        assert!(row.contains(throttled), "{lang:?} throttled:\n{row}");
        app.cleanup_ui.view.as_mut().unwrap().flow = Flow::Running;
        let row = title_row(&mut app);
        assert!(row.contains(running), "{lang:?} running:\n{row}");
        // At 120x40 the throttled line has room for the action too.
        app.cleanup_ui.view.as_mut().unwrap().flow = Flow::Slowed;
        let wide = text(&mut app, 120, 40);
        let move_aside = i18n::t(lang, "cleanup.move_aside_short");
        let throttle = i18n::t(lang, "cleanup.throttled");
        assert!(
            wide.contains(&format!("2/2 {move_aside}… · "))
                && wide.contains(&format!(" · {throttle}")),
            "{lang:?} 120x40:\n{wide}"
        );
    }
    // A long action is cut inside itself, the freed size and the reason kept whole.
    let mut app = shown_view("dark");
    {
        let v = app.cleanup_ui.view.as_mut().unwrap();
        let n = v
            .entries()
            .position(|e| e.item.key == "sha256:aa11")
            .unwrap();
        let (g, e) = v.position(n).unwrap();
        v.groups[g].entries[e].item.argv = [
            "/usr/bin/docker",
            "image",
            "registry.example.com/team/backend-service-with-a-long-name:2024",
        ]
        .map(OsString::from)
        .to_vec();
    }
    mid_run(&mut app, &["dangling", "sha256:aa11"], Flow::Running);
    let row = title_row(&mut app);
    assert!(row.contains("2/2 docker image registry"), "{row}");
    assert!(row.contains("… · freed so far 4.0 GiB "), "{row}");
    assert!(!row.contains("……"), "one ellipsis:\n{row}");
    // Paused while you type, still cut inside the action.
    app.cleanup_ui.view.as_mut().unwrap().flow = Flow::PausedInput;
    let row = title_row(&mut app);
    assert!(
        row.contains("2/2 docker image… · freed so far 4.0 GiB · paused while you type"),
        "{row}"
    );
    // The removed item could not be measured: the longer "not measured" leaves too little
    // room, and the action is left out.
    {
        let v = app.cleanup_ui.view.as_mut().unwrap();
        let &(g, e) = v.run.first().unwrap();
        v.groups[g].entries[e].freed = None;
    }
    let row = title_row(&mut app);
    assert!(
        row.contains("2/2 · freed so far not measured · paused while you type"),
        "{row}"
    );
}

/// AC-D1, AC-D3 at 80x24: the scan still measuring four categories ("measuring…", the total
/// "so far"), and a finished run with each item's measured freed size, one not measured, one
/// failed with its reason, and the measured total.
#[test]
fn cleanup_view_snapshots_measuring_and_the_after_run_report() {
    let (mut app, _) = test_app(Path::new(ROOT));
    let mut v = View::new(seams(Vec::new(), None), 0);
    for l in docker_fake().listings.clone() {
        v.add_listing(l);
    }
    v.phase = Phase::Scanning(2, 3);
    v.measuring = vec!["cargo_targets", "node_modules", "pip_cache", "npm_cache"];
    app.cleanup_ui.view = Some(v);
    let t = screen(&mut app, 80, 24);
    insta::assert_snapshot!("cleanup_view_measuring_80x24", t.backend());

    let mut app = shown_view("dark");
    let v = app.cleanup_ui.view.as_mut().unwrap();
    v.pending.clear();
    let ends = [
        ("dangling", Outcome::Done, Some(3_758_096_384)),
        ("3f2a9c1d0b7e", Outcome::Done, None),
        (
            "sha256:aa11",
            Outcome::Failed("exit 1: image is in use".into()),
            Some(0),
        ),
    ];
    let mut run = Vec::new();
    for (k, outcome, freed) in ends {
        let n = v.entries().position(|e| e.item.key == k).unwrap();
        let (g, e) = v.position(n).unwrap();
        let entry = &mut v.groups[g].entries[e];
        entry.checked = false;
        entry.mark = Some(Mark::Ended(outcome));
        entry.freed = freed;
        run.push((g, e));
    }
    v.run = run;
    v.phase = Phase::Done;
    let screen_text = text(&mut app, 80, 24);
    for want in [
        "at least 3.5 GiB freed · done: 2 of 3 removed",
        "removed · freed 3.5 GiB",
        "removed · freed size not measured",
        "failed: exit 1: image is in use",
    ] {
        assert!(screen_text.contains(want), "{want:?} in\n{screen_text}");
    }
    assert!(!screen_text.contains("Freed, measured"), "{screen_text}");
    let t = screen(&mut app, 80, 24);
    insta::assert_snapshot!("cleanup_view_done_80x24", t.backend());
}

/// Nothing found: the empty state.
#[test]
fn cleanup_view_snapshots_the_empty_state() {
    for theme in ["dark", "light"] {
        let (mut app, _) = test_app(Path::new(ROOT));
        app.settings.theme = theme.into();
        let mut v = View::new(seams(Vec::new(), None), 0);
        v.phase = Phase::Listed;
        app.cleanup_ui.view = Some(v);
        let screen_text = text(&mut app, 80, 24);
        assert!(screen_text.contains("Nothing to clean up"), "{screen_text}");
        // Nothing can be checked: no Clean button, no "0 selected · 0 B", the short key help.
        assert!(!screen_text.contains("Clean selected"), "{screen_text}");
        assert!(!screen_text.contains("selected ·"), "{screen_text}");
        assert!(
            screen_text.contains("r rescan · esc close"),
            "{screen_text}"
        );
        assert!(
            !view(&app).hits.iter().any(|(_, h)| *h == Hit::Clean),
            "no Clean target either"
        );
        for (w, h) in SNAP_SIZES {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("cleanup_view_empty_{w}x{h}"), t.backend());
        }
    }
}

/// A click on an item row toggles it; the footer buttons act (Rescan, Close).
#[test]
fn cleanup_view_mouse_toggles_rows_and_runs_the_buttons() {
    let mut r = rig();
    listed(&mut r.app);
    text(&mut r.app, 120, 40);
    let n = at(&r.app, "sha256:aa11");
    let row = view(&r.app)
        .hits
        .iter()
        .find(|(_, h)| *h == Hit::Item(n))
        .unwrap()
        .0;
    click(&mut r.app, row.x + 3, row.y);
    assert!(checked_keys(&r.app).contains(&"sha256:aa11".to_string()));
    let close = view(&r.app)
        .hits
        .iter()
        .find(|(_, h)| *h == Hit::Close)
        .unwrap()
        .0;
    text(&mut r.app, 120, 40);
    click(&mut r.app, close.x + 1, close.y);
    assert!(r.app.cleanup_ui.view.is_none());
}

fn click(app: &mut App, column: u16, row: u16) {
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

/// The low free space notice: once per session, only with a state folder and LOCAL active.
#[test]
fn cleanup_view_low_space_notice_shows_once_per_session() {
    use crate::monitor::{DiskUsage, Monitor, Reading};
    let (mut app, _) = test_app(Path::new(ROOT));
    let low = Reading {
        disk: Some(DiskUsage {
            total: 500 * GIB,
            used: 490 * GIB,
            free: 10 * GIB,
        }),
        ..Reading::default()
    };
    app.monitor = Monitor::fixed(low, &[], &[]);
    poll(&mut app);
    assert!(app.notices.is_empty(), "no state folder: quiet");
    app.state_dir = Some(PathBuf::from("/nonexistent-state"));
    let ssh = app.places.test_add("bob@devbox");
    app.places.last = ssh;
    poll(&mut app);
    assert!(app.notices.is_empty(), "SSH place active: quiet");
    app.places.last = vr_core::place::PlaceId::LOCAL;
    poll(&mut app);
    poll(&mut app);
    let n: Vec<String> = notices(&app);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(
        n[0].starts_with("Free disk space is low: 10.0 GiB left (floor 20 GiB)"),
        "{n:?}"
    );
}

/// Close and its `esc` hint stay reachable at narrow widths, in both languages, with the
/// lower-priority buttons dropped first; the total line says its minimum.
#[test]
fn cleanup_view_footer_keeps_close_and_esc_at_narrow_widths() {
    for (lang, close, esc) in [
        (Lang::En, "Close", "esc close"),
        (Lang::Vi, "Đóng", "esc đóng"),
    ] {
        for w in [40u16, 50, 80] {
            let mut app = shown_view("dark");
            app.settings.language = match lang {
                Lang::En => vr_config::UiLanguage::En,
                Lang::Vi => vr_config::UiLanguage::Vi,
            };
            let screen = text(&mut app, w, 24);
            assert!(screen.contains(close), "{lang:?} {w}:\n{screen}");
            assert!(screen.contains(esc), "{lang:?} {w}:\n{screen}");
        }
    }
    let mut app = shown_view("dark");
    let screen = text(&mut app, 120, 40);
    assert!(screen.contains("7.4 GiB + unknown"), "{screen}");
    assert!(!screen.contains("up to 7.4 GiB"), "{screen}");
}

/// The Clean all confirm at 40 and 50 columns still names its buttons.
#[test]
fn cleanup_view_clean_all_confirm_fits_narrow_widths() {
    for w in [40u16, 50] {
        let mut app = shown_view("dark");
        key(&mut app, KeyCode::Char('c'));
        assert!(app.dialog.is_some());
        let screen = text(&mut app, w, 24);
        for b in ["Remove all", "Only the regenerable ones", "Cancel"] {
            assert!(screen.contains(b), "{w} {b}:\n{screen}");
        }
    }
}

/// The freed size on the title row is never cut, in any flow (running, throttled, paused,
/// done), at any width from 30 to 120, in both languages, with counters up to 99/99, sizes up
/// to 999.9 GiB, the 1000-1023.9 GiB band and TiB, and with or without an unmeasured item.
#[test]
fn cleanup_view_title_row_never_cuts_the_freed_size() {
    use crate::commands::cleanup::freed_text;
    for lang in [Lang::En, Lang::Vi] {
        for w in [30u16, 33, 36, 40, 45, 50, 60, 80, 120] {
            for (before, total) in [(0usize, 2usize), (97, 99)] {
                for gib in [
                    4 * GIB,
                    999 * GIB,
                    1000 * GIB,
                    1023 * GIB + GIB * 9 / 10,
                    5 * 1024 * GIB,
                ] {
                    for unmeasured in [false, true] {
                        for done in [false, true] {
                            for flow in [Flow::Running, Flow::Slowed, Flow::PausedInput] {
                                if done && flow != Flow::Running {
                                    continue;
                                }
                                let mut app = shown_view("dark");
                                app.settings.language = lang;
                                mid_run(
                                    &mut app,
                                    &[
                                        "dangling",
                                        "sha256:aa11",
                                        "2049:77:/home/user/DEV/api/target",
                                    ],
                                    flow,
                                );
                                let v = app.cleanup_ui.view.as_mut().unwrap();
                                let a = v.run[0];
                                let r = v.run[1];
                                let waiting = v.run[2];
                                v.groups[a.0].entries[a.1].freed =
                                    Some(gib / (before.max(1) as u64));
                                // `before` measured removed items (at least one), one removed
                                // item that could not be measured, the running one, then the
                                // waiting.
                                let mut run = vec![a; before.max(1)];
                                if unmeasured {
                                    let n = v
                                        .entries()
                                        .position(|e| e.item.key == "3f2a9c1d0b7e")
                                        .unwrap();
                                    let (g, e) = v.position(n).unwrap();
                                    let entry = &mut v.groups[g].entries[e];
                                    entry.checked = false;
                                    entry.mark = Some(Mark::Ended(Outcome::Done));
                                    entry.freed = None;
                                    run.push((g, e));
                                }
                                run.push(r);
                                v.groups[waiting.0].entries[waiting.1].mark = Some(Mark::Waiting);
                                while run.len() < total {
                                    run.push(waiting);
                                }
                                v.run = run;
                                if done {
                                    // Both measured: only the item above can make it "at least".
                                    for (g, e, bytes) in
                                        [(r.0, r.1, GIB / 2), (waiting.0, waiting.1, 1 << 20)]
                                    {
                                        let entry = &mut v.groups[g].entries[e];
                                        entry.mark = Some(Mark::Ended(Outcome::Done));
                                        entry.freed = Some(bytes);
                                    }
                                    v.phase = Phase::Done;
                                }
                                let want = freed_text(lang, v.freed());
                                assert_eq!(
                                    want.starts_with(if lang == Lang::En {
                                        "at least"
                                    } else {
                                        "ít nhất"
                                    }),
                                    unmeasured,
                                    "{want}"
                                );
                                if gib == 999 * GIB {
                                    assert!(want.contains("999."), "≥ 100 GiB: {want}");
                                }
                                let row = text(&mut app, w, 24).lines().nth(1).unwrap().to_string();
                                assert!(
                                    row.contains(&want),
                                    "{lang:?} w={w} n={total} gib={gib} unmeasured={unmeasured} done={done} {flow:?}: {want:?} not whole in\n{row}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The Listed count on the title row gives way in a fixed order (with the word, without it, the
/// name leaves the row, the size alone) and the size is never cut, at 20 to 120 columns, in both
/// languages, from a few MiB to the TiB band.
#[test]
fn cleanup_view_listed_title_row_never_cuts_the_size() {
    use crate::commands::cleanup::items_size;
    for lang in [Lang::En, Lang::Vi] {
        for bytes in [3u64 << 20, 4 * GIB, 999 * GIB, 1000 * GIB, 5 * 1024 * GIB] {
            for w in 20u16..=120 {
                let mut app = shown_view("dark");
                app.settings.language = lang;
                let v = app.cleanup_ui.view.as_mut().unwrap();
                let (g, e) = v.position(0).unwrap();
                let entry = &mut v.groups[g].entries[e];
                entry.checked = true;
                entry.item.bytes = bytes;
                entry.item.up_to = true;
                let want = items_size(lang, &v.checked());
                let row = text(&mut app, w, 24).lines().nth(1).unwrap().to_string();
                assert!(
                    row.contains(&want),
                    "{lang:?} w={w} bytes={bytes}: {want:?} not whole in\n{row}"
                );
            }
        }
    }
}

/// Done between about 52 and 66 columns: the whole sentence (with the count) shows once the name
/// leaves the row, in both languages.
#[test]
fn cleanup_view_done_shows_the_whole_sentence_when_the_name_yields() {
    for lang in [Lang::En, Lang::Vi] {
        let mut shown = false;
        for w in 40u16..=120 {
            let mut app = shown_view("dark");
            app.settings.language = lang;
            mid_run(&mut app, &["dangling", "sha256:aa11"], Flow::Running);
            let v = app.cleanup_ui.view.as_mut().unwrap();
            let r = v.run[1];
            let entry = &mut v.groups[r.0].entries[r.1];
            entry.mark = Some(Mark::Ended(Outcome::Done));
            entry.freed = Some(GIB);
            v.phase = Phase::Done;
            let freed = crate::commands::cleanup::freed_text(lang, v.freed());
            let full = crate::i18n::tf(
                lang,
                "cleanup.finished",
                &[("removed", &2), ("n", &2), ("freed", &freed)],
            );
            let wu = usize::from(w) - 2;
            if full.chars().count() <= wu {
                let row = text(&mut app, w, 24).lines().nth(1).unwrap().to_string();
                assert!(
                    row.contains(&full),
                    "{lang:?} w={w}: {full:?} not in\n{row}"
                );
                shown = true;
            }
        }
        assert!(shown);
    }
}

/// A pass started with `body` on the view's worker thread, the way the view starts its own.
fn start_pass(
    app: &mut App,
    body: impl FnOnce(Sender<Msg>) + Send + 'static,
) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    assert!(spawn(app, move |_ctx, _env, _cats, tx| {
        body(tx);
        // The thread goes on until the test lets it end, as one the scheduler parks does.
        let _ = gate.recv();
    }));
    go
}

/// Waits (at most 10 s) until the thread the view keeps for its pass, if any, has ended.
fn thread_ended(app: &App) {
    let until = Instant::now() + Duration::from_secs(10);
    while view(app)
        .worker
        .as_ref()
        .and_then(|w| w.handle.as_ref())
        .is_some_and(|h| !h.is_finished())
    {
        assert!(Instant::now() < until, "the pass thread never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A pass whose thread is still ending when its last message reaches the view (the full
/// parallel test run parks it there for a moment): the view keeps the result, never turns it
/// into "ended" once the thread is gone, and a rescan or a run asked for right away starts.
/// A pass that ends without its last message (a panic) still fails the view.
#[test]
fn cleanup_view_a_pass_still_ending_after_its_last_message_keeps_its_result() {
    let mut r = rig();
    listed(&mut r.app);
    let log = r.state.path().join("a.log");
    // A scan: Listed stays Listed after the thread ends.
    r.app.cleanup_ui.view.as_mut().unwrap().phase = Phase::Scanning(1, 1);
    let go = start_pass(&mut r.app, move |tx| {
        let _ = tx.send(Msg::ScanDone(log));
    });
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)));
    drop(go);
    thread_ended(&r.app);
    poll(&mut r.app);
    assert_eq!(phase(&r.app), Some(Phase::Listed), "not \"ended\"");
    assert!(!view(&r.app).busy());
    // A run: Done stays Done, and `r` right after it rescans.
    let log = r.state.path().join("b.log");
    r.app.cleanup_ui.view.as_mut().unwrap().phase = Phase::Running;
    let go = start_pass(&mut r.app, move |tx| {
        let _ = tx.send(Msg::RunDone(log));
    });
    assert!(settle(&mut r.app, |a| phase(a) == Some(Phase::Done)));
    key(&mut r.app, KeyCode::Char('r'));
    assert!(
        settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)),
        "the rescan ran: {:?}",
        phase(&r.app)
    );
    drop(go);
    // A pass that ends without its last message still fails the view.
    let go = start_pass(&mut r.app, |_tx| {});
    drop(go);
    let ended = Some(Phase::Failed(String::new()));
    assert!(settle(&mut r.app, |a| phase(a) == ended));
    assert!(!view(&r.app).busy());
}

/// A child another thread forks while a pass holds the run lock (a terminal or a tool started
/// then) keeps a copy of the lock until its exec: a scan or a run started right after waits
/// that moment out instead of saying another cleanup is running.
#[test]
fn cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy() {
    let mut r = rig();
    let dir = r.state.path().join(engine::DIR);
    fsx::ensure_state_dir(&dir).unwrap();
    // The lock let go by a pass, with a copy kept by a child that has not run its program yet.
    let copy_in_a_child = || {
        let held = take_run_lock(&dir);
        let child = crate::session_tests::child_paused_before_exec(Duration::from_millis(200));
        drop(held);
        child
    };
    let child = copy_in_a_child();
    assert!(r.app.run_command(OPEN, CmdArgs::None));
    assert!(
        settle(&mut r.app, |a| phase(a) == Some(Phase::Listed)),
        "{:?}",
        phase(&r.app)
    );
    child.join().unwrap();
    let child = copy_in_a_child();
    key(&mut r.app, KeyCode::Enter);
    answer(&mut r.app, Answer::Chosen(0));
    assert!(
        settle(&mut r.app, |a| phase(a) == Some(Phase::Done)),
        "{:?} {:?}",
        phase(&r.app),
        notices(&r.app)
    );
    assert!(!r.docker.cleaned().is_empty(), "the run ran");
    child.join().unwrap();
}

/// A pass's last message goes out with the run lock already let go, so a pass the view starts
/// on it never finds the lock held by the one that ended.
#[test]
fn cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path().join(engine::DIR);
    fsx::ensure_state_dir(&dir).unwrap();
    let held = lock::RunLock::try_take(&dir).unwrap().unwrap();
    let log = Log::open(&dir, 0, 0).unwrap();
    let mut free = None;
    // `finish` waits in this send meanwhile, so only a let-go before the send frees the lock;
    // the wait outlasts a copy a child another test forked keeps until its exec.
    finish(held, log, || {
        free = Some(crate::session_tests::eventually(|| {
            lock::RunLock::try_take(&dir).unwrap().is_some()
        }));
    });
    assert_eq!(
        free,
        Some(true),
        "the lock is let go before the last message goes out"
    );
}

/// D-SSH2-36: with the Disk Cleanup view open, an SSH tab shown in the editor area takes the
/// keys and the editor area; the view is not shown and its keys (c: Clean all) do nothing,
/// in full screen and in the strip.
#[test]
fn cleanup_view_keys_never_act_while_an_ssh_tab_is_shown() {
    let (mut app, _) = test_app(Path::new(ROOT));
    let mut v = View::new(seams(Vec::new(), None), 0);
    v.add_listing(projects_fake().listings[0].clone());
    v.phase = Phase::Listed;
    app.cleanup_ui.view = Some(v);
    app.focus = Focus::Editor;
    assert!(shown(&app));
    crate::terminal_tests::open_ssh(&mut app, "web-prod", vr_term::TermStatus::Running);
    for _ in 0..2 {
        assert!(!shown(&app));
        assert!(crate::commands::terminal::editor_has_keys(&app));
        key(&mut app, KeyCode::Char('c'));
        assert!(app.dialog.is_none(), "Clean all asked nothing");
        assert_eq!(phase(&app), Some(Phase::Listed), "nothing runs");
        assert!(!text(&mut app, 80, 24).contains("Clean all"));
        // f11: the SSH tab leaves full screen and keeps the keys in the strip.
        key(&mut app, KeyCode::F(11));
    }
}

/// AC-13 / D-SSH2-36: the editor area shows an SSH tab in the strip and the focus is on a local
/// explorer row (LOCAL active): the view stays hidden, and a click in the editor area goes to
/// the SSH tab that is drawn there, never to a Disk Cleanup control.
#[test]
fn cleanup_view_is_never_drawn_or_clicked_over_an_ssh_tab_in_the_strip() {
    let (mut app, _) = test_app(Path::new(ROOT));
    let mut v = View::new(seams(Vec::new(), None), 0);
    v.add_listing(projects_fake().listings[0].clone());
    v.phase = Phase::Listed;
    app.cleanup_ui.view = Some(v);
    crate::terminal_tests::open_ssh(&mut app, "web-prod", vr_term::TermStatus::Running);
    key(&mut app, KeyCode::F(11));
    app.focus = Focus::Explorer;
    assert!(app.active_place().is_local());
    assert!(!shown(&app));
    assert!(!text(&mut app, 80, 24).contains("Clean all"));
    let e = app.layout.editor;
    for (x, y) in [(e.x + e.width / 2, e.y + e.height / 2), (e.x + 2, e.y + 1)] {
        click(&mut app, x, y);
        assert!(crate::commands::terminal::editor_has_keys(&app));
        assert!(!shown(&app));
        assert!(app.dialog.is_none(), "Clean all asked nothing");
        assert_eq!(phase(&app), Some(Phase::Listed), "nothing runs");
        assert!(!text(&mut app, 80, 24).contains("Clean all"));
        app.focus = Focus::Explorer;
    }
}
