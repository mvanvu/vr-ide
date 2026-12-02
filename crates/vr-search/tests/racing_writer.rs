//! `apply_replace` against a writer rewriting the same file must never lose a write.

use std::fs;
use std::time::Duration;

const STEP: Duration = Duration::from_micros(400);

use vr_core::testutil::{
    RacingWriter, WriterMode, assert_exchange_proofs_known, assert_no_lost_write,
    assert_no_lost_write_swapping, sweep_offsets, timed,
};
use vr_search::{Query, apply_replace, plan_replace};

const INITIAL: &[u8] = b"foo one\nbar\nfoo two\n";
const OURS: &[u8] = b"BAR one\nbar\nBAR two\n";

fn query() -> Query {
    Query {
        pattern: "foo".into(),
        regex: false,
        case_sensitive: true,
        whole_word: false,
    }
}

#[test]
fn apply_replace_never_loses_a_concurrent_write() {
    let (mut ok_count, mut err_count) = (0, 0);
    for mode in [WriterMode::InPlace, WriterMode::TempRename] {
        for offset in sweep_offsets(20, STEP) {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let file = root.join("victim.txt");
            fs::write(&file, INITIAL).unwrap();
            let previews = plan_replace(root, &query(), "BAR", std::slice::from_ref(&file));
            assert!(previews[0].error.is_none());
            let writer =
                RacingWriter::start_after(offset, &file, mode, Duration::from_millis(3), 4);
            let (result, run) = timed(
                || apply_replace(&previews, std::slice::from_ref(&file)),
                |r| r[0].1.is_ok(),
            );
            let versions = writer.stop();
            assert_exchange_proofs_known(root, &versions);
            let final_bytes = fs::read(&file).unwrap();
            // The conflict copy a refused replace names, if any.
            let kept: Vec<Vec<u8>> = result[0]
                .1
                .as_ref()
                .err()
                .and_then(|e| {
                    let msg = e.to_string();
                    msg.rsplit_once(" kept at ")
                        .map(|(_, at)| fs::read(at).unwrap())
                })
                .into_iter()
                .collect();
            assert_no_lost_write_swapping(INITIAL, &final_bytes, OURS, &versions, run, &kept);
            if run.ok {
                ok_count += 1
            } else {
                err_count += 1
            }
        }
    }
    eprintln!("apply_replace: ok={ok_count} refused={err_count}");
}

#[test]
fn apply_replace_without_a_writer_writes_ours() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("victim.txt");
    fs::write(&file, INITIAL).unwrap();
    let previews = plan_replace(root, &query(), "BAR", std::slice::from_ref(&file));
    let (_, run) = timed(
        || apply_replace(&previews, std::slice::from_ref(&file)),
        |r| r[0].1.is_ok(),
    );
    assert!(run.ok);
    assert_no_lost_write(INITIAL, &fs::read(&file).unwrap(), OURS, &[], run);
}

// ---- the retired fence's cases (S12) -------------------------------------------------------
//
// Which machine a search or replace runs on is vr-ide's per-place decision: an SSH place
// searches on its server (`remote_search_tests::remote_search_ssh_active_finds_only_server_and_
// opens_server_file`) and replace is LOCAL only (`place_tests::local_only_refused_when_ssh_active`,
// `remote_search_tests::remote_search_replace_on_server_results_refused_once_writes_nothing`).
// What stays in vr-search is the root containment of a replace, always applied: a link must not
// carry a preview or a write out of the folder it was planned in.

mod root_containment {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;
    use std::time::SystemTime;

    use vr_search::{Query, SearchMsg, apply_replace, plan_replace, plan_replace_roots};

    type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

    /// Everything under `root`, the folder's own mtime included (a temp file created and
    /// removed again changes it).
    fn snapshot(root: &Path) -> Snapshot {
        fn walk(dir: &Path, out: &mut Snapshot) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                let m = fs::symlink_metadata(&p).unwrap();
                let content = if m.is_file() {
                    fs::read(&p).unwrap()
                } else {
                    Vec::new()
                };
                out.insert(p.clone(), (m.len(), m.modified().unwrap(), content));
                if m.is_dir() {
                    walk(&p, out);
                }
            }
        }
        let mut out = Snapshot::new();
        let m = fs::metadata(root).unwrap();
        out.insert(root.to_path_buf(), (0, m.modified().unwrap(), Vec::new()));
        walk(root, &mut out);
        out
    }

    fn query() -> Query {
        Query {
            pattern: "foo".into(),
            regex: false,
            case_sensitive: true,
            whole_word: false,
        }
    }

    /// `state/` (the folder a replace is planned in) and `project/` beside it, outside it.
    struct Fx {
        _dir: tempfile::TempDir,
        state: PathBuf,
        outside: PathBuf,
    }

    fn fixture() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let state = root.join("state");
        let outside = root.join("project");
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(outside.join("sub")).unwrap();
        fs::write(outside.join("a.txt"), "foo outside a\n").unwrap();
        fs::write(outside.join("sub/b.txt"), "foo outside b\n").unwrap();
        Fx {
            _dir: dir,
            state,
            outside,
        }
    }

    /// Ports `replace_preview_through_a_folder_link_is_refused_before_reading` and
    /// `replace_preview_refuses_decoy_files`: files reached through a folder link that leads
    /// out of the root, or named outside it, get no preview and no hunks.
    #[test]
    fn replace_preview_refuses_files_outside_the_root() {
        let fx = fixture();
        let link = fx.state.join("link");
        symlink(&fx.outside, &link).unwrap();
        let files = [PathBuf::from("a.txt"), PathBuf::from("sub/b.txt")];
        let absolute: Vec<PathBuf> = files.iter().map(|f| link.join(f)).collect();
        let named: Vec<PathBuf> = files.iter().map(|f| fx.outside.join(f)).collect();
        for preview in [
            plan_replace(&fx.state, &query(), "bar", &absolute),
            plan_replace_roots(std::slice::from_ref(&fx.state), &query(), "bar", &absolute),
            plan_replace_roots(std::slice::from_ref(&fx.state), &query(), "bar", &named),
        ] {
            assert_eq!(preview.len(), 2);
            for p in &preview {
                let err = p.error.clone().unwrap_or_default();
                assert!(err.contains("not a file inside the project"), "{preview:?}");
                assert!(p.hunks.is_empty());
            }
        }
    }

    /// Ports `replace_refuses_decoy_files` and
    /// `replace_through_a_link_in_an_allowed_dir_is_refused`: a confirmed file whose link was
    /// turned to lead out of the root after the preview is not written, nor anything beside it.
    #[test]
    fn replace_refuses_a_file_whose_link_now_leads_out_of_the_root() {
        let fx = fixture();
        fs::write(fx.state.join("own.txt"), "foo own\n").unwrap();
        let link = fx.state.join("a-link.txt");
        symlink(fx.state.join("own.txt"), &link).unwrap();
        let preview = plan_replace(&fx.state, &query(), "bar", std::slice::from_ref(&link));
        assert!(preview[0].error.is_none(), "{preview:?}");
        // The link now leads out of the root, to a file with the same bytes.
        fs::remove_file(&link).unwrap();
        fs::write(fx.outside.join("a.txt"), "foo own\n").unwrap();
        symlink(fx.outside.join("a.txt"), &link).unwrap();
        let before = snapshot(&fx.outside);
        let state_before = snapshot(&fx.state);
        let results = apply_replace(&preview, std::slice::from_ref(&link));
        let e = results[0].1.as_ref().expect_err("refused");
        assert!(
            e.to_string().contains("not a file inside the project"),
            "{e}"
        );
        assert_eq!(
            snapshot(&fx.outside),
            before,
            "the outside file is unchanged"
        );
        assert_eq!(snapshot(&fx.state), state_before, "no temp file was left");
    }

    /// Ports `search_and_replace_keep_working_inside_allowed_dirs`,
    /// `project_search_refuses_decoy_roots` and `project_search_refuses_a_root_that_links_out`
    /// (their place half is vr-ide's, see above): search and replace inside a root work, and
    /// a root that cannot be read is reported while the others are searched.
    #[test]
    fn search_and_replace_keep_working_inside_the_root() {
        let fx = fixture();
        let own = fx.state.join("own.toml");
        fs::write(&own, "foo = 1\n").unwrap();
        let (tx, rx) = mpsc::channel();
        vr_search::search_roots(
            &[fx.state.join("missing"), fx.outside.clone()],
            &query(),
            Arc::new(AtomicBool::new(false)),
            tx,
        )
        .join()
        .unwrap();
        let (mut found, mut errors, mut files) = (Vec::new(), Vec::new(), 0);
        for msg in rx {
            match msg {
                SearchMsg::Batch(b) => found.extend(b),
                SearchMsg::Error(e) => errors.push(e),
                SearchMsg::Done { files: n, .. } => files = n,
            }
        }
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("missing"), "{errors:?}");
        assert_eq!((found.len(), files), (2, 2), "{found:?}");

        let preview = plan_replace(&fx.state, &query(), "bar", &[PathBuf::from("own.toml")]);
        let results = apply_replace(&preview, std::slice::from_ref(&own));
        assert!(results[0].1.is_ok(), "{results:?}");
        assert_eq!(fs::read_to_string(&own).unwrap(), "bar = 1\n");
    }
}
