//! Work clone, check and reconcile tests (M7a) on temp git repos: a bare origin (the "plugin
//! repository", given by its absolute path), a seed clone, and vr-ide's work clone.
//! No network and no real account: `HOME` is a temp folder with a git identity.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::orch::mon_model::{
    ChangesRow, Destination, Edit, MrRecord, Proposal, ProposalKind, ProposalRecord,
};

const SKILL: &str = "skills/dev-team/SKILL.md";
const SKILL_TEXT: &str =
    "# Dev team\n\nNever push to a remote.\n\n## Phase 0\n\nLoad the profile.\n";
const OTHER: &str = "agents/reviewer.md";
const CHECK: &str = "import pathlib, sys\n\
root = pathlib.Path(__file__).resolve().parent.parent\n\
bad = [p for p in root.rglob('*.md') if 'FORBIDDEN' in p.read_text()]\n\
print('checked', len(bad))\n\
sys.exit(1 if bad else 0)\n";

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    seed: PathBuf,
    origin: PathBuf,
}

fn env_of(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

impl Fx {
    fn new() -> Fx {
        Fx::with_check(true)
    }

    fn with_check(check: bool) -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-ide-m7a-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        write(
            &home,
            ".gitconfig",
            "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
        );
        let fx = Fx {
            _dir: dir,
            seed: root.join("seed"),
            origin: root.join("origin.git"),
            home,
            root,
        };
        std::fs::create_dir_all(&fx.seed).unwrap();
        std::fs::create_dir_all(fx.root.join("state/team")).unwrap();
        fx.git(&fx.seed, &["init", "-q", "-b", "main"]);
        write(&fx.seed, SKILL, SKILL_TEXT);
        write(&fx.seed, OTHER, "# Reviewer\n\nCheck the diff.\n");
        if check {
            write(&fx.seed, CHECK_SCRIPT, CHECK);
        }
        fx.git(&fx.seed, &["add", "."]);
        fx.git(&fx.seed, &["commit", "-q", "-m", "first"]);
        fx.git(
            &fx.root,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                fx.origin.to_str().unwrap(),
            ],
        );
        fx.push_seed();
        fx
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .envs(env_of(&self.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn push_seed(&self) {
        self.git(
            &self.seed,
            &["push", "-q", self.origin.to_str().unwrap(), "main:main"],
        );
    }

    fn origin_tip(&self) -> Oid {
        Oid::new(&self.git(&self.origin, &["rev-parse", "main"])).unwrap()
    }

    fn cfg(&self) -> WorkConfig {
        WorkConfig {
            dir: self.root.join("state/team/work"),
            repo: self.origin.to_str().unwrap().to_string(),
            branch: "main".into(),
            timeout: Duration::from_secs(30),
            git_env: Some(env_of(&self.home)),
        }
    }

    fn work(&self) -> WorkClone {
        open_work(&self.cfg()).unwrap()
    }

    fn scratch(&self) -> PathBuf {
        self.root.join("state/team")
    }

    fn check(&self) -> PluginCheck {
        PluginCheck {
            env: Some(env_of(&self.home)),
            ..PluginCheck::default()
        }
    }
}

fn proposal(new: &str) -> Proposal {
    Proposal {
        id: "P-7".into(),
        findings: vec!["F-1".into()],
        kind: ProposalKind::Text,
        destination: Destination::Override,
        targets: vec![SKILL.into()],
        edits: vec![Edit {
            target: SKILL.into(),
            old: "Load the profile.".into(),
            new: new.into(),
        }],
        changes_row: ChangesRow {
            change: "Load the board too".into(),
            target: "dev-team/SKILL.md".into(),
            reason: "F-1".into(),
        },
        commit_message: "Load the board at phase 0".into(),
        rationale: "The board was read late.".into(),
        content_hash: String::new(),
        target_blobs: BTreeMap::new(),
        safety: false,
    }
}

fn store_with(p: &Proposal) -> MonitorFile {
    let mut f = MonitorFile::default();
    f.proposals.push(ProposalRecord {
        proposal: p.clone(),
        scan_id: "S-1".into(),
        state: ProposalState::Approved,
        reject_reason: None,
    });
    f
}

#[test]
fn the_work_clone_is_the_user_setting_or_state_team_work() {
    let mut team = vr_config::TeamSettings::default();
    assert_eq!(
        work_dir(Path::new("/s"), &team),
        PathBuf::from("/s/team/work")
    );
    team.plugin_work = "/home/me/ai-dev-team-work".into();
    assert_eq!(
        work_dir(Path::new("/s"), &team),
        PathBuf::from("/home/me/ai-dev-team-work")
    );
    let cfg = WorkConfig::new(Path::new("/s"), &team);
    assert_eq!(cfg.repo, team.plugin_repo);
    assert_eq!(cfg.branch, team.plugin_branch);
}

#[test]
fn a_work_path_whose_parent_is_missing_is_refused_and_nothing_is_created() {
    // An unmounted disk or a typo in `team.plugin_work`: no folder is made for it.
    let fx = Fx::new();
    let cfg = WorkConfig {
        dir: fx.root.join("unmounted/work"),
        ..fx.cfg()
    };
    let e = open_work(&cfg).unwrap_err();
    assert!(matches!(&e, NoticeKind::WorkUnusable { .. }), "{e:?}");
    assert!(!fx.root.join("unmounted").exists());
    let n = Notice {
        proposal: "P-7".into(),
        kind: e,
    };
    assert!(
        n.text(Lang::En).contains("unmounted/work"),
        "{}",
        n.text(Lang::En)
    );
}

#[test]
fn a_missing_clone_is_made_and_a_dirty_or_moved_one_is_refused_with_one_notice() {
    let fx = Fx::new();
    let w = fx.work();
    assert_eq!(w.local_head().unwrap(), fx.origin_tip());
    write(w.dir(), "notes.txt", "mine\n");
    let e = open_work(&fx.cfg()).unwrap_err();
    assert!(matches!(&e, NoticeKind::WorkDirty { .. }), "{e:?}");
    std::fs::remove_file(w.dir().join("notes.txt")).unwrap();
    fx.git(w.dir(), &["checkout", "-q", "-b", "side"]);
    let e = open_work(&fx.cfg()).unwrap_err();
    assert!(
        matches!(&e, NoticeKind::WorkBranch { found, branch, .. } if found == "side" && branch == "main"),
        "{e:?}"
    );
    let text = Notice {
        proposal: "P-7".into(),
        kind: e,
    }
    .text(Lang::En);
    assert!(text.contains("P-7") && text.contains("side"), "{text}");
}
#[test]
fn a_commit_of_a_landing_that_did_not_land_is_dropped_by_code() {
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    // An interrupted landing whose undo failed (the clone was dirty at start).
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"x\n".to_vec())], "x")
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    w.fast_forward(&c).unwrap();
    write(w.dir(), "notes.txt", "mine\n");
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Pushing, Some(&c)));
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(file.mrs[0].phase, MrPhase::Aborted);
    assert_eq!(w.local_head().unwrap(), c, "the dirty clone was not reset");
    std::fs::remove_file(w.dir().join("notes.txt")).unwrap();
    // The next start's reconcile drops it once the clone is clean.
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(file.mrs[0].phase, MrPhase::Aborted);
}

#[test]
fn reconcile_removes_a_checkout_left_by_an_interrupted_check() {
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let left = fx.scratch().join(".vr-ide-gate-crash");
    std::fs::create_dir(&left).unwrap();
    w.checkout_into(&left.join("tree"), &base).unwrap();
    let mut file = MonitorFile::default();
    assert!(reconcile(&w, &fx.scratch(), &mut file).is_empty());
    assert!(!left.exists());
    assert!(fx.scratch().join("work").is_dir());
    assert_eq!(
        fx.git(w.dir(), &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
}

fn record(n: u32, phase: MrPhase, commit: Option<&Oid>) -> MrRecord {
    MrRecord {
        n,
        proposal: "P-7".into(),
        branch: format!("team-rules/{n}"),
        phase,
        gate_log: String::new(),
        commit: commit.map(|c| c.to_string()),
    }
}

#[test]
fn reconcile_takes_origin_as_the_judge_of_an_interrupted_landing() {
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let files = |t: &str| vec![(SKILL.to_string(), t.as_bytes().to_vec())];

    // MR-1: pushed, then the process died before recording it.
    let c1 = w.commit_files(&base, &files("one\n"), "one").unwrap();
    w.set_rules_branch("team-rules/1", &c1, None).unwrap();
    w.fast_forward(&c1).unwrap();
    fx.git(
        w.dir(),
        &["push", "-q", fx.origin.to_str().unwrap(), "main:main"],
    );
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Pushing, Some(&c1)));
    let n = reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(file.mrs[0].phase, MrPhase::Merged);
    assert_eq!(file.proposals[0].state, ProposalState::Merged);
    assert!(matches!(
        n[..],
        [Notice {
            kind: NoticeKind::ReconcileMerged { mr: 1, .. },
            ..
        }]
    ));
    assert_eq!(w.branch_oid("team-rules/1").unwrap(), None);

    // MR-2: fast-forwarded locally, never pushed.
    let c2 = w.commit_files(&c1, &files("two\n"), "two").unwrap();
    w.set_rules_branch("team-rules/2", &c2, None).unwrap();
    w.fast_forward(&c2).unwrap();
    // MR-3: committed only. MR-4: finished long ago (left alone).
    let c3 = w.commit_files(&c1, &files("three\n"), "three").unwrap();
    w.set_rules_branch("team-rules/3", &c3, None).unwrap();
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(2, MrPhase::Pushing, Some(&c2)));
    file.mrs.push(record(3, MrPhase::Committed, Some(&c3)));
    file.mrs.push(record(4, MrPhase::GateFailed, None));
    let n = reconcile(&w, &fx.scratch(), &mut file);
    let phases: Vec<MrPhase> = file.mrs.iter().map(|m| m.phase).collect();
    assert_eq!(
        phases,
        vec![MrPhase::Aborted, MrPhase::Aborted, MrPhase::GateFailed]
    );
    assert_eq!(file.proposals[0].state, ProposalState::Waiting);
    assert_eq!(n.len(), 2);
    assert_eq!(
        w.local_head().unwrap(),
        c1,
        "the unpushed commit left the branch"
    );
    assert_eq!(fx.origin_tip(), c1);
    assert_eq!(w.branch_oid("team-rules/2").unwrap(), None);
    assert_eq!(w.branch_oid("team-rules/3").unwrap(), None);
    assert!(!w.status().unwrap().dirty);
    assert!(
        reconcile(&w, &fx.scratch(), &mut file).is_empty(),
        "nothing left to settle"
    );
}

#[test]
fn reconcile_settles_nothing_when_origin_cannot_be_fetched() {
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"x\n".to_vec())], "x")
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    std::fs::rename(&fx.origin, fx.root.join("gone.git")).unwrap();
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Committed, Some(&c)));
    let n = reconcile(&w, &fx.scratch(), &mut file);
    assert!(matches!(
        n[..],
        [Notice {
            kind: NoticeKind::Unsettled { mr: 1, .. },
            ..
        }]
    ));
    assert_eq!(file.mrs[0].phase, MrPhase::Committed);
    assert_eq!(w.branch_oid("team-rules/1").unwrap(), Some(c));
}

#[test]
fn the_plugin_check_runs_in_the_checkout_and_reports_its_exit() {
    let fx = Fx::new();
    let tree = fx.root.join("tree");
    write(&tree, CHECK_SCRIPT, CHECK);
    write(&tree, "skills/a.md", "fine\n");
    let ok = fx.check().run(&tree);
    assert!(ok.passed, "{ok:?}");
    assert_eq!(ok.ran, vec!["python3 scripts/check-plugin.py".to_string()]);
    write(&tree, "skills/b.md", "FORBIDDEN\n");
    let bad = fx.check().run(&tree);
    assert!(!bad.passed && bad.tail.contains("checked 1"), "{bad:?}");
    write(&tree, CHECK_SCRIPT, "import time\ntime.sleep(30)\n");
    let slow = PluginCheck {
        timeout: Duration::from_millis(500),
        ..fx.check()
    }
    .run(&tree);
    assert!(!slow.passed && slow.tail.contains("stopped"), "{slow:?}");
    assert!(!tree.join("scripts/__pycache__").exists());
}

#[test]
fn every_notice_has_english_and_vietnamese_text_with_its_values() {
    let kinds = vec![
        NoticeKind::WorkUnusable {
            dir: "/w".into(),
            error: "E1".into(),
        },
        NoticeKind::WorkDirty { dir: "/w".into() },
        NoticeKind::WorkBranch {
            dir: "/w".into(),
            found: "side".into(),
            branch: "main".into(),
        },
        NoticeKind::ReconcileMerged {
            mr: 3,
            commit: "abc".into(),
        },
        NoticeKind::ReconcileAborted { mr: 3 },
        NoticeKind::Unsettled {
            mr: 3,
            error: "E1".into(),
        },
    ];
    for kind in kinds {
        let n = Notice {
            proposal: "P-9".into(),
            kind: kind.clone(),
        };
        let en = n.text(Lang::En);
        let vi = n.text(Lang::Vi);
        for t in [&en, &vi] {
            assert!(
                t.contains("P-9") && !t.contains('{') && !t.contains("mon_apply."),
                "{t}"
            );
        }
        assert_ne!(en, vi, "{kind:?} has a Vietnamese text");
        if matches!(
            kind,
            NoticeKind::WorkUnusable { .. } | NoticeKind::Unsettled { .. }
        ) {
            assert!(en.contains("E1") && vi.contains("E1"));
        }
    }
}

#[path = "mon_apply_m7a_tests.rs"]
mod m7a_landing;
