//! R34/R35: source audit of local disk and process calls in vr-ide (SEC-R8, AC-R17, plan "Missed
//! local path" layer 4). An SSH place's paths must reach a disk only through that place's own
//! file system (vr-fs `PlaceFs`) and LOCAL's through `LocalPath` or the LOCAL workspace; a direct
//! `std::fs` call in vr-ide is caught here, not at run time. `At::on` (a plain path out of a
//! place-typed one) belongs to vr-fs: each call in vr-ide is a counted `own-place` exception.
//! Every test name starts with `place_audit`.
//!
//! Strict (R35): no audited line may stand unmarked. A line is allowed only when its file is on
//! [`LOCAL_STATE`] (vr-ide's own state, each with a runtime check of its own) or when its `//`
//! comment carries one of the [`MARKERS`]; every marked line is a reviewed exception, counted
//! exactly per file in [`MARKED`]. An import that hides a call from the scanner (a single
//! `std::fs` function, a renamed `std::process` item) is refused even when marked.
//!
//! Not patterns: `FileType::is_symlink` (on metadata already read, whose call is the audited
//! line) and the lower-crate internals (vr-core watch/document, vr-fs file_index/tree,
//! vr-search) below the entry points listed in [`PATTERNS`]; the `PlaceFs` types and the guard
//! harness (`tests/remote_guard.rs`, mismatch trap armed) cover those.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What reaches the local disk or starts a local process.
const PATTERNS: &[&str] = &[
    "std::fs",
    "fs::",
    "File::",
    "OpenOptions",
    "read_dir",
    "canonicalize",
    "metadata(",
    ".is_dir()",
    ".is_file()",
    ".exists()",
    "Command::new",
    "Document::open",
    "Tree::new",
    "Watcher::new",
    "Terminal::spawn",
    "search_roots",
    "Repo::discover",
    "vr_fs::ops::",
    // R31 (review R35 M1): the other local-disk entry points of the lower crates.
    "FileIndex::build",
    "plan_replace",
    "apply_replace",
    "LocalFs::new",
    // `Document::reload` / `save_as` / `save_as_seen` (vr-core) write or read the local file.
    ".reload()",
    ".save_as",
    // The other local-file entry points of `Document` (vr-core): a version stamp, a freshness
    // check and the write that replaces only the version shown. S13b: the bare-path
    // `DiskVersion::of_path` is vr-core's own; vr-ide calls `of_local` (a `LocalPath`).
    "DiskVersion::of_",
    ".save_overwrite_seen",
    ".check_disk()",
    ".disk_version()",
    // A watcher's `watch` / `watch_dir`: the local `Watcher` starts inotify on this disk.
    ".watch(",
    ".watch_dir(",
    // Path methods that stat.
    ".read_link()",
    ".try_exists()",
    // S13a (SEC-S1, B2): the save of a document's own path on this disk, and the plain path
    // out of an `At` as a method or a path call (vr-fs's alone; see the `own-place` marker).
    ".save()",
    "Document::save",
    ".on(",
    "At::on(",
];

/// A pattern that means another, local-only call in the files beneath a prefix: `(pattern,
/// prefix, why)`. Kept narrow: the pattern still counts everywhere else.
const OTHER_MEANING: &[(&str, &str, &str)] = &[(
    ".reload()",
    "orch/",
    "`BoardStore::reload` of the team board in the repo's state folder (orch/store.rs, on \
     LOCAL_STATE); the orchestrator never runs for a remote window (SEC-O13), not \
     `Document::reload`",
)];

fn other_meaning(rel: &str, pattern: &str) -> bool {
    OTHER_MEANING
        .iter()
        .any(|(p, prefix, _)| *p == pattern && rel.starts_with(prefix))
}

/// Files (or folders, ending in `/`) beneath `src/` that keep vr-ide's own local state; they
/// are exempt from the audit (plan: cli, main, desktop, detach (W1), config_reload, recovery,
/// session, theme, ai/accounts, ai/login, ai/usage, ai/limits, ai/history, ssh/*, monitor,
/// place.rs).
const LOCAL_STATE: &[&str] = &[
    "cli.rs",
    "main.rs",
    "desktop.rs",
    // The window process's own stdio and log in the state dir (D95).
    "detach.rs",
    "config_reload.rs",
    "recovery.rs",
    // IDE reload (D116): vr-ide's own binary and reload file, and the `/proc` entries of
    // local terminals only (a server or SSH tab returns before any is read).
    "reload.rs",
    "session.rs",
    "theme.rs",
    "theme/",
    "ai/accounts.rs",
    "ai/login.rs",
    "ai/usage.rs",
    "ai/limits.rs",
    "ai/history.rs",
    // Local AI change capture (D8): its store under `state_dir()/ai/` and the walk of a local
    // session's folder. Started only after `spawn`'s remote branch returned (R25: a server
    // session has no capture), refused as `ai.changes` / `ai.keep` / `ai.revert` (LocalOnly);
    // runtime check: the remote AI start in tests/remote_guard.rs leaves `changes` empty.
    "ai/changes.rs",
    // The team folder `<state>/team`: root checks, lock and old-copy cleanup (fd-based,
    // SEC-T1/T2).
    "ai/team.rs",
    // P4-1: the ai-dev-team clone and snapshots under `<state>/team` (fd-based, the same root
    // checks as ai/team.rs); used only for local-place Claude sessions (D119-3, P4-2a).
    "ai/plugin_src.rs",
    // P4-2a: team run records under `<state>/team/runs` (fd-based, the same root checks), and
    // the test-only fixture origin next to a test's state folder.
    "ai/run_record.rs",
    "ai/plugin_fixture.rs",
    // R1: the run log `<state>/ai-run-log/` (fd-based, the same root checks as `<state>/team`);
    // written only for local sessions' reports and switches (a remote window's sessions report
    // nothing local and never switch accounts, S8b).
    "ai/run_log.rs",
    // P4-2c (D118-6): a read-only look at a local claude account's `settings.json` and
    // `plugins/installed_plugins.json` (`<state>/accounts/<n>` or the default config folder).
    // `for_session` returns first in a remote window and for a start without the snapshot;
    // runtime check: remote_ai_tests' `remote_ai_sessions_scan_no_local_plugin_installs`.
    "ai/plugin_installs.rs",
    // P4-6: the session roots files under `<state>/ai-usage/` (0600, private folder, opened
    // without following links) and the hook, which runs in claude's process, never in a window.
    // `for_session`, `local_roots` and `sync` return first in a remote window; runtime check:
    // remote_ai_tests' `remote_ai_sessions_get_no_workspace_grant`.
    "ai/roots.rs",
    // HU-0: the hand-off files under `<state>/ai/handoff` (0700, owner-checked, opened without
    // following links). `tick` returns first in a remote window, the place table refuses
    // `ai.clear_context` there, and a server session gets no hand-off path.
    "ai/auto_clear.rs",
    "ssh/",
    "monitor.rs",
    "place.rs",
    // The orchestrator is local-only by design (SEC-O13): its board store in the repo's team
    // state folder, the heavy-command slots and the worker watchdog never run for a remote window.
    "orch/store.rs",
    "orch/heavy.rs",
    "orch/watchdog.rs",
    // Worker spawn (local-only, SEC-O13): its run files in the 0700 MCP run dir and the
    // worktree check before claude starts there.
    "orch/worker.rs",
    // The runtime refuses remote windows before any local call; the shim is the re-executed
    // vr-ide that supervises those local children (SEC-O8, SEC-O13).
    "orch/runtime.rs",
    // M6b: the runtime's monitor thread (started only by an orchestrator, never for a remote
    // window): the D1 work clone's presence before the start reconcile.
    "orch/runtime/monitor.rs",
    "orch/shim.rs",
    // The team account switch reads the local AI accounts folder (local-only, SEC-O13).
    "orch/accounts.rs",
    // The monitor store under `<state>/team/monitor/` (fd-based, owner and link checks of its
    // own, SEC-M12); the monitor never runs for a remote window (AC-M14).
    "orch/mon_store.rs",
    // The monitor digest folders under the 0700 MCP run dir (fd-based, owner and link checks of
    // their own, SEC-M2); the monitor never runs for a remote window (AC-M14).
    "orch/mon_digest.rs",
    // The monitor collector reads the local claude history and the repo's team files (fd-based,
    // no-follow and owner checks of its own, SEC-M2); the monitor never runs remote (AC-M14).
    "orch/mon_collect.rs",
    // M7a: the D1 work clone (`<state>/team/work` or the user-level `team.plugin_work`, an
    // absolute local path) and the plugin's check run on a temp checkout under `<state>/team`;
    // git goes through vr-git-write. The monitor never runs for a remote window (AC-M14).
    "orch/mon_apply.rs",
    // M7b: the D2 overrides, their index and proposal files under `<state>/team` and the leader's
    // snapshot in the 0700 MCP run dir (fd-based, no-follow and owner checks of their own,
    // SEC-M7); written only for a native leader, which a remote window never gets (SEC-O13).
    "orch/mon_override.rs",
    // D-WS2-8: the monitor's pull request branch in the same work clone (git through
    // vr-git-write) and `gh` started with `Command::new` (absolute path, cwd `/`, no shell);
    // run only from the monitor thread or a Monitor view job of a local orchestrator, never for
    // a remote window (AC-M14).
    "orch/mon_pr.rs",
    // P4-3: the state-folder migration takes a `LocalPath` only (made by `At::local`), and the
    // team start refuses remote windows before it; no-follow checks of its own.
    "orch/migrate.rs",
    // DC1: the disk cleanup engine's own folder `<state>/cleanup` (0700, owner-checked, opened
    // without following links), `/proc` and `/sys` readings and its low-priority children.
    // `cleanup::tick` returns first in a remote window (no thread, no file, no process); runtime
    // check: tests/remote_guard.rs sweeps run the event loop's background pass in remote windows.
    // Listed file by file: later cleanup rows (tool children, code-root walks) add their own.
    "cleanup/mod.rs",
    "cleanup/fsx.rs",
    "cleanup/lock.rs",
    "cleanup/log.rs",
    "cleanup/prio.rs",
    "cleanup/probe.rs",
    "cleanup/procscan.rs",
    "cleanup/registry.rs",
    "cleanup/throttle.rs",
    // DC3: the category layer resolves tool programs on PATH (metadata, canonicalize) and runs
    // them through `prio`; docker checks its local socket. Reached only from a cleanup pass.
    "cleanup/cat/mod.rs",
    "cleanup/cat/docker.rs",
    // DC5: the project search walks the LOCAL start folders (`cleanup.code_roots`, the recent
    // workspace folders of `<state>/recent.toml` and this window's LOCAL roots) and removes
    // confirmed items through `fsx`. Reached only from a cleanup pass.
    "cleanup/cat/projects.rs",
    // DC4: the tool caches size the folder each tool names (walk, canonicalize) and read the
    // user's `/proc` entries for the busy check. Reached only from a cleanup pass.
    "cleanup/cat/tools.rs",
    // DC2: the team janitor works only on the window's LOCAL roots (`app.workspace`, never an
    // SSH place, D153) inside team repos, plus vr-ide's own `<state>/team` leftovers.
    "cleanup/janitor.rs",
];

/// A line whose `//` comment (never a string literal), or the comment block right above it,
/// carries `// place: <word>` with one of these words says why its local call is safe while
/// the window has SSH places:
/// - `local-state`: it touches vr-ide's own state;
/// - `local`: its path is on this machine by type (a `LocalPath`, the LOCAL workspace or the
///   LOCAL place's file system), never a server's;
/// - `guarded`: the command guard or a place check before it keeps a server path away;
/// - `own-place`: an `At::on(place)` whose plain path goes back to that same place only (its
///   own file system, git, section tree or server), never to a local call; only `.on(` lines
///   take it ([`place_audit_at_on_lines_and_own_place_marks_match`]).
///
/// The word must be followed by the end of the comment, a space or `(`, so `local-only`,
/// `local_state` and `local2` are not `local`. `fenced` (the retired process fence) is no
/// marker any more.
const MARKERS: &[&str] = &["local-state", "local", "guarded", "own-place"];

/// The marker word of a `//` comment (see [`MARKERS`]).
fn marker_of(comment: &str) -> Option<&'static str> {
    const LEAD: &str = "// place: ";
    comment.match_indices(LEAD).find_map(|(at, _)| {
        let rest = &comment[at + LEAD.len()..];
        // The word ends only at the end of the comment, a space or `(`: `local_state`,
        // `local2` or `local,` are no marker at all, never a shorter one.
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '(')
            .unwrap_or(rest.len());
        MARKERS.iter().copied().find(|m| *m == &rest[..end])
    })
}

/// Marked lines per file (path beneath `src/`) and marker word, exactly. A marker is a
/// reviewed exception, so a new one needs a row change here too, and a removed one lowers its
/// row. Rows are `(file, marker, count)` in path then marker order; each task edits only the
/// rows of its own files (the leader merges).
const MARKED: &[(&str, &str, usize)] = &[
    ("ai/board_tab.rs", "guarded", 1),
    ("ai/mod.rs", "guarded", 2),
    ("ai/mod.rs", "local-state", 2),
    // S13b: `Root::on` hands a root of an SSH place back to that place (the session's folder).
    ("ai/mod.rs", "own-place", 2),
    ("ai/monitor_tab.rs", "guarded", 1),
    ("ai/picker.rs", "local-state", 1),
    // S13b: the folders of the picked place, started on that place.
    ("ai/picker.rs", "own-place", 1),
    ("ai/restore.rs", "guarded", 2),
    ("ai/review.rs", "guarded", 1),
    ("ai/spawn.rs", "guarded", 2),
    // S10a2: LOCAL's watcher is local-state, a tab's watch is its own place's (guarded, S13a),
    // the go-to-file index lists LOCAL's folders.
    ("app.rs", "guarded", 5),
    ("app.rs", "local", 1),
    ("app.rs", "local-state", 3),
    // S13b: the go-to-file index of a place lists that place's own folders.
    ("app.rs", "own-place", 1),
    // S13c: `save_workspace` takes its file as a `LocalPath`; a server place's folders go back
    // to its own recent list and helper (`Workspace::on`).
    ("app_workspace.rs", "local", 7),
    ("app_workspace.rs", "own-place", 2),
    ("commands/completion.rs", "guarded", 1),
    // S10a2: per-section watches of an SSH place (its own section's folders); S13a: the two
    // `Tree::new` lines (no I/O; listings go through the place's file system).
    ("commands/explorer.rs", "guarded", 11),
    // S13a: `list_on` and `OpFs::back` hand a place's answer back to that place; S13b: the
    // first folder of a place for a new file there (`Root::on`); S13c: a section's named folders.
    ("commands/explorer.rs", "own-place", 4),
    // S13a: the local save of a LOCAL document (`.save()`).
    ("commands/file.rs", "guarded", 8),
    // S13b: Save As of a LOCAL document takes its target as a `LocalPath` (version and write).
    ("commands/file.rs", "local", 3),
    // S13b: a path typed for an SSH place starts from that place's first folder.
    ("commands/file.rs", "own-place", 1),
    ("commands/search.rs", "guarded", 7),
    // S13b: the active workspace folder of a place scopes that place's search; S13c: the
    // lexical scope check against a server place's own folders and the roots its search walks.
    ("commands/search.rs", "own-place", 3),
    ("commands/slash.rs", "guarded", 5),
    ("commands/slash.rs", "local-state", 3),
    // S13b: a place's folder as the base, rename root and relative path of its own files.
    ("commands/slash.rs", "own-place", 3),
    ("commands/ssh.rs", "guarded", 1),
    ("commands/terminal.rs", "guarded", 2),
    // The new local shell's folder is a `LocalPath` (S5, SEC-S6).
    ("commands/terminal.rs", "local", 2),
    // S13a: `spawn_remote` sends the place's own folder to that place's server (SEC-S6);
    // S13b: a place's missing folders are matched with that place's roots.
    ("commands/terminal.rs", "own-place", 2),
    // S13b: the folder picker of an SSH place starts in that place's folder.
    ("commands/workspace.rs", "own-place", 1),
    ("folder_picker.rs", "guarded", 5),
    ("git.rs", "guarded", 9),
    ("git.rs", "local-state", 2),
    // S13a: marks, branch and forget asked of the place's own git (SEC-S2); S13b: the folder
    // that git shows for an SSH place; S13c: the folders of a place's own git.
    ("git.rs", "own-place", 6),
    // L1 (D-WS2-4): a clicked path is checked on this disk only for a pane whose program runs
    // here (a server session or an ssh tab returns before), and `/proc` gives the foreground
    // program's folder and this machine's name.
    ("links.rs", "local", 7),
    // FX-L1 (SEC-16): the accounts folder resolved once, so no clicked path inside it is
    // looked at.
    ("links.rs", "local-state", 1),
    // D-WS2-25: vr-ide's own install candidates (the running binary's path, the cargo and the
    // package location), their folders and `/proc/self/exe`; never a server path.
    ("newest.rs", "local-state", 11),
    // local-only (SEC-O13)
    ("orch/mcp.rs", "local-state", 1),
    // local-only (SEC-O13)
    ("orch/peer.rs", "local-state", 1),
    // local-only (SEC-O13)
    ("orch/tools.rs", "local-state", 1),
    // S10a2: an SSH place's tab is watched by that place's own watches only.
    ("place_jobs.rs", "guarded", 1),
    // S11: a reconnected SSH place's tabs are watched by that place's own watches only.
    ("places.rs", "guarded", 1),
    // The LOCAL place's own file system (`Places::local`).
    ("places.rs", "local", 1),
    // S13c: a connected place's first folder, for its own server tab.
    ("places.rs", "own-place", 2),
    // S15: Forget lists and deletes the place's copies in vr-ide's own recovery folder.
    ("remote/forget.rs", "local-state", 4),
    // S13c: a place's folders compared with the ones released on its own helper.
    ("remote/lifecycle.rs", "own-place", 1),
    // S13c: the folders a place reconnects to on its own server.
    ("remote/mod.rs", "own-place", 1),
    ("ui/ai_changes.rs", "local-state", 1),
    ("workspace.rs", "guarded", 5),
    // S13c: a workspace file and `/ws open`'s path read as a `LocalPath`.
    ("workspace.rs", "local", 3),
];

/// Unmarked lines in a file another running task owns, reviewed as safe and waiting for their
/// marker: `(file, the line's trimmed text, owner, why it is safe)`. Each row must match exactly
/// one unmarked line, so it goes in the change that marks the line.
const DEFERRED: &[(&str, &str, &str, &str)] = &[];

fn deferred(rel: &str, h: &Hit) -> bool {
    DEFERRED
        .iter()
        .any(|(f, text, _, _)| *f == rel && h.text == *text)
}

/// One audited line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    line: usize,
    pattern: &'static str,
    text: String,
    /// The line's comment carries one of the [`MARKERS`].
    marked: bool,
    /// That marker's word (`""` when not marked).
    marker: &'static str,
}

/// Lexer state carried from one line to the next.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Carry {
    #[default]
    Code,
    /// Inside a `/* */` comment (depth).
    Block(u32),
    /// Inside a `"` string.
    Str,
    /// Inside a raw string closed by `"` and this many `#`.
    Raw(usize),
}

/// The code of `line` with comments removed and literal contents blanked, so a path in a
/// string or a word in a comment is not a hit and a `{` in a literal is not a brace; and the
/// line's `//` comment (from the `//` on), the only place a marker counts.
fn code_of(line: &str, carry: &mut Carry) -> (String, String) {
    let b: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut comment = String::new();
    let mut i = 0;
    while i < b.len() {
        match *carry {
            Carry::Block(depth) => {
                if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                    *carry = if depth == 1 {
                        Carry::Code
                    } else {
                        Carry::Block(depth - 1)
                    };
                    i += 2;
                } else if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                    *carry = Carry::Block(depth + 1);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            Carry::Str => {
                if b[i] == '\\' {
                    i += 2;
                } else {
                    if b[i] == '"' {
                        *carry = Carry::Code;
                        out.push('"');
                    }
                    i += 1;
                }
            }
            Carry::Raw(hashes) => {
                if b[i] == '"'
                    && b[i + 1..]
                        .iter()
                        .take(hashes)
                        .filter(|c| **c == '#')
                        .count()
                        == hashes
                {
                    *carry = Carry::Code;
                    out.push('"');
                    i += 1 + hashes;
                } else {
                    i += 1;
                }
            }
            Carry::Code => {
                let c = b[i];
                if c == '/' && b.get(i + 1) == Some(&'/') {
                    comment = b[i..].iter().collect();
                    break;
                }
                if c == '/' && b.get(i + 1) == Some(&'*') {
                    *carry = Carry::Block(1);
                    i += 2;
                    continue;
                }
                if c == '"' {
                    *carry = Carry::Str;
                    out.push('"');
                    i += 1;
                    continue;
                }
                // r"..", r#".."#, br"..": not when the `r` ends an identifier (`for"` is no raw).
                let ident_before = i > 0 && (b[i - 1].is_alphanumeric() || b[i - 1] == '_');
                if c == 'r' && !ident_before
                    || (c == 'b' && b.get(i + 1) == Some(&'r') && !ident_before)
                {
                    let start = if c == 'b' { i + 2 } else { i + 1 };
                    let hashes = b[start..].iter().take_while(|c| **c == '#').count();
                    if b.get(start + hashes) == Some(&'"') {
                        *carry = Carry::Raw(hashes);
                        out.push('"');
                        i = start + hashes + 1;
                        continue;
                    }
                }
                if c == '\'' {
                    // A char literal ('x', '\n', '\u{7b}'); a lifetime has no closing quote.
                    if b.get(i + 1) == Some(&'\\') {
                        if let Some(end) = b[i + 2..].iter().position(|c| *c == '\'') {
                            out.push_str("' '");
                            i += end + 3;
                            continue;
                        }
                    } else if b.get(i + 2) == Some(&'\'') {
                        out.push_str("' '");
                        i += 3;
                        continue;
                    }
                }
                out.push(c);
                i += 1;
            }
        }
    }
    (out, comment)
}

/// `pattern` in `code` where it starts a path segment: `fs::` in `vr_fs::` or `self.fs::` is
/// another name, so the character before must not continue an identifier. `vr_remote::fs::` is
/// the server's file system (every call goes through the helper), never the local disk. A
/// trait of `std::os::unix::fs` (`MetadataExt`, `PermissionsExt`) calls nothing; its functions
/// (`symlink`) do.
fn has(code: &str, pattern: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(pattern).any(|(at, _)| {
        let rest = &code[at + pattern.len()..];
        let traits = match rest.strip_prefix('{') {
            Some(list) => list
                .split('}')
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .all(|w| w.chars().next().is_some_and(char::is_uppercase)),
            None => rest.chars().next().is_some_and(char::is_uppercase),
        };
        let unix_trait = pattern == "fs::" && code[..at].ends_with("unix::") && traits;
        // `.on()` without an argument is another method (a switch, a builder), never `At::on`.
        if pattern == ".on(" {
            return !rest.starts_with(')');
        }
        !matches!(pattern, "fs::" | "File::")
            || (code[..at].chars().next_back().is_none_or(|c| !ident(c))
                && !(pattern == "fs::" && code[..at].ends_with("vr_remote::"))
                && !unix_trait)
    })
}

/// The audited lines of one source file (comments, literals and `#[cfg(test)]` items skipped);
/// a line whose `//` comment, or the comment block right above it, carries one of the
/// [`MARKERS`] comes back with `marked` set.
fn scan(src: &str) -> Vec<Hit> {
    scan_in("", src)
}

/// [`scan`] of the file `rel` (beneath `src/`), whose [`OTHER_MEANING`] patterns do not count.
fn scan_in(rel: &str, src: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut carry = Carry::Code;
    // Brace depth of the `#[cfg(test)]` item being skipped, once its first `{` is seen.
    let mut test_item: Option<i64> = None;
    let mut pending_test = false;
    // A marker in the comment block right above a line covers that line (rustfmt moves a
    // trailing comment off a line that ends in `{`).
    let mut above: Option<&'static str> = None;
    for (n, line) in src.lines().enumerate() {
        let (code, comment) = code_of(line, &mut carry);
        let trimmed = code.trim();
        let marker_here = marker_of(&comment);
        if trimmed.is_empty() {
            // A blank line ends the block; a comment line keeps it going.
            above = if comment.is_empty() {
                None
            } else {
                above.or(marker_here)
            };
            continue;
        }
        let marker = marker_here.or(above.take());
        let marked = marker.is_some();
        if test_item.is_none() && !pending_test && trimmed.starts_with("#[cfg(test)]") {
            pending_test = true;
            let rest = trimmed.trim_start_matches("#[cfg(test)]").trim();
            if rest.is_empty() {
                continue;
            }
        }
        if pending_test {
            if trimmed.starts_with("#[") && !trimmed.starts_with("#[cfg(test)]") {
                continue;
            }
            let opens = code.matches('{').count() as i64;
            let closes = code.matches('}').count() as i64;
            if closes > opens {
                // The enclosing item ended (a last field without a comma): no test item
                // follows, and this line is ordinary code again.
                pending_test = false;
            } else {
                if opens > 0 {
                    pending_test = false;
                    let depth = opens - closes;
                    if depth > 0 {
                        test_item = Some(depth);
                    }
                } else if trimmed.ends_with(';') || trimmed.ends_with(',') {
                    pending_test = false;
                }
                continue;
            }
        }
        if let Some(depth) = test_item.as_mut() {
            *depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
            if *depth <= 0 {
                test_item = None;
            }
            continue;
        }
        if let Some(pattern) = PATTERNS
            .iter()
            .find(|p| !other_meaning(rel, p) && has(&code, p))
        {
            hits.push(Hit {
                line: n + 1,
                pattern,
                text: line.trim().to_string(),
                marked,
                marker: marker.unwrap_or(""),
            });
        }
    }
    hits
}

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// `rel` (beneath `src/`, `/`-separated) is test code.
fn is_test_file(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.ends_with("_tests.rs")
        || name == "tests.rs"
        || rel.starts_with("tests/")
        || rel.contains("/tests/")
}

fn is_local_state(rel: &str) -> bool {
    LOCAL_STATE.iter().any(|e| {
        if e.ends_with('/') {
            rel.starts_with(e)
        } else {
            rel == *e
        }
    })
}

/// Every `.rs` file beneath `src/` as `(rel, path)`, sorted.
fn sources() -> Vec<(String, PathBuf)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, p));
            }
        }
    }
    let base = src_dir();
    let mut out = Vec::new();
    walk(&base, &base, &mut out);
    out.sort();
    out
}

/// Audited hits of every audited file (test files and `LOCAL_STATE` left out).
fn audit() -> BTreeMap<String, Vec<Hit>> {
    sources()
        .into_iter()
        .filter(|(rel, _)| !is_test_file(rel) && !is_local_state(rel))
        .map(|(rel, p)| {
            let src = std::fs::read_to_string(&p).unwrap();
            let hits = scan_in(&rel, &src);
            (rel, hits)
        })
        .filter(|(_, hits)| !hits.is_empty())
        .collect()
}

/// The table as it would be pasted into [`MARKED`].
fn table(found: &BTreeMap<String, Vec<Hit>>) -> String {
    marked_counts(found)
        .iter()
        .map(|((rel, m), n)| format!("    (\"{rel}\", \"{m}\", {n}),\n"))
        .collect()
}

/// Marked lines per `(file, marker)`.
fn marked_counts(found: &BTreeMap<String, Vec<Hit>>) -> BTreeMap<(String, &'static str), usize> {
    let mut out = BTreeMap::new();
    for (rel, hits) in found {
        for h in hits.iter().filter(|h| h.marked) {
            *out.entry((rel.clone(), h.marker)).or_insert(0) += 1;
        }
    }
    out
}

/// Every audited line without a marker (and not on [`DEFERRED`]), as `file:line [pattern] text`.
fn unmarked(found: &BTreeMap<String, Vec<Hit>>) -> Vec<String> {
    found
        .iter()
        .flat_map(|(rel, hits)| {
            hits.iter()
                .filter(move |h| !h.marked && !deferred(rel, h))
                .map(move |h| format!("    {rel}:{} [{}] {}", h.line, h.pattern, h.text))
        })
        .collect()
}

/// Files whose marked-line count differs from their [`MARKED`] row (no row: zero), with those
/// lines.
fn marked_off(found: &BTreeMap<String, Vec<Hit>>) -> Vec<String> {
    let mut keys: Vec<(&str, &str)> = found
        .iter()
        .flat_map(|(rel, hits)| {
            hits.iter()
                .filter(|h| h.marked)
                .map(move |h| (rel.as_str(), h.marker))
        })
        .collect();
    keys.extend(MARKED.iter().map(|(f, m, _)| (*f, *m)));
    keys.sort();
    keys.dedup();
    let mut off = Vec::new();
    for (rel, marker) in keys {
        let hits: Vec<&Hit> = found
            .get(rel)
            .map(|h| {
                h.iter()
                    .filter(|h| h.marked && h.marker == marker)
                    .collect()
            })
            .unwrap_or_default();
        let row = MARKED
            .iter()
            .find(|(f, m, _)| *f == rel && *m == marker)
            .map_or(0, |(_, _, n)| *n);
        if hits.len() != row {
            let lines: Vec<String> = hits
                .iter()
                .map(|h| format!("    {rel}:{} [{}] {}", h.line, h.pattern, h.text))
                .collect();
            off.push(format!(
                "{rel} `{marker}`: {} marked lines, row {row}\n{}",
                hits.len(),
                lines.join("\n")
            ));
        }
    }
    off
}

/// An import that lets a later call slip past the scanner: a single function (or a renamed
/// item) of `std::fs`, or a renamed `std::process` item (`Command as C`, then `C::new`).
fn hiding_import(code: &str) -> bool {
    let code = code.trim();
    let Some(rest) = code
        .strip_prefix("pub use ")
        .or_else(|| code.strip_prefix("pub(crate) use "))
        .or_else(|| code.strip_prefix("use "))
    else {
        return false;
    };
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let fs_at = rest
        .find("std::fs")
        .map(|at| at + "std::fs".len())
        .or_else(|| rest.find("unix::fs").map(|at| at + "unix::fs".len()));
    if let Some(at) = fs_at {
        let tail = &rest[at..];
        let w = words(tail);
        // `use std::fs;` and `use std::fs::{self, File};` keep every call spelled out.
        return w.iter().any(|w| w == "as")
            || w.iter()
                .any(|w| w != "self" && w.chars().next().is_some_and(char::is_lowercase));
    }
    if let Some(at) = rest.find("std::process") {
        return words(&rest[at..]).iter().any(|w| w == "as");
    }
    false
}

/// Hiding imports of every audited file (markers do not exempt them).
fn hiding_imports() -> Vec<String> {
    let mut out = Vec::new();
    for (rel, p) in sources() {
        if is_test_file(&rel) || is_local_state(&rel) {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        let mut carry = Carry::Code;
        for (n, line) in src.lines().enumerate() {
            let (code, _) = code_of(line, &mut carry);
            if hiding_import(&code) {
                out.push(format!("    {rel}:{} {}", n + 1, line.trim()));
            }
        }
    }
    out
}

// ---- the audit ------------------------------------------------------------------------------

#[test]
fn place_audit_every_audited_line_is_marked() {
    let found = audit();
    let lines = unmarked(&found);
    assert!(
        lines.is_empty(),
        "local disk or process calls without a marker. Reach a disk through the place's own \
         `PlaceFs` or a `LocalPath`, or mark a line that is safe while SSH places are open \
         with `// place: local-state | local | guarded | own-place` (and count it in \
         MARKED).\n{}\n\n\
         current marked counts:\n{}",
        lines.join("\n"),
        table(&found)
    );
}

#[test]
fn place_audit_marked_rows_match_the_marked_lines() {
    let found = audit();
    let off = marked_off(&found);
    assert!(
        off.is_empty(),
        "`// place:` markers and MARKED disagree: each marker is a reviewed exception, counted \
         exactly.\n{}\n\ncurrent marked counts:\n{}",
        off.join("\n"),
        table(&found)
    );
}

#[test]
fn place_audit_no_import_hides_a_local_call() {
    let found = hiding_imports();
    assert!(
        found.is_empty(),
        "imports that hide later calls from the audit; spell the calls out \
         (`std::fs::write`, `Command::new`):\n{}",
        found.join("\n")
    );
}

/// S13a: `.on(` (a plain path out of an `At`, vr-fs's alone) stands in vr-ide only as an
/// `own-place` exception, and `own-place` marks nothing but such a line, so the word cannot
/// pass another local call.
#[test]
fn place_audit_at_on_lines_and_own_place_marks_match() {
    let found = audit();
    let mut wrong = Vec::new();
    for (rel, hits) in &found {
        for h in hits {
            if let Some(why) = own_place_wrong(rel, h) {
                wrong.push(format!(
                    "    {rel}:{} [{}] marker `{}` ({why}): {}",
                    h.line, h.pattern, h.marker, h.text
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "an `At::on` call in vr-ide must carry `// place: own-place (why)` (the path goes back \
         to that same place only), and `own-place` only such a call:\n{}",
        wrong.join("\n")
    );
}

/// The patterns of an `At::on` call: the method and the path call.
const AT_ON: [&str; 2] = [".on(", "At::on("];

/// What breaks the `own-place` rule on hit `h` of file `rel`, if anything: a line with an
/// `At::on` call must carry `own-place`, and an `own-place` line may hold no audited call but
/// that one (every pattern on the line counts, not only the first the scan kept).
fn own_place_wrong(rel: &str, h: &Hit) -> Option<&'static str> {
    let (code, _) = code_of(&h.text, &mut Carry::Code);
    let all: Vec<&str> = (PATTERNS.iter().copied())
        .filter(|p| !other_meaning(rel, p) && has(&code, p))
        .collect();
    let on = all.iter().any(|p| AT_ON.contains(p));
    let own = h.marker == "own-place";
    if on && !own {
        Some("an `At::on` call without `own-place`")
    } else if own && !on {
        Some("`own-place` without an `At::on` call")
    } else if own && all.iter().any(|p| !AT_ON.contains(p)) {
        Some("`own-place` on a line with another audited call")
    } else {
        None
    }
}

#[test]
fn place_audit_own_place_passes_nothing_but_its_at_on_call() {
    let one = |line: &str| {
        let hits = scan(line);
        assert_eq!(hits.len(), 1, "{line}");
        own_place_wrong("x.rs", &hits[0])
    };
    assert_eq!(one("let p = at.on(place)?; // place: own-place (x)"), None);
    assert_eq!(
        one("let p = At::on(&at, place)?; // place: own-place (x)"),
        None
    );
    assert!(one("let p = at.on(place)?;").is_some());
    assert!(one("let p = At::on(&at, place)?; // place: guarded (x)").is_some());
    assert!(one("let b = std::fs::read(p)?; // place: own-place (x)").is_some());
    assert_eq!(
        one("let b = std::fs::read(at.on(p)?)?; // place: own-place (x)"),
        Some("`own-place` on a line with another audited call")
    );
}

#[test]
fn place_audit_deferred_rows_each_match_one_unmarked_line() {
    let found = audit();
    for (rel, text, owner, why) in DEFERRED {
        let n = found.get(*rel).map_or(0, |hits| {
            hits.iter().filter(|h| !h.marked && h.text == *text).count()
        });
        assert_eq!(
            n, 1,
            "DEFERRED {rel} `{text}` ({owner}): matches {n} unmarked lines; once the line is \
             marked (or gone) the row goes. Why safe: {why}"
        );
    }
}

#[test]
fn place_audit_marked_rows_name_live_audited_files_once() {
    let files: Vec<String> = sources().into_iter().map(|(rel, _)| rel).collect();
    for (name, rows) in [("MARKED", MARKED)] {
        let mut seen = std::collections::HashSet::new();
        for (rel, marker, n) in rows {
            assert!(
                seen.insert((*rel, *marker)),
                "{name} {rel} {marker}: two rows"
            );
            assert!(
                MARKERS.contains(marker),
                "{name} {rel}: no marker `{marker}`"
            );
            assert!(*n > 0, "{name} {rel} {marker}: a zero row; drop it");
            assert!(
                files.iter().any(|f| f == rel),
                "{name} {rel}: no such file under src/"
            );
            assert!(
                !is_test_file(rel),
                "{name} {rel}: test files are not audited"
            );
            assert!(
                !is_local_state(rel),
                "{name} {rel}: on LOCAL_STATE, so not audited"
            );
        }
        let mut sorted: Vec<(&str, &str)> = rows.iter().map(|(f, m, _)| (*f, *m)).collect();
        sorted.sort();
        assert_eq!(
            sorted,
            rows.iter().map(|(f, m, _)| (*f, *m)).collect::<Vec<_>>(),
            "{name} rows in path then marker order"
        );
    }
}

#[test]
fn place_audit_local_state_entries_exist() {
    let base = src_dir();
    for e in LOCAL_STATE {
        let p = base.join(e.trim_end_matches('/'));
        assert!(p.exists(), "LOCAL_STATE names {e}, which is not under src/");
        assert_eq!(e.ends_with('/'), p.is_dir(), "{e}: folders end in `/`");
    }
}

/// The folder the child modules of the module file `rel` live in (beneath `src/`).
fn module_dir(rel: &str) -> String {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let stem = name.trim_end_matches(".rs");
    let join = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_string()
        } else {
            format!("{a}/{b}")
        }
    };
    match stem {
        "lib" | "main" | "mod" => dir.to_string(),
        _ => join(dir, stem),
    }
}

/// Every `mod name;` reached from `lib.rs` and `main.rs`, as `(file beneath src/, compiled
/// only under #[cfg(test)])`: the declaration, or an inline module around it, carries
/// `#[cfg(test)]`.
fn module_files() -> Vec<(String, bool)> {
    fn walk(rel: &str, test: bool, out: &mut Vec<(String, bool)>) {
        let Ok(src) = std::fs::read_to_string(src_dir().join(rel)) else {
            return;
        };
        let dir = module_dir(rel);
        let mut carry = Carry::Code;
        let mut depth: i64 = 0;
        // Inline modules open around the line: (name, cfg(test), depth before its `{`).
        let mut stack: Vec<(String, bool, i64)> = Vec::new();
        let mut pending_test = false;
        // `#[path = "x.rs"]`: beside the declaring file (at file level).
        let mut pending_path: Option<String> = None;
        let here = rel.rsplit_once('/').map_or("", |(d, _)| d);
        for line in src.lines() {
            let (code, _) = code_of(line, &mut carry);
            let mut t = code.trim();
            if t.is_empty() {
                continue;
            }
            if t.starts_with("#[path") {
                // The literal is blanked in `code`: read it from the line itself.
                let lit = line.split('"').nth(1).unwrap_or_default();
                pending_path = Some(if here.is_empty() {
                    lit.to_string()
                } else {
                    format!("{here}/{lit}")
                });
                continue;
            }
            for attr in ["#[cfg(test)]", "#[cfg(all(test"] {
                if t.starts_with(attr) {
                    pending_test = true;
                }
            }
            if t.starts_with("#[") {
                match t.find(']') {
                    Some(end) if t[end + 1..].trim().is_empty() => continue,
                    // `#[cfg(test)] mod x;` on one line: the item after the attribute.
                    Some(end) if !t.starts_with("#[cfg(all") => t = t[end + 1..].trim(),
                    _ => continue,
                }
            }
            let item = ["pub(crate) ", "pub(super) ", "pub "]
                .iter()
                .find_map(|v| t.strip_prefix(v))
                .unwrap_or(t);
            let under = test || pending_test || stack.iter().any(|(_, t, _)| *t);
            pending_test = false;
            let path_attr = pending_path.take();
            if let Some(rest) = item.strip_prefix("mod ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                let after = rest[name.len()..].trim();
                let mut base = dir.clone();
                for (m, _, _) in &stack {
                    base = if base.is_empty() {
                        m.clone()
                    } else {
                        format!("{base}/{m}")
                    };
                }
                let prefix = if base.is_empty() {
                    String::new()
                } else {
                    format!("{base}/")
                };
                if after.starts_with(';') {
                    assert!(
                        path_attr.is_none() || stack.is_empty(),
                        "{rel}: `#[path]` inside an inline module; teach module_files to follow it"
                    );
                    let flat = format!("{prefix}{name}.rs");
                    let child = if let Some(p) = path_attr {
                        p
                    } else if src_dir().join(&flat).exists() {
                        flat
                    } else {
                        format!("{prefix}{name}/mod.rs")
                    };
                    out.push((child.clone(), under));
                    walk(&child, under, out);
                    continue;
                }
                if after.starts_with('{') {
                    stack.push((name, under, depth));
                }
            }
            depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
            while stack.last().is_some_and(|(_, _, d)| *d >= depth) {
                stack.pop();
            }
        }
    }
    let mut out = Vec::new();
    for root in ["lib.rs", "main.rs"] {
        walk(root, false, &mut out);
    }
    out
}

/// Review R35 F4: a file the audit skips as test code is compiled only under `#[cfg(test)]`,
/// so a production module given a test name cannot escape the audit.
#[test]
fn place_audit_skipped_test_files_are_cfg_test_modules() {
    let declared = module_files();
    let mut seen = 0;
    for (rel, _) in sources() {
        if !is_test_file(&rel) {
            continue;
        }
        let decls: Vec<bool> = declared
            .iter()
            .filter(|(f, _)| *f == rel)
            .map(|(_, t)| *t)
            .collect();
        assert!(
            decls.iter().all(|t| *t),
            "{rel}: skipped by the audit as test code, but declared without #[cfg(test)]"
        );
        seen += usize::from(!decls.is_empty());
    }
    // The walk does reach the test modules (lib.rs's, ssh/tests.rs, ui/tests/*).
    assert!(seen > 40, "only {seen} test modules found");
    for want in [
        "ssh/tests.rs",
        "ui/tests/preview.rs",
        "place_audit_tests.rs",
    ] {
        assert!(
            declared.iter().any(|(f, t)| f == want && *t),
            "{want}: not found as a #[cfg(test)] module"
        );
    }
    assert!(
        declared.iter().any(|(f, t)| f == "app.rs" && !*t),
        "app.rs: not found as a module"
    );
}

#[test]
fn place_audit_module_walk_sees_cfg_test_on_inline_modules() {
    assert_eq!(module_dir("lib.rs"), "");
    assert_eq!(module_dir("ui/mod.rs"), "ui");
    assert_eq!(module_dir("commands/file.rs"), "commands/file");
}

// ---- the scanner ----------------------------------------------------------------------------

fn patterns_of(src: &str) -> Vec<&'static str> {
    scan(src).into_iter().map(|h| h.pattern).collect()
}

#[test]
fn place_audit_scanner_finds_every_pattern() {
    let samples = [
        ("let _ = std::fs::read(p);", "std::fs"),
        ("use std::fs;", "std::fs"),
        ("fs::write(p, b)?;", "fs::"),
        ("let f = File::open(p)?;", "File::"),
        ("OpenOptions::new().write(true);", "OpenOptions"),
        ("for e in read_dir(p)? {}", "read_dir"),
        ("let c = p.canonicalize()?;", "canonicalize"),
        ("let m = p.symlink_metadata()?;", "metadata("),
        ("if p.is_dir() {}", ".is_dir()"),
        ("if p.is_file() {}", ".is_file()"),
        ("if p.exists() {}", ".exists()"),
        ("Command::new(\"git\").status();", "Command::new"),
        ("let d = Document::open(&p, 1)?;", "Document::open"),
        ("let t = Tree::new(&root);", "Tree::new"),
        ("let w = Watcher::new(tx)?;", "Watcher::new"),
        ("let t = Terminal::spawn(o, n)?;", "Terminal::spawn"),
        ("let rx = vr_search::search_roots(&r, q);", "search_roots"),
        ("std::os::unix::fs::symlink(a, b)?;", "fs::"),
        ("use std::os::unix::fs::{MetadataExt, symlink};", "fs::"),
        ("let r = Repo::discover(p)?;", "Repo::discover"),
        ("x = vr_fs::ops::trash(&ps);", "vr_fs::ops::"),
        (
            "drop(vr_fs::FileIndex::build_roots(r, tx));",
            "FileIndex::build",
        ),
        (
            "let p = vr_search::plan_replace_roots(&r, q, w, d);",
            "plan_replace",
        ),
        (
            "let r = vr_search::apply_replace(&fp, &p);",
            "apply_replace",
        ),
        ("fs: Arc::new(LocalFs::new()),", "LocalFs::new"),
        ("match doc.reload() {", ".reload()"),
        ("doc.save_as(target)", ".save_as"),
        ("doc.save_as_seen(target, seen)", ".save_as"),
        ("if let Err(e) = w.watch(p) {}", ".watch("),
        ("let _ = w.watch_dir(d);", ".watch_dir("),
        ("let t = p.read_link()?;", ".read_link()"),
        ("if p.try_exists()? {}", ".try_exists()"),
        ("let r = doc.save();", ".save()"),
        ("let r = Document::save(&mut doc);", "Document::save"),
        ("let v = DiskVersion::of_local(&p)?;", "DiskVersion::of_"),
        ("let p = at.on(place)?;", ".on("),
        ("dir.and_then(|d| d.on(place))", ".on("),
        ("let p = At::on(&at, place)?;", "At::on("),
    ];
    for (line, want) in samples {
        assert_eq!(patterns_of(line), vec![want], "{line}");
    }
    // `.on()` without an argument, and other names ending in `on`, are no `At::on`.
    for line in [
        "let mut s = f.on();",
        "let v = x.json(p);",
        "let b = s.on_change(f);",
    ] {
        assert!(patterns_of(line).is_empty(), "{line}");
    }
}

#[test]
fn place_audit_other_meaning_is_scoped_to_its_prefix() {
    let src = "if let Err(e) = s.reload() {}\n";
    assert!(scan_in("orch/merge.rs", src).is_empty());
    assert_eq!(scan_in("ai/board_tab.rs", src).len(), 1);
    assert_eq!(scan_in("app.rs", src).len(), 1);
    // Only the named pattern: a real call in an orch file still counts.
    assert_eq!(
        scan_in("orch/merge.rs", "std::fs::write(p, b)?;\n").len(),
        1
    );
    // The explorer's `reload(dir)` takes a folder and lists it through the window's fs.
    assert!(scan_in("commands/explorer.rs", "ex.reload(&d);\n").is_empty());
}

#[test]
fn place_audit_scanner_skips_comments_literals_and_other_names() {
    let src = r##"
// std::fs::write in a comment
/// Uses `std::fs` in a doc comment.
let s = "std::fs::write(p)";
let r = r"fs::read";
let h = r#"File::open"#;
let c = '{';
/* fs::write(a)
   File::create(b) */
use vr_fs::LocalFs;
let node_fs::x = 1;
let f = self.fs.children();
use vr_remote::fs::RemoteFs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::fs::PermissionsExt;
"##;
    assert_eq!(scan(src), vec![], "{src}");
}

#[test]
fn place_audit_scanner_skips_cfg_test_items_and_marked_lines() {
    let src = "\
fn real() {
    let a = std::fs::read(p); // place: local-state
    let b = vr_fs::ops::create_file(p); // place: local
    if p.exists() {} // place: guarded
}
#[cfg(test)]
mod tests {
    fn t() {
        std::fs::write(p, \"}\").unwrap();
        let c = '}';
    }
}
#[cfg(test)]
ran: Vec::new(),
#[cfg(test)]
#[allow(dead_code)]
fn helper() { let _ = File::open(p); }
fn after() {
    let d = File::open(p);
}
";
    let hits = scan(src);
    let marked: Vec<usize> = hits.iter().filter(|h| h.marked).map(|h| h.line).collect();
    assert_eq!(marked, vec![2, 3, 4], "{hits:?}");
    let plain: Vec<&Hit> = hits.iter().filter(|h| !h.marked).collect();
    assert_eq!(plain.len(), 1, "{hits:?}");
    assert_eq!(plain[0].pattern, "File::");
    assert_eq!(plain[0].line, 19);
}

#[test]
fn place_audit_classifies_test_and_local_state_files() {
    assert!(is_test_file("app_tests.rs"));
    assert!(is_test_file("ssh/tests.rs"));
    assert!(is_test_file("ui/tests/preview.rs"));
    assert!(!is_test_file("app.rs"));
    assert!(is_local_state("ssh/config.rs"));
    assert!(is_local_state("theme/ansi.rs"));
    assert!(is_local_state("ai/history.rs"));
    assert!(!is_local_state("ai/spawn.rs"));
    assert!(!is_local_state("sessions.rs"));
}

#[test]
fn place_audit_hiding_imports_are_found() {
    for line in [
        "use std::fs::write;",
        "use std::fs::{self, read_to_string};",
        "use std::fs::{File, remove_file as rm};",
        "use std::fs as f;",
        "pub(crate) use std::fs::read;",
        "use std::process::Command as C;",
        "use std::process::{Command as Cmd, Stdio};",
        "use std::os::unix::fs::symlink;",
    ] {
        assert!(hiding_import(line), "{line}");
    }
    for line in [
        "use std::fs;",
        "use std::fs::{self, File, OpenOptions};",
        "use std::process::{Command, Stdio};",
        "use std::process::Command;",
        "use std::os::unix::fs::{MetadataExt, PermissionsExt};",
        "use vr_fs::ops::trash as t;",
        "let x = 1; // use std::fs::write;",
    ] {
        let (code, _) = code_of(line, &mut Carry::Code);
        assert!(!hiding_import(&code), "{line}");
    }
}

#[test]
fn place_audit_marker_inside_a_string_exempts_nothing() {
    let src = "notice(\"done // place: guarded\"); std::fs::write(p, b);\n";
    let hits = scan(src);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(!hits[0].marked, "{hits:?}");
}

#[test]
fn place_audit_marked_lines_are_reported_as_marked() {
    let src = "let a = std::fs::read(p); // place: local-state\nlet b = File::open(p);\n";
    let hits = scan(src);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits[0].marked && !hits[1].marked, "{hits:?}");
}

/// S2: `MARKED` counts each marker word on its own; `local` is a word of its own, not a prefix
/// of `local-state` or `local-only`. S13a: `fenced` (the retired fence) exempts nothing.
#[test]
fn place_audit_marker_words_are_exact() {
    let src = "\
let a = std::fs::read(p); // place: local-state (config)
let b = std::fs::read(p); // place: local (a LocalPath)
let c = std::fs::read(p); // place: local-only (SEC-O13)
let d = std::fs::read(p); // place: fenced
// place: local
let e = File::open(p);
let f = File::open(p); // place: localish
let g = File::open(p); // place: local_state
let h = File::open(p); // place: local2
let i = File::open(p); // place: guarded(why)
let j = File::open(p); // place: local, typed
let k = at.on(place); // place: own-place (its own git)
";
    let hits = scan(src);
    let words: Vec<(usize, &str)> = hits.iter().map(|h| (h.line, h.marker)).collect();
    assert_eq!(
        words,
        vec![
            (1, "local-state"),
            (2, "local"),
            (3, ""),
            (4, ""),
            (6, "local"),
            (7, ""),
            (8, ""),
            (9, ""),
            (10, "guarded"),
            (11, ""),
            (12, "own-place")
        ],
        "{hits:?}"
    );
    let found: BTreeMap<String, Vec<Hit>> = [("x.rs".to_string(), hits)].into_iter().collect();
    assert_eq!(
        table(&found),
        "    (\"x.rs\", \"guarded\", 1),\n    (\"x.rs\", \"local\", 2),\n    \
         (\"x.rs\", \"local-state\", 1),\n    (\"x.rs\", \"own-place\", 1),\n"
    );
}

#[test]
fn place_audit_marker_block_above_covers_only_the_next_line() {
    let src = "\
// place: guarded (why)
// more words
let Ok(a) = std::fs::canonicalize(p) else {
let b = File::open(p);
// place: guarded (why)

let c = File::open(p);
let d = \"// place: guarded\";
let e = File::open(p);
";
    let hits = scan(src);
    let marked: Vec<(usize, bool)> = hits.iter().map(|h| (h.line, h.marked)).collect();
    assert_eq!(
        marked,
        vec![(3, true), (4, false), (7, false), (9, false)],
        "{hits:?}"
    );
}

#[test]
fn place_audit_cfg_test_last_field_without_comma_hides_nothing_after_it() {
    let src = "\
struct X {
    a: u8,
    #[cfg(test)]
    ran: Vec<u8>
}
impl X {
    fn f() { let _ = File::open(p); }
}
";
    let hits = scan(src);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].line, 7);
}

/// Functions of [`LOCAL_STATE`] files that are also handed workspace paths (a tab's path, a
/// watch event's path): their file is exempt from the audit, so each must check the place
/// before its first disk call, or a server path is resolved on the local disk. `(file,
/// function, guard)`; add a row when an exempt helper starts taking such paths.
const LOCAL_STATE_ENTRIES: &[(&str, &str, &str)] = &[
    // `close_doc`, `rewatch`, a save and every watch event ask whether a path is
    // settings.toml or keymap.toml (QC R29b: a remote tab's close resolved its server path).
    ("config_reload.rs", "fn config_kind(", "!place.is_local()"),
];

/// What counts as a disk call inside a [`LOCAL_STATE_ENTRIES`] function.
const ENTRY_DISK_CALLS: &[&str] = &["identity(", "canonicalize", "std::fs", "fs::", "metadata("];

#[test]
fn place_audit_local_state_entries_check_the_place_before_the_disk() {
    for (rel, func, guard) in LOCAL_STATE_ENTRIES {
        let src = std::fs::read_to_string(src_dir().join(rel)).unwrap();
        let start = src.find(func).unwrap_or_else(|| panic!("{rel}: no {func}"));
        let body = &src[start..];
        // The function ends at the first closing brace at its own (method) indent.
        let body = &body[..body.find("\n    }\n").unwrap_or(body.len())];
        let at_guard = body
            .find(guard)
            .unwrap_or_else(|| panic!("{rel} {func}: no `{guard}` check"));
        let first_disk = ENTRY_DISK_CALLS
            .iter()
            .filter_map(|c| body.find(c))
            .min()
            .unwrap_or(body.len());
        assert!(
            at_guard < first_disk,
            "{rel} {func}: a disk call comes before `{guard}`"
        );
    }
}
