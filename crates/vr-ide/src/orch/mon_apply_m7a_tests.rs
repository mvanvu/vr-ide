//! D1 landing behaviours (M7a) judged independently of the first tests, on temp bare repos.

use super::*;

fn clone_refs(fx: &Fx, w: &WorkClone) -> String {
    fx.git(
        w.dir(),
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
}

fn count_commits(fx: &Fx, w: &WorkClone) -> String {
    fx.git(w.dir(), &["rev-list", "--all", "--count"])
}

/// Case 3: A Code proposal, or one touching the check script, is never written, committed or pushed.
#[test]
fn a_code_proposal_is_never_written_committed_or_pushed() {
    for (name, target, old, new) in [
        (
            "check script",
            CHECK_SCRIPT,
            "sys.exit(1 if bad else 0)",
            "sys.exit(0)",
        ),
        ("outside skills/agents", "docs/notes.md", "alpha", "beta"),
    ] {
        let fx = Fx::new();
        fx.elsewhere("docs/notes.md", "alpha\n");
        let w = fx.work();
        let base = fx.origin_tip();
        let mut p = proposal("x");
        p.targets = vec![target.into()];
        p.edits = vec![Edit {
            target: target.into(),
            old: old.into(),
            new: new.into(),
        }];
        let v = validate_d1(&w, &p, &fx.ctx()).unwrap().unwrap();
        assert_eq!(v.proposal.kind, ProposalKind::Code, "{name}");
        let a = UserApproval::from_confirm_dialog(&v.proposal);
        let refs_before = clone_refs(&fx, &w);
        let commits_before = count_commits(&fx, &w);
        let script_before = fx.show(&format!("{base}:{CHECK_SCRIPT}"));
        let gate = hooked(|_| {});
        let mut seen = Vec::new();
        let r = land(&fx, &w, &gate, &a, &v.proposal, &mut seen);
        assert_eq!(r.outcome, Outcome::Refused, "{name}: {r:?}");
        assert!(r.record.is_none() && seen.is_empty(), "{name}");
        assert_eq!(gate.calls.get(), 0, "{name}: the gate must not run");
        assert_eq!(fx.origin_tip(), base, "{name}: origin untouched");
        assert_eq!(w.local_head().unwrap(), base, "{name}");
        assert_eq!(clone_refs(&fx, &w), refs_before, "{name}: no branch made");
        assert_eq!(count_commits(&fx, &w), commits_before, "{name}: no commit");
        assert!(!w.status().unwrap().dirty, "{name}: nothing written");
        assert_eq!(
            std::fs::read_to_string(w.dir().join(CHECK_SCRIPT)).unwrap(),
            CHECK,
            "{name}: the check script is byte-identical in the clone"
        );
        assert_eq!(
            fx.show(&format!("{base}:{CHECK_SCRIPT}")),
            script_before,
            "{name}"
        );
        assert_eq!(
            std::fs::read_to_string(w.dir().join("docs/notes.md")).unwrap(),
            "alpha\n",
            "{name}"
        );
    }
}

/// Case 4: Retry matrix: moved elsewhere -> one retry; target changed -> stale; two rejections ->
/// push-failed with exactly one notice.
#[test]
fn origin_moved_retries_once_target_changed_is_stale_two_rejections_push_failed() {
    // moved, target untouched: lands on the new tip after exactly one retry
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let moved = Cell::new(None);
    let gate = hooked(|n| {
        if n == 1 {
            moved.set(Some(fx.elsewhere(OTHER, "# Reviewer\n\nElsewhere.\n")));
        }
    });
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    let Outcome::Merged { commit } = &r.outcome else {
        panic!("{r:?}");
    };
    assert_eq!(gate.calls.get(), 2);
    assert_eq!(
        fx.git(&fx.origin, &["rev-parse", &format!("{commit}^")]),
        moved.take().unwrap().as_str()
    );
    assert_eq!(&fx.origin_tip(), commit);

    // target changed on origin: stale, nothing pushed
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|n| {
        if n == 1 {
            fx.elsewhere(SKILL, &format!("{SKILL_TEXT}\nExtra.\n"));
        }
    });
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert_eq!(r.outcome, Outcome::Stale(vec![SKILL.to_string()]));
    assert_eq!(gate.calls.get(), 1);
    assert_eq!(w.local_head().unwrap(), fx.origin_tip());
    assert_eq!(w.branch_oid("team-rules/4").unwrap(), None);

    // origin moves on every attempt: second rejection is push-failed, one notice
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let gate = hooked(|n| {
        fx.elsewhere(OTHER, &format!("# Reviewer\n\nRound {n}.\n"));
    });
    let mut file = store_with(&p);
    let r = land(&fx, &w, &gate, &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::PushFailed(_)), "{r:?}");
    assert_eq!(gate.calls.get(), 2, "exactly one retry");
    assert!(matches!(r.notice.kind, NoticeKind::PushFailed { .. }));
    record_applied(&mut file, "P-7", &r);
    assert_eq!(file.proposals[0].state, ProposalState::PushFailed);
    let tip = fx.origin_tip();
    assert!(
        !fx.show(&format!("{tip}:{SKILL}"))
            .contains("then the board.")
    );
}

/// Case 5: Dirty clone / wrong branch: refused with one notice, nothing written. A missing parent of
/// the work path creates nothing.
#[test]
fn dirty_or_wrong_branch_refused_and_a_missing_parent_creates_nothing() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let base = fx.origin_tip();
    for (name, dirty) in [("dirty", true), ("wrong branch", false)] {
        if dirty {
            write(w.dir(), "notes.txt", "mine\n");
        } else {
            fx.git(w.dir(), &["checkout", "-q", "-b", "side"]);
        }
        let refs = clone_refs(&fx, &w);
        let mut seen = Vec::new();
        let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut seen);
        assert_eq!(r.outcome, Outcome::Refused, "{name}: {r:?}");
        if dirty {
            assert!(
                matches!(r.notice.kind, NoticeKind::WorkDirty { .. }),
                "{name}: {r:?}"
            );
        } else {
            assert!(
                matches!(r.notice.kind, NoticeKind::WorkBranch { .. }),
                "{name}: {r:?}"
            );
        }
        assert!(r.record.is_none() && seen.is_empty(), "{name}");
        assert_eq!(clone_refs(&fx, &w), refs, "{name}: no rules branch");
        assert_eq!(fx.origin_tip(), base, "{name}");
        if dirty {
            std::fs::remove_file(w.dir().join("notes.txt")).unwrap();
        } else {
            fx.git(w.dir(), &["checkout", "-q", "main"]);
        }
    }

    // missing parent: nothing is created, no clone, no folder
    let fx = Fx::new();
    let mut cfg = fx.cfg();
    cfg.dir = fx.root.join("not-mounted/team/work");
    let before: Vec<_> = std::fs::read_dir(&fx.root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let e = open_work(&cfg).unwrap_err();
    assert!(matches!(e, NoticeKind::WorkUnusable { .. }), "{e:?}");
    assert!(
        !fx.root.join("not-mounted").exists(),
        "the parent was created"
    );
    let after: Vec<_> = std::fs::read_dir(&fx.root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after);
    // and one level up (parent exists, grandparent missing) is also not created
    cfg.dir = fx.root.join("state/team/deeper/work");
    assert!(open_work(&cfg).is_err());
    assert!(!fx.root.join("state/team/deeper").exists());
}

/// Case 6: Push succeeds but the fetch after it fails: the record stays Pushing; reconcile then
/// marks it merged from origin.
#[test]
fn push_landed_but_read_back_failed_stays_pushing_then_reconcile_merges() {
    let fx = Fx::new();
    let w = fx.work();
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    // After origin has accepted the push its folder is moved away, so the read-back fails.
    fx.origin_hook(
        "post-receive",
        &format!("mv {} {}", fx.origin.display(), fx.gone().display()),
    );
    let mut file = store_with(&p);
    let r = land(&fx, &w, &hooked(|_| {}), &a, &p, &mut Vec::new());
    assert!(matches!(r.outcome, Outcome::Unsettled(_)), "{r:?}");
    record_applied(&mut file, "P-7", &r);
    assert_eq!(file.mrs.len(), 1);
    assert_eq!(file.mrs[0].phase, MrPhase::Pushing);
    assert_ne!(file.proposals[0].state, ProposalState::PushFailed);
    let commit = Oid::new(file.mrs[0].commit.as_deref().unwrap()).unwrap();
    // origin comes back; the commit is on it (the push did land)
    std::fs::rename(fx.gone(), &fx.origin).unwrap();
    std::fs::remove_file(fx.origin.join("hooks/post-receive")).unwrap();
    assert_eq!(fx.origin_tip(), commit);
    let n = reconcile(&w, &fx.scratch(), &mut file);
    assert!(matches!(
        n[..],
        [Notice {
            kind: NoticeKind::ReconcileMerged { .. },
            ..
        }]
    ));
    assert_eq!(file.mrs[0].phase, MrPhase::Merged);
    assert_eq!(file.proposals[0].state, ProposalState::Merged);
}

/// Case 7: Leftover gate checkouts: a real folder is removed, a symlink with that name is left in
/// place (and its target untouched).
#[test]
fn reconcile_removes_a_gate_leftover_folder_and_leaves_a_symlink() {
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let scratch = fx.scratch();
    let left = scratch.join(".vr-ide-gate-crash");
    std::fs::create_dir(&left).unwrap();
    w.checkout_into(&left.join("tree"), &base).unwrap();
    let elsewhere = fx.root.join("elsewhere");
    write(&elsewhere, "keep.txt", "precious\n");
    let link = scratch.join(".vr-ide-gate-link");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    let mut file = MonitorFile::default();
    reconcile(&w, &scratch, &mut file);
    assert!(!left.exists(), "the real leftover folder is removed");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the symlink is left in place"
    );
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("keep.txt")).unwrap(),
        "precious\n",
        "its target is untouched"
    );
    assert!(scratch.join("work").is_dir());
}

/// Case 7: An abandoned vr-ide commit is dropped; a user commit on top of it is kept
/// (reviewer note a: the case with `left = [c]` and a user commit on top of `c`).
#[test]
fn an_abandoned_commit_is_dropped_but_a_user_commit_on_top_of_it_is_kept() {
    // abandoned vr-ide commit alone: dropped by reconcile
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"x\n".to_vec())], "x")
        .unwrap();
    w.fast_forward(&c).unwrap();
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Aborted, Some(&c)));
    assert_eq!(abandoned(&file), vec![c.clone()]);
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(
        w.local_head().unwrap(),
        base,
        "the abandoned commit is dropped"
    );

    // the same commit with a user commit on top: kept, by reconcile and by apply_d1
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"x\n".to_vec())], "x")
        .unwrap();
    w.fast_forward(&c).unwrap();
    write(w.dir(), "agents/mine.md", "mine\n");
    fx.git(w.dir(), &["add", "."]);
    fx.git(w.dir(), &["commit", "-q", "-m", "user commit"]);
    let mine = w.local_head().unwrap();
    assert_ne!(mine, c);
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Aborted, Some(&c)));
    let left = abandoned(&file);
    assert_eq!(left, vec![c.clone()]);
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(
        w.local_head().unwrap(),
        mine,
        "reconcile kept the user commit"
    );
    let (p, a) = fx.approved(&w, "Load the profile, then the board.");
    let origin_before = fx.origin_tip();
    let r = land_left(&fx, &w, &hooked(|_| {}), &a, &p, &left, &mut Vec::new());
    assert!(
        matches!(r.notice.kind, NoticeKind::WorkAhead { .. }),
        "the user's commit makes the clone ahead: {r:?}"
    );
    assert_eq!(
        w.local_head().unwrap(),
        mine,
        "apply_d1 kept the user commit"
    );
    assert_eq!(
        fx.git(
            w.dir(),
            &["merge-base", "--is-ancestor", c.as_str(), mine.as_str()]
        ),
        ""
    );
    assert_eq!(
        fx.origin_tip(),
        origin_before,
        "the user's commit was not pushed"
    );
    assert!(
        !fx.show(&format!("{}:agents", fx.origin_tip()))
            .contains("mine.md")
    );

    // a still-Pushing record whose commit never landed, user commit on top: Aborted, but the
    // branch is not reset
    let fx = Fx::new();
    let w = fx.work();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[(SKILL.to_string(), b"y\n".to_vec())], "y")
        .unwrap();
    w.fast_forward(&c).unwrap();
    write(w.dir(), "agents/mine.md", "mine\n");
    fx.git(w.dir(), &["add", "."]);
    fx.git(w.dir(), &["commit", "-q", "-m", "user commit"]);
    let mine = w.local_head().unwrap();
    let mut file = store_with(&proposal("x"));
    file.mrs.push(record(1, MrPhase::Pushing, Some(&c)));
    reconcile(&w, &fx.scratch(), &mut file);
    assert_eq!(file.mrs[0].phase, MrPhase::Aborted);
    assert_eq!(w.local_head().unwrap(), mine, "the user commit survived");
}
