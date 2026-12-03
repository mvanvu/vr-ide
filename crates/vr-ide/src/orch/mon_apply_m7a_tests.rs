//! Work clone and reconcile behaviours (M7a) judged independently of the first tests, on temp
//! bare repos.

use super::*;

/// Case 5: A missing parent of the work path creates nothing.
#[test]
fn a_missing_parent_creates_nothing() {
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

    // the same commit with a user commit on top: kept by reconcile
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
