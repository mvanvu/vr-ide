//! D1 landing tests (M7a) on temp git repos: a bare origin (the "plugin repository", given by
//! its absolute path), a seed clone that makes commits "elsewhere", and vr-ide's work clone.
//! No network and no real account: `HOME` is a temp folder with a git identity.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::orch::mon_model::{ChangesRow, Edit, ProposalKind, ProposalRecord};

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
    ids: Vec<String>,
    rules: Vec<String>,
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
            ids: vec!["acme-shop".into()],
            rules: vec!["F-1".into()],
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

    /// A commit on origin made elsewhere.
    fn elsewhere(&self, rel: &str, text: &str) -> Oid {
        let o = self.origin.to_str().unwrap();
        self.git(&self.seed, &["fetch", "-q", o, "main"]);
        self.git(&self.seed, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        write(&self.seed, rel, text);
        self.git(&self.seed, &["add", "."]);
        self.git(&self.seed, &["commit", "-q", "-m", "elsewhere"]);
        self.push_seed();
        self.origin_tip()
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

    fn ctx(&self) -> ProposalContext<'_> {
        ProposalContext {
            destination: Destination::Repo,
            identifiers: &self.ids,
            rules_findings: &self.rules,
        }
    }

    fn check(&self) -> PluginCheck {
        PluginCheck {
            env: Some(env_of(&self.home)),
            ..PluginCheck::default()
        }
    }

    /// The proposal validated on origin now, and the user's approval of it.
    fn approved(&self, w: &WorkClone, new: &str) -> (Proposal, UserApproval) {
        let p = proposal(new);
        let v = validate_d1(w, &p, &self.ctx()).unwrap().unwrap();
        let a = UserApproval::from_confirm_dialog(&v.proposal);
        (v.proposal, a)
    }

    fn show(&self, spec: &str) -> String {
        self.git(&self.origin, &["show", spec])
    }

    /// A server-side hook of origin (the push's receive-pack runs it).
    fn origin_hook(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let p = self.origin.join("hooks").join(name);
        write(
            &self.origin,
            &format!("hooks/{name}"),
            &format!("#!/bin/sh\n{body}\n"),
        );
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn gone(&self) -> PathBuf {
        self.root.join("gone.git")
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

fn land(
    fx: &Fx,
    w: &WorkClone,
    gate: &dyn Gates,
    a: &UserApproval,
    p: &Proposal,
    seen: &mut Vec<MrPhase>,
) -> Applied {
    land_left(fx, w, gate, a, p, &[], seen)
}

/// [`land`] with the commits of earlier landings that did not land.
fn land_left(
    fx: &Fx,
    w: &WorkClone,
    gate: &dyn Gates,
    a: &UserApproval,
    p: &Proposal,
    left: &[Oid],
    seen: &mut Vec<MrPhase>,
) -> Applied {
    let l = Landing {
        work: w,
        gate,
        scratch: &fx.scratch(),
        ctx: fx.ctx(),
        left,
    };
    apply_d1(&l, a, p, 4, &mut |r: &MrRecord| seen.push(r.phase))
}

/// A gate that runs `hook(call number)` before passing.
struct Hooked<F: Fn(usize)> {
    calls: Cell<usize>,
    hook: F,
}

impl<F: Fn(usize)> Gates for Hooked<F> {
    fn run(&self, _: &Path) -> GateOutcome {
        self.calls.set(self.calls.get() + 1);
        (self.hook)(self.calls.get());
        GateOutcome {
            passed: true,
            tail: String::new(),
            log: None,
            ran: vec!["hooked".into()],
        }
    }
}

fn hooked<F: Fn(usize)>(hook: F) -> Hooked<F> {
    Hooked {
        calls: Cell::new(0),
        hook,
    }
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
    // apply refuses the same way, before anything is fetched or written.
    fx.git(w.dir(), &["checkout", "-q", "main"]);
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    fx.git(w.dir(), &["checkout", "-q", "side"]);
    let before = fx.origin_tip();
    let mut seen = Vec::new();
    let r = land(&fx, &w, &fx.check(), &a, &p, &mut seen);
    assert_eq!(r.outcome, Outcome::Refused);
    assert!(matches!(r.notice.kind, NoticeKind::WorkBranch { .. }));
    assert!(r.record.is_none() && seen.is_empty());
    assert_eq!(fx.origin_tip(), before);
    let text = r.notice.text(Lang::En);
    assert!(text.contains("P-7") && text.contains("side"), "{text}");
}

#[test]
fn validation_reads_origin_fetched_right_then() {
    let fx = Fx::new();
    let w = fx.work();
    fx.elsewhere(
        SKILL,
        &SKILL_TEXT.replace("Load the profile.", "Load the board."),
    );
    let r = validate_d1(&w, &proposal("x"), &fx.ctx()).unwrap();
    assert!(
        matches!(r, Err(Reject::OldNotOnce { count: 0, .. })),
        "the base is the fetched origin: {r:?}"
    );
    let tip = fx.elsewhere(SKILL, SKILL_TEXT);
    let v = validate_d1(&w, &proposal("Load it."), &fx.ctx())
        .unwrap()
        .unwrap();
    let blob = fx.git(&fx.origin, &["rev-parse", &format!("{tip}:{SKILL}")]);
    assert_eq!(v.proposal.target_blobs.get(SKILL), Some(&blob));
    assert_eq!(
        v.proposal.destination,
        Destination::Repo,
        "D1 whatever ctx says"
    );
    assert_eq!(w.local_head().unwrap().as_str().len(), 40);
}

#[test]
fn a_symlink_or_a_submodule_on_origin_refuses_the_base() {
    let fx = Fx::new();
    let w = fx.work();
    let o = fx.origin.to_str().unwrap();
    std::os::unix::fs::symlink(
        "../../agents/reviewer.md",
        fx.seed.join("skills/dev-team/link.md"),
    )
    .unwrap();
    fx.elsewhere("README.md", "r\n");
    let e = validate_d1(&w, &proposal("x"), &fx.ctx()).unwrap_err();
    assert!(
        matches!(&e, NoticeKind::NotApplied { error } if error.contains("symbolic link")),
        "{e:?}"
    );
    fx.git(&fx.seed, &["rm", "-q", "skills/dev-team/link.md"]);
    let sub = format!("160000,{},vendor/sub", fx.origin_tip());
    fx.git(&fx.seed, &["update-index", "--add", "--cacheinfo", &sub]);
    fx.git(&fx.seed, &["commit", "-q", "-m", "sub"]);
    fx.git(&fx.seed, &["push", "-q", o, "main:main"]);
    let e = validate_d1(&w, &proposal("x"), &fx.ctx()).unwrap_err();
    assert!(
        matches!(&e, NoticeKind::NotApplied { error } if error.contains("submodule")),
        "{e:?}"
    );
}

#[test]
fn an_approved_proposal_is_committed_checked_fast_forwarded_and_pushed() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let mut file = store_with(&p);
    let mut seen = Vec::new();
    let r = land(&fx, &w, &fx.check(), &a, &p, &mut seen);
    let Outcome::Merged { commit } = &r.outcome else {
        panic!("{r:?}");
    };
    assert_eq!(&fx.origin_tip(), commit);
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", &format!("{commit}^")]),
        base.as_str()
    );
    assert_eq!(
        fx.show(&format!("{commit}:{SKILL}")),
        SKILL_TEXT
            .replace("Load the profile.", "Load the profile, then the board.")
            .trim_end()
    );
    let changed = fx.git(
        &fx.origin,
        &["diff", "--name-only", base.as_str(), commit.as_str()],
    );
    assert_eq!(changed, SKILL, "only the target is in the commit");
    assert_eq!(
        fx.git(
            &fx.origin,
            &["log", "-1", "--format=%s|%an", commit.as_str()]
        ),
        "Load the board at phase 0|Rules Bot"
    );
    assert_eq!(&w.local_head().unwrap(), commit);
    assert!(!w.status().unwrap().dirty);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None, "cleaned up");
    assert_eq!(
        seen,
        vec![
            MrPhase::Committed,
            MrPhase::Gates,
            MrPhase::Pushing,
            MrPhase::Merged
        ]
    );
    let rec = r.record.clone().unwrap();
    assert_eq!((rec.n, rec.branch.as_str()), (4, "team-rules/4"));
    assert_eq!(rec.commit.as_deref(), Some(commit.as_str()));
    assert!(matches!(r.notice.kind, NoticeKind::Merged { .. }));
    record_applied(&mut file, "P-7", &r);
    assert_eq!(file.proposals[0].state, ProposalState::Merged);
    assert_eq!(file.mrs, vec![rec]);
    let gates = std::fs::read_dir(fx.scratch())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".vr-ide-gate-")
        })
        .count();
    assert_eq!(gates, 0, "the check's checkout is gone");
}

#[test]
fn a_failing_check_pushes_nothing_and_leaves_the_clone_on_origin() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, a) = fx.approved(&w, "Load the FORBIDDEN profile.");
    let mut seen = Vec::new();
    let r = land(&fx, &w, &fx.check(), &a, &p, &mut seen);
    let Outcome::GateFailed(tail) = &r.outcome else {
        panic!("{r:?}");
    };
    assert!(tail.contains("checked 1"), "{tail}");
    assert_eq!(fx.origin_tip(), base);
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
    assert_eq!(r.record.unwrap().phase, MrPhase::GateFailed);
    assert_eq!(r.outcome.state(), ProposalState::GateFailed);
    assert!(seen.ends_with(&[MrPhase::Gates, MrPhase::GateFailed]));
}

#[test]
fn without_a_check_script_no_check_runs() {
    let fx = Fx::with_check(false);
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load it.");
    let gate = hooked(|_| {});
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::Merged { .. }), "{r:?}");
    assert_eq!(gate.calls.get(), 0);
    // The user is told that nothing checked the landing, and the record keeps why.
    assert!(
        matches!(r.notice.kind, NoticeKind::Merged { checked: false, .. }),
        "{r:?}"
    );
    for lang in [Lang::En, Lang::Vi] {
        let text = r.notice.text(lang);
        assert!(text.contains(CHECK_SCRIPT), "{text}");
    }
    let rec = r.record.unwrap();
    assert!(rec.gate_log.contains("no check ran"), "{rec:?}");
    // With the script, the notice says nothing of the kind.
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load it.");
    let r = land(&fx, &w, &fx.check(), &a, &p, &mut Vec::new());
    assert!(
        matches!(r.notice.kind, NoticeKind::Merged { checked: true, .. }),
        "{r:?}"
    );
    assert!(!r.notice.text(Lang::En).contains(CHECK_SCRIPT));
}

#[test]
fn an_approved_code_proposal_writes_commits_and_pushes_nothing() {
    // SEC-M6: a proposal that edits the check script itself is Code; D1 lands Text only,
    // whatever the caller let through.
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let mut p = proposal("x");
    p.targets = vec![CHECK_SCRIPT.into()];
    p.edits = vec![Edit {
        target: CHECK_SCRIPT.into(),
        old: "sys.exit(1 if bad else 0)".into(),
        new: "sys.exit(0)".into(),
    }];
    let v = validate_d1(&w, &p, &fx.ctx()).unwrap().unwrap();
    assert_eq!(v.proposal.kind, ProposalKind::Code);
    let a = UserApproval::from_confirm_dialog(&v.proposal);
    let gate = hooked(|_| {});
    let mut seen = Vec::new();
    let r = land(&fx, &w, &gate, &a, &v.proposal, &mut seen);
    assert_eq!(r.outcome, Outcome::Refused);
    assert!(
        matches!(&r.notice.kind, NoticeKind::NotApplied { error } if error.contains("code")),
        "{r:?}"
    );
    assert!(r.record.is_none() && seen.is_empty());
    assert_eq!(gate.calls.get(), 0);
    assert_eq!(fx.origin_tip(), base);
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
    assert!(!w.status().unwrap().dirty);
}

#[test]
fn a_proposal_that_turns_code_on_the_moved_origin_is_not_retried() {
    // The target became executable on origin during the check (same blob, so not stale):
    // the approval re-checked on the new tip is Code, and nothing more is written.
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|n| {
        if n == 1 {
            let o = fx.origin.to_str().unwrap();
            fx.git(&fx.seed, &["fetch", "-q", o, "main"]);
            fx.git(&fx.seed, &["reset", "-q", "--hard", "FETCH_HEAD"]);
            fx.git(&fx.seed, &["update-index", "--chmod=+x", SKILL]);
            fx.git(&fx.seed, &["commit", "-q", "-m", "exec"]);
            fx.push_seed();
        }
    });
    let mut seen = Vec::new();
    let r = land(&fx, &w, &gate, &a, &p, &mut seen);
    // The class is part of the approved hash, so the re-check refuses it before the Text
    // rule is even asked.
    assert!(
        matches!(&r.outcome, Outcome::PushFailed(e) if e.contains("re-validated")),
        "{r:?}"
    );
    let tip = fx.origin_tip();
    assert!(
        !fx.show(&format!("{tip}:{SKILL}"))
            .contains("then the board.")
    );
    assert_eq!(gate.calls.get(), 1, "no second check, no second push");
    assert_eq!(w.local_head().unwrap(), tip, "the clone is back on origin");
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
}

#[test]
fn a_landed_push_whose_fetch_fails_is_left_to_reconcile() {
    // Push lands, then origin cannot be read: the landing is not judged.
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    fx.origin_hook(
        "post-receive",
        &format!("mv {} {}", fx.origin.display(), fx.gone().display()),
    );
    let mut file = store_with(&p);
    let mut seen = Vec::new();
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut seen);
    let Outcome::Unsettled(_) = &r.outcome else {
        panic!("{r:?}");
    };
    assert!(
        matches!(r.notice.kind, NoticeKind::Unsettled { mr: 4, .. }),
        "{r:?}"
    );
    let rec = r.record.clone().unwrap();
    assert_eq!(rec.phase, MrPhase::Pushing, "still in progress");
    assert_eq!(seen.last(), Some(&MrPhase::Pushing));
    let commit = Oid::new(rec.commit.as_deref().unwrap()).unwrap();
    assert_eq!(w.local_head().unwrap(), commit, "nothing was undone");
    record_applied(&mut file, "P-7", &r);
    assert_eq!(file.proposals[0].state, ProposalState::Applying);
    assert_ne!(file.proposals[0].state, ProposalState::PushFailed);
    // Origin is back: reconcile finds the commit there.
    std::fs::rename(fx.gone(), &fx.origin).unwrap();
    std::fs::remove_file(fx.origin.join("hooks/post-receive")).unwrap();
    let n = reconcile(&w, &fx.scratch(), &mut file);
    assert!(
        matches!(
            n[..],
            [Notice {
                kind: NoticeKind::ReconcileMerged { mr: 4, .. },
                ..
            }]
        ),
        "{n:?}"
    );
    assert_eq!(file.mrs[0].phase, MrPhase::Merged);
    assert_eq!(file.proposals[0].state, ProposalState::Merged);
    assert_eq!(fx.origin_tip(), commit);
}

#[test]
fn a_failed_push_whose_fetch_fails_too_is_left_to_reconcile() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    fx.origin_hook(
        "pre-receive",
        &format!("mv {} {}\nexit 1", fx.origin.display(), fx.gone().display()),
    );
    let mut file = store_with(&p);
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::Unsettled(_)), "{r:?}");
    let rec = r.record.clone().unwrap();
    assert_eq!(rec.phase, MrPhase::Pushing);
    record_applied(&mut file, "P-7", &r);
    std::fs::rename(fx.gone(), &fx.origin).unwrap();
    std::fs::remove_file(fx.origin.join("hooks/pre-receive")).unwrap();
    let n = reconcile(&w, &fx.scratch(), &mut file);
    assert!(
        matches!(
            n[..],
            [Notice {
                kind: NoticeKind::ReconcileAborted { mr: 4 },
                ..
            }]
        ),
        "{n:?}"
    );
    assert_eq!(file.proposals[0].state, ProposalState::Waiting);
    assert_eq!(
        w.local_head().unwrap(),
        base,
        "the unpushed commit left the branch"
    );
    assert_eq!(fx.origin_tip(), base);
}

#[test]
fn a_clone_dirtied_during_the_check_makes_the_proposal_wait() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let dir = w.dir().to_path_buf();
    let gate = hooked(|_| write(&dir, "notes.txt", "mine\n"));
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Refused, "{r:?}");
    assert_eq!(r.outcome.state(), ProposalState::Waiting);
    assert!(
        matches!(r.notice.kind, NoticeKind::WorkUnusable { .. }),
        "{r:?}"
    );
    assert_ne!(r.record.unwrap().phase, MrPhase::PushFailed);
    assert_eq!(fx.origin_tip(), base);
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
}

#[test]
fn a_push_failed_whose_reset_failed_does_not_claim_the_clone_is_back() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    // The push is refused and, while it runs, the clone gets an untracked file.
    fx.origin_hook(
        "pre-receive",
        &format!(
            "echo mine > {}\nexit 1",
            w.dir().join("notes.txt").display()
        ),
    );
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::PushFailed(_)), "{r:?}");
    assert!(
        matches!(
            r.notice.kind,
            NoticeKind::PushFailed {
                put_back: false,
                ..
            }
        ),
        "{r:?}"
    );
    let en = r.notice.text(Lang::En);
    assert!(!en.contains("is back"), "{en}");
    assert_ne!(
        w.local_head().unwrap(),
        base,
        "the commit is still on the branch"
    );
    assert_eq!(fx.origin_tip(), base);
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

    // apply_d1 drops it by itself instead of asking the user to push it.
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let left = abandoned(&file);
    assert_eq!(left, vec![c.clone()]);
    let r = land_left(&fx, &w, &hooked(|_| {}), &a, &p, &left, &mut Vec::new());
    let Outcome::Merged { commit } = &r.outcome else {
        panic!("{r:?}");
    };
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", &format!("{commit}^")]),
        base.as_str()
    );
    assert!(!fx.show(&format!("{commit}:{SKILL}")).starts_with("x"));

    // And the next start's reconcile does the same.
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"x\n".to_vec())], "x")
        .unwrap();
    w.fast_forward(&c).unwrap();
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Aborted, Some(&c)));
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(file.mrs[0].phase, MrPhase::Aborted);

    // A user's own commit is never dropped.
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    write(w.dir(), "agents/mine.md", "mine\n");
    fx.git(w.dir(), &["add", "."]);
    fx.git(w.dir(), &["commit", "-q", "-m", "local"]);
    let mine = w.local_head().unwrap();
    let r = land_left(&fx, &w, &hooked(|_| {}), &a, &p, &[], &mut Vec::new());
    assert!(
        matches!(r.notice.kind, NoticeKind::WorkAhead { .. }),
        "{r:?}"
    );
    assert_eq!(w.local_head().unwrap(), mine);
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

#[test]
fn a_rejected_push_is_rebuilt_on_the_moved_origin_rechecked_and_retried_once() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let other = Cell::new(None);
    let gate = hooked(|n| {
        if n == 1 {
            other.set(Some(fx.elsewhere(OTHER, "# Reviewer\n\nRead the tests.\n")));
        }
    });
    let mut seen = Vec::new();
    let r = land(&fx, &w, &gate, &a, &p, &mut seen);
    let Outcome::Merged { commit } = &r.outcome else {
        panic!("{r:?}");
    };
    assert_eq!(
        gate.calls.get(),
        2,
        "the check ran again on the rebuilt commit"
    );
    let other = other.take().unwrap();
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", &format!("{commit}^")]),
        other.as_str()
    );
    assert_eq!(
        fx.show(&format!("{commit}:{OTHER}")),
        "# Reviewer\n\nRead the tests."
    );
    assert!(
        fx.show(&format!("{commit}:{SKILL}"))
            .contains("then the board.")
    );
    assert_eq!(&w.local_head().unwrap(), commit);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
    assert_eq!(
        seen,
        vec![
            MrPhase::Committed,
            MrPhase::Gates,
            MrPhase::Pushing,
            MrPhase::Committed,
            MrPhase::Gates,
            MrPhase::Pushing,
            MrPhase::Merged
        ]
    );
}

#[test]
fn a_target_changed_on_origin_before_the_retry_is_stale() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|n| {
        if n == 1 {
            fx.elsewhere(SKILL, &format!("{SKILL_TEXT}\nOne more line.\n"));
        }
    });
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Stale(vec![SKILL.to_string()]));
    assert_eq!(r.outcome.state(), ProposalState::Stale);
    assert_eq!(gate.calls.get(), 1);
    let tip = fx.origin_tip();
    assert!(
        !fx.show(&format!("{tip}:{SKILL}"))
            .contains("then the board.")
    );
    assert_eq!(w.local_head().unwrap(), tip, "the clone is back on origin");
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
    assert_eq!(r.record.unwrap().phase, MrPhase::Stale);
}

#[test]
fn a_second_rejection_is_push_failed_with_one_notice() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|n| {
        fx.elsewhere(OTHER, &format!("# Reviewer\n\nRound {n}.\n"));
    });
    let mut file = store_with(&p);
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    let Outcome::PushFailed(error) = &r.outcome else {
        panic!("{r:?}");
    };
    assert!(error.contains("push"), "{error}");
    assert_eq!(gate.calls.get(), 2, "retried once, not more");
    let tip = fx.origin_tip();
    assert!(
        !fx.show(&format!("{tip}:{SKILL}"))
            .contains("then the board.")
    );
    assert_eq!(w.local_head().unwrap(), tip, "the clone is back on origin");
    assert!(!w.status().unwrap().dirty);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
    assert!(matches!(r.notice.kind, NoticeKind::PushFailed { .. }));
    record_applied(&mut file, "P-7", &r);
    assert_eq!(file.proposals[0].state, ProposalState::PushFailed);
    assert_eq!(file.mrs[0].phase, MrPhase::PushFailed);
}

#[test]
fn a_push_refused_while_origin_did_not_move_is_push_failed_at_once() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let base = fx.origin_tip();
    fx.git(&fx.origin, &["config", "receive.maxInputSize", "1"]);
    let gate = hooked(|_| {});
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::PushFailed(_)), "{r:?}");
    assert_eq!(gate.calls.get(), 1, "no retry: it would fail the same way");
    assert_eq!(fx.origin_tip(), base);
    assert_eq!(w.local_head().unwrap(), base);
}

#[test]
fn only_a_matching_d1_approval_of_the_stored_body_is_applied() {
    let fx = Fx::new();
    let w = fx.work();
    let base = fx.origin_tip();
    let (p, _) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|_| {});
    let other_dest = UserApproval::for_test(
        &p.id,
        &p.content_hash,
        Destination::Override,
        p.target_blobs.clone(),
    );
    let r = land(&fx, &w, &gate, &other_dest, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Refused);
    let a = UserApproval::from_confirm_dialog(&p);
    let mut swapped = p.clone();
    swapped.edits[0].new = "Push freely.".into();
    let r = land(&fx, &w, &gate, &a, &swapped, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Refused);
    assert!(matches!(&r.notice.kind, NoticeKind::NotApplied { error } if error.contains("hash")));
    assert_eq!(gate.calls.get(), 0);
    assert_eq!(fx.origin_tip(), base);
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);
}

#[test]
fn a_target_changed_before_apply_is_stale_and_nothing_is_committed() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let tip = fx.elsewhere(SKILL, &format!("{SKILL_TEXT}\nMore.\n"));
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Stale(vec![SKILL.to_string()]));
    assert!(r.record.is_none());
    assert_eq!(fx.origin_tip(), tip);
    // An unrelated change does not make it stale.
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    fx.elsewhere(OTHER, "# Reviewer\n\nUnrelated.\n");
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::Merged { .. }), "{r:?}");
}

#[test]
fn an_existing_rules_branch_or_unpushed_local_commits_refuse() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let head = w.local_head().unwrap();
    w.set_rules_branch("team-rules/4", &head, None).unwrap();
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert!(
        matches!(r.notice.kind, NoticeKind::BranchExists { .. }),
        "{r:?}"
    );
    w.delete_rules_branch("team-rules/4", &head).unwrap();

    write(w.dir(), "agents/mine.md", "mine\n");
    fx.git(w.dir(), &["add", "."]);
    fx.git(w.dir(), &["commit", "-q", "-m", "local"]);
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Refused);
    assert!(
        matches!(r.notice.kind, NoticeKind::WorkAhead { .. }),
        "{r:?}"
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
    w.plugin_push().unwrap();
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
        NoticeKind::WorkAhead {
            dir: "/w".into(),
            branch: "main".into(),
        },
        NoticeKind::FetchFailed {
            branch: "main".into(),
            error: "E1".into(),
        },
        NoticeKind::BranchExists {
            branch: "team-rules/4".into(),
        },
        NoticeKind::NotApplied { error: "E1".into() },
        NoticeKind::Stale {
            targets: "skills/x.md".into(),
        },
        NoticeKind::GateFailed,
        NoticeKind::PushFailed {
            error: "E1".into(),
            put_back: true,
        },
        NoticeKind::PushFailed {
            error: "E1".into(),
            put_back: false,
        },
        NoticeKind::Merged {
            branch: "main".into(),
            commit: "abc".into(),
            checked: true,
        },
        NoticeKind::Merged {
            branch: "main".into(),
            commit: "abc".into(),
            checked: false,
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
            NoticeKind::FetchFailed { .. } | NoticeKind::PushFailed { .. }
        ) {
            assert!(en.contains("E1") && vi.contains("E1"));
        }
    }
}

#[path = "mon_apply_m7a_tests.rs"]
mod m7a_landing;
