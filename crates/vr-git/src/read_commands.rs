//! The allow-list of git argument vectors (threat model SEC-R22: no generic argv).
//!
//! [`READ_COMMANDS`] names every subcommand vr-git issues and the exact option words (and fixed
//! values) it passes to each; [`check_args`] accepts an argument vector only when it is built
//! from those words. vr-git runs every call through it before it reaches a runner, and the
//! remote helper runs every forwarded call through it, so the helper never executes an argv
//! vr-git could not have produced.

use crate::parse::is_oid;

/// Class word in [`READ_COMMANDS`]: a lowercase hexadecimal object id (4 to 64 digits).
pub const OID: &str = "<oid>";

/// Every subcommand vr-git issues, with the words it may carry before `--`. A list containing
/// `--` allows repo-relative paths after it; a list without it allows no `--` at all.
pub const READ_COMMANDS: &[(&str, &[&str])] = &[
    (
        "rev-parse",
        &[
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
            "--short",
            "--verify",
            "-q",
            "--abbrev-ref",
            "--symbolic-full-name",
            "HEAD",
            "HEAD^{commit}",
            "@{upstream}",
        ],
    ),
    ("symbolic-ref", &["-q", "HEAD"]),
    (
        "rev-list",
        &["--left-right", "--count", "HEAD...@{upstream}", "--"],
    ),
    ("ls-files", &["-z", "--stage", "--"]),
    ("cat-file", &["blob", OID]),
    ("ls-tree", &["-z", "--name-only", "HEAD", "--"]),
    // `--contents` must be followed by `-` (stdin); see `check_args`.
    ("blame", &["--porcelain", "--contents", "-", "--"]),
    ("check-attr", &["-z", "text", "crlf", "eol", "filter", "--"]),
    // Only reads: `--get` is required, so two plain words can never set a key.
    ("config", &["--get", "--type=bool", "core.autocrlf"]),
    // `Repo::status_in`; `--porcelain=v2`, `-z` and `--ignore-submodules=dirty` are required
    // (see `check_args`); the folders it reads follow `--`.
    (
        "status",
        &[
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=dirty",
            "--",
        ],
    ),
];

/// Words refused wherever they appear before `--` (by prefix), whatever the table says: they
/// redirect the repo, read or write files of the caller's choosing, or run programs. The table
/// never holds one (unit test), so this is a second, explicit line.
const ALWAYS_REFUSED: &[&str] = &[
    "-c",
    "-C",
    "-O",
    "--config-env",
    "--git-dir=",
    "--work-tree",
    "--output",
    "--ext-diff",
    "--textconv",
    "--upload-pack",
    "--receive-pack",
    "--exec",
    "--namespace",
    "--super-prefix",
    "--no-index",
    "--open-files-in-pager",
];

/// Most arguments one call may have (the wire allows 64).
pub const MAX_ARGS: usize = 64;

/// Why an argument vector was refused. Holds no argument text: the helper may log it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("git argument {index} refused: {reason}")]
pub struct GitRefused {
    /// Index into the refused vector.
    pub index: usize,
    pub reason: &'static str,
}

/// [`check_args`] of an `OsStr` vector, as a [`GitError`].
pub(crate) fn check_os_args(args: &[&std::ffi::OsStr]) -> crate::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let v: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    check_args(&v).map_err(crate::GitError::Refused)
}

fn refused(index: usize, reason: &'static str) -> Result<(), GitRefused> {
    Err(GitRefused { index, reason })
}

/// `Ok` when `args` (subcommand first, no global options) is one vr-git may issue.
pub fn check_args(args: &[&[u8]]) -> Result<(), GitRefused> {
    if args.len() > MAX_ARGS {
        return refused(MAX_ARGS, "too many arguments");
    }
    let Some((&cmd, rest)) = args.split_first() else {
        return refused(0, "no subcommand");
    };
    let Some(&(name, words)) = READ_COMMANDS.iter().find(|(c, _)| c.as_bytes() == cmd) else {
        return refused(0, "subcommand not on the read list");
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut paths = false;
    for (i, &w) in rest.iter().enumerate() {
        let index = i + 1;
        if paths {
            if !path_ok(w) {
                return refused(index, "path not beneath the work tree");
            }
            continue;
        }
        if ALWAYS_REFUSED.iter().any(|r| w.starts_with(r.as_bytes())) {
            return refused(index, "option never allowed");
        }
        let Some(&word) = words
            .iter()
            .find(|&&t| t.as_bytes() == w || (t == OID && oid_word(w)))
        else {
            return refused(index, "word not on the list for this subcommand");
        };
        if seen.contains(&word) {
            return refused(index, "repeated word");
        }
        seen.push(word);
        match word {
            "--" => paths = true,
            // `--contents <file>` would read any local file; vr-git sends the text on stdin.
            "--contents" if rest.get(i + 1).copied() != Some(b"-".as_slice()) => {
                return refused(index, "--contents must read stdin");
            }
            "-" if i == 0 || rest[i - 1] != b"--contents" => {
                return refused(index, "- only after --contents");
            }
            _ => {}
        }
    }
    if name == "config" && !seen.contains(&"--get") {
        return refused(0, "config without --get");
    }
    // Machine output only, and never a `status` run inside a submodule with its own config.
    if name == "status"
        && !["--porcelain=v2", "-z", "--ignore-submodules=dirty"]
            .iter()
            .all(|w| seen.contains(w))
    {
        return refused(0, "status without its machine-output and submodule words");
    }
    Ok(())
}

fn oid_word(w: &[u8]) -> bool {
    std::str::from_utf8(w).is_ok_and(is_oid)
}

/// A repo-relative path after `--`: not empty, no NUL, not absolute, no `..` segment. Pathspec
/// magic is off (`--literal-pathspecs`), so any other byte is a literal name.
fn path_ok(p: &[u8]) -> bool {
    !p.is_empty() && !p.contains(&0) && p[0] != b'/' && !p.split(|&b| b == b'/').any(|s| s == b"..")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(words: &[&str]) -> Result<(), GitRefused> {
        let v: Vec<&[u8]> = words.iter().map(|w| w.as_bytes()).collect();
        check_args(&v)
    }

    fn refused_at(words: &[&str], index: usize) {
        let e = check(words).expect_err(&format!("{words:?} must be refused"));
        assert_eq!(e.index, index, "{words:?}: {e}");
    }

    #[test]
    fn every_form_vr_git_issues_is_accepted() {
        for words in [
            &[
                "rev-parse",
                "--is-bare-repository",
                "--is-inside-work-tree",
                "--path-format=absolute",
                "--git-dir",
                "--git-common-dir",
                "--show-toplevel",
            ][..],
            &["symbolic-ref", "-q", "HEAD"],
            &["rev-parse", "--short", "--verify", "-q", "HEAD"],
            &["rev-parse", "--verify", "-q", "HEAD^{commit}"],
            &[
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{upstream}",
            ],
            &[
                "rev-list",
                "--left-right",
                "--count",
                "HEAD...@{upstream}",
                "--",
            ],
            &["ls-files", "-z", "--stage", "--", "src/a b.rs"],
            &[
                "cat-file",
                "blob",
                "0123456789abcdef0123456789abcdef01234567",
            ],
            &["blame", "--porcelain", "--contents", "-", "--", "a.txt"],
            &["ls-tree", "-z", "--name-only", "HEAD", "--", "-odd name"],
            &["check-attr", "-z", "text", "crlf", "eol", "--", "x/y"],
            &["check-attr", "-z", "filter", "--", "x/y"],
            &["ls-tree", "-z", "HEAD", "--", "a"],
            &["config", "--get", "core.autocrlf"],
            &["config", "--type=bool", "--get", "core.autocrlf"],
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
                "--ignore-submodules=dirty",
                "--",
                "home dir/work",
            ],
        ] {
            assert_eq!(check(words), Ok(()), "{words:?}");
        }
    }

    #[test]
    fn threat_model_words_are_refused() {
        // SEC-R22 verify: `--output=/x`, `-c core.sshCommand=x`, `--upload-pack=x`.
        refused_at(&["rev-parse", "--output=/x", "HEAD"], 1);
        refused_at(&["blame", "--output=/x", "--", "a"], 1);
        refused_at(&["-c", "core.sshCommand=x", "rev-parse", "HEAD"], 0);
        refused_at(&["rev-parse", "-c", "core.sshCommand=x"], 1);
        refused_at(&["ls-tree", "--upload-pack=x", "HEAD"], 1);
        refused_at(&["rev-parse", "--git-dir=/x", "HEAD"], 1);
        refused_at(&["rev-parse", "--work-tree=/x"], 1);
        refused_at(&["blame", "--textconv", "--", "a"], 1);
        refused_at(&["rev-list", "--exec=x", "--"], 1);
        refused_at(&["config", "--config-env=a=B", "--get", "core.autocrlf"], 1);
        refused_at(&["ls-files", "-Ox", "--"], 1);
    }

    #[test]
    fn unknown_subcommands_and_global_options_are_refused() {
        refused_at(&[], 0);
        refused_at(&["status"], 0);
        refused_at(&["log", "-p"], 0);
        refused_at(&["fetch"], 0);
        refused_at(&["--no-pager", "rev-parse"], 0);
        refused_at(&["REV-PARSE", "HEAD"], 0);
        refused_at(&["rev-parse\0", "HEAD"], 0);
    }

    #[test]
    fn a_word_of_another_subcommand_is_refused() {
        refused_at(&["rev-parse", "--porcelain"], 1);
        refused_at(&["blame", "HEAD", "--", "a"], 1);
        refused_at(&["symbolic-ref", "-q", "HEAD", "refs/heads/x"], 3);
        refused_at(&["rev-parse", "HEAD~1"], 1);
        refused_at(&["rev-parse", "--verify", "-q", "refs/heads/main"], 3);
    }

    #[test]
    fn config_can_only_read_one_key() {
        // Two words that are each allowed would set the key.
        refused_at(&["config", "core.autocrlf", "core.autocrlf"], 2);
        refused_at(&["config", "core.autocrlf"], 0);
        refused_at(&["config", "--get", "core.fsmonitor"], 2);
        refused_at(&["config", "--get", "core.autocrlf", "true"], 3);
    }

    #[test]
    fn status_keeps_machine_output_and_never_enters_a_dirty_submodule() {
        refused_at(&["status", "-z", "--ignore-submodules=dirty"], 0);
        refused_at(
            &["status", "--porcelain=v2", "--ignore-submodules=dirty"],
            0,
        );
        refused_at(&["status", "--porcelain=v2", "-z"], 0);
        refused_at(
            &["status", "--porcelain=v2", "-z", "--ignore-submodules=none"],
            3,
        );
        refused_at(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--ignore-submodules=dirty",
                "--",
                "../outside",
            ],
            5,
        );
        refused_at(
            &["status", "--porcelain", "-z", "--ignore-submodules=dirty"],
            1,
        );
        refused_at(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--ignore-submodules=dirty",
                "--ignored=traditional",
            ],
            4,
        );
        assert_eq!(
            check(&[
                "status",
                "--porcelain=v2",
                "-z",
                "--ignore-submodules=dirty"
            ]),
            Ok(())
        );
    }

    #[test]
    fn blame_contents_reads_stdin_only() {
        refused_at(&["blame", "--contents", "/etc/passwd", "--", "a"], 1);
        refused_at(&["blame", "--contents", "--", "a"], 1);
        refused_at(&["blame", "-", "--", "a"], 1);
        refused_at(&["blame", "--porcelain", "--contents"], 2);
    }

    #[test]
    fn object_ids_must_be_lowercase_hex() {
        refused_at(&["cat-file", "blob", "HEAD"], 2);
        refused_at(&["cat-file", "blob", "ABCDEF12"], 2);
        refused_at(&["cat-file", "blob", "abc"], 2);
        refused_at(&["cat-file", "blob", "--batch"], 2);
        refused_at(&["cat-file", "-p", "abcdef12"], 1);
        assert_eq!(check(&["cat-file", "blob", "abcd"]), Ok(()));
    }

    #[test]
    fn repeated_words_are_refused() {
        refused_at(&["rev-parse", "HEAD", "HEAD"], 2);
        refused_at(&["cat-file", "blob", "abcdef12", "abcdef12"], 3);
    }

    #[test]
    fn paths_follow_a_double_dash_only_where_the_table_allows_it() {
        refused_at(&["rev-parse", "--", "a"], 1);
        refused_at(&["cat-file", "blob", "abcdef12", "--", "a"], 3);
        refused_at(&["config", "--get", "core.autocrlf", "--"], 3);
        // After `--` a dash word is a file name, not an option.
        assert_eq!(check(&["ls-files", "-z", "--", "--output=x", "-c"]), Ok(()));
    }

    #[test]
    fn paths_stay_beneath_the_work_tree() {
        refused_at(&["ls-files", "--", "/etc/passwd"], 2);
        refused_at(&["ls-files", "--", "../x"], 2);
        refused_at(&["ls-files", "--", "a/../../x"], 2);
        refused_at(&["ls-files", "--", "a/.."], 2);
        refused_at(&["ls-files", "--", ""], 2);
        refused_at(&["ls-files", "--", "a\0b"], 2);
        refused_at(&["ls-files", "--", "ok", "/abs"], 3);
        assert_eq!(check(&["ls-files", "--", "a..b/..c", "x"]), Ok(()));
    }

    #[test]
    fn non_utf8_paths_are_accepted() {
        let v: Vec<&[u8]> = vec![b"ls-files", b"-z", b"--stage", b"--", b"caf\xe9"];
        assert_eq!(check_args(&v), Ok(()));
    }

    #[test]
    fn too_many_arguments_are_refused() {
        let mut words = vec!["ls-files", "--"];
        words.extend(std::iter::repeat_n("a", MAX_ARGS));
        refused_at(&words, MAX_ARGS);
    }

    #[test]
    fn the_table_holds_no_always_refused_word() {
        for (cmd, words) in READ_COMMANDS {
            for w in std::iter::once(cmd).chain(words.iter()) {
                assert!(
                    !ALWAYS_REFUSED.iter().any(|r| w.starts_with(r)),
                    "{cmd}: {w} is always refused"
                );
            }
        }
    }
}
