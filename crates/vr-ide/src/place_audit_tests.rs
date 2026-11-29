//! R34: source audit of local disk and process calls in vr-ide (SEC-R8, AC-R17, plan "Missed
//! local path" layer 4). A remote window must reach the disk only through `App::fs()` and the
//! fenced entry points of the lower crates; a direct `std::fs` call in vr-ide is caught here, not
//! at run time. Every test name starts with `place_audit`.
//!
//! Ratchet: each non-test source file may hold at most its [`BASELINE`] count of audited lines
//! (a file without a row: none). Counts may only go down; R35 switches the audit to strict (every
//! count zero). A line is exempt when the file is on [`LOCAL_STATE`] (vr-ide's own state, each
//! with a runtime check of its own) or when it carries one of the [`MARKERS`].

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
];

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
    "session.rs",
    "theme.rs",
    "theme/",
    "ai/accounts.rs",
    "ai/login.rs",
    "ai/usage.rs",
    "ai/limits.rs",
    "ai/history.rs",
    // The team copy under `<state>/team` (fd-based, its own root checks, SEC-T1/T2) and the
    // build-time walk of `assets/team` (compiled into build.rs and tests only).
    "ai/team.rs",
    "ai/team_manifest.rs",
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
    "orch/shim.rs",
];

/// A line whose `//` comment (never a string literal) carries one of these says why its local
/// call is safe in a remote window: it touches vr-ide's own state, it goes through a fenced
/// entry point, or the command guard keeps a remote window from reaching it.
const MARKERS: &[&str] = &[
    "// place: local-state",
    "// place: fenced",
    "// place: guarded",
];

/// Audited lines per file (path beneath `src/`) when the audit was added (R34). A count may only
/// go down: lower it in the same change that removes or marks a line.
const BASELINE: &[(&str, usize)] = &[
    ("ai/changes.rs", 105),
    ("ai/mod.rs", 4),
    ("ai/picker.rs", 2),
    ("ai/restore.rs", 2),
    ("ai/review.rs", 1),
    ("ai/spawn.rs", 3),
    ("app.rs", 2),
    ("app_workspace.rs", 3),
    ("commands/completion.rs", 1),
    ("commands/explorer.rs", 11),
    ("commands/file.rs", 4),
    ("commands/search.rs", 5),
    ("commands/slash.rs", 10),
    ("commands/ssh.rs", 1),
    ("commands/terminal.rs", 4),
    ("folder_picker.rs", 5),
    ("git.rs", 5),
    ("ui/ai_changes.rs", 1),
    ("workspace.rs", 7),
];

/// Marked lines per file (path beneath `src/`). A marker is a reviewed exception, so a new one
/// needs a row change here too; counts may only go down, like [`BASELINE`].
const MARKED: &[(&str, usize)] = &[
    ("git.rs", 2),
    // local-only (SEC-O13)
    ("orch/mcp.rs", 1),
    // local-only (SEC-O13)
    ("orch/peer.rs", 1),
    // local-only (SEC-O13)
    ("orch/tools.rs", 1),
];

/// One audited line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    line: usize,
    pattern: &'static str,
    text: String,
    /// The line's comment carries one of the [`MARKERS`].
    marked: bool,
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
/// the server's file system (every call goes through the helper), never the local disk.
fn has(code: &str, pattern: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(pattern).any(|(at, _)| {
        !matches!(pattern, "fs::" | "File::")
            || (code[..at].chars().next_back().is_none_or(|c| !ident(c))
                && !(pattern == "fs::" && code[..at].ends_with("vr_remote::")))
    })
}

/// The audited lines of one source file (comments, literals and `#[cfg(test)]` items skipped);
/// a line whose `//` comment carries one of the [`MARKERS`] comes back with `marked` set.
fn scan(src: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut carry = Carry::Code;
    // Brace depth of the `#[cfg(test)]` item being skipped, once its first `{` is seen.
    let mut test_item: Option<i64> = None;
    let mut pending_test = false;
    for (n, line) in src.lines().enumerate() {
        let (code, comment) = code_of(line, &mut carry);
        let trimmed = code.trim();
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
        if let Some(pattern) = PATTERNS.iter().find(|p| has(&code, p)) {
            hits.push(Hit {
                line: n + 1,
                pattern,
                text: line.trim().to_string(),
                marked: MARKERS.iter().any(|m| comment.contains(m)),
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
            (rel, scan(&src))
        })
        .filter(|(_, hits)| !hits.is_empty())
        .collect()
}

/// The table as it would be pasted into [`BASELINE`] (`marked` false) or [`MARKED`].
fn table(found: &BTreeMap<String, Vec<Hit>>, marked: bool) -> String {
    found
        .iter()
        .map(|(rel, hits)| (rel, hits.iter().filter(|h| h.marked == marked).count()))
        .filter(|(_, n)| *n > 0)
        .map(|(rel, n)| format!("    (\"{rel}\", {n}),\n"))
        .collect()
}

/// Files whose `marked` (or unmarked) lines exceed their row in `rows`, with those lines.
fn above(found: &BTreeMap<String, Vec<Hit>>, rows: &[(&str, usize)], marked: bool) -> Vec<String> {
    let mut over = Vec::new();
    for (rel, hits) in found {
        let hits: Vec<&Hit> = hits.iter().filter(|h| h.marked == marked).collect();
        let allowed = rows.iter().find(|(f, _)| f == rel).map_or(0, |(_, n)| *n);
        if hits.len() > allowed {
            let lines: Vec<String> = hits
                .iter()
                .map(|h| format!("    {rel}:{} [{}] {}", h.line, h.pattern, h.text))
                .collect();
            over.push(format!(
                "{rel}: {} lines, row {allowed}\n{}",
                hits.len(),
                lines.join("\n")
            ));
        }
    }
    over
}

// ---- the audit ------------------------------------------------------------------------------

#[test]
fn place_audit_no_file_rises_above_its_baseline() {
    let found = audit();
    let over = above(&found, BASELINE, false);
    assert!(
        over.is_empty(),
        "local disk or process calls above the baseline. Reach the disk through `App::fs()` or a \
         fenced entry point, or mark a line that is safe in a remote window with \
         `// place: local-state | fenced | guarded` (and add it to MARKED).\n{}\n\n\
         current unmarked counts:\n{}\ncurrent marked counts:\n{}",
        over.join("\n"),
        table(&found, false),
        table(&found, true)
    );
}

#[test]
fn place_audit_no_file_has_more_marked_lines_than_its_row() {
    let found = audit();
    let over = above(&found, MARKED, true);
    assert!(
        over.is_empty(),
        "new `// place:` markers: each is a reviewed exception; list the file in MARKED.\n{}\n\n\
         current marked counts:\n{}",
        over.join("\n"),
        table(&found, true)
    );
}

#[test]
fn place_audit_baseline_rows_name_live_audited_files_once() {
    let files: Vec<String> = sources().into_iter().map(|(rel, _)| rel).collect();
    for (name, rows) in [("BASELINE", BASELINE), ("MARKED", MARKED)] {
        let mut seen = std::collections::HashSet::new();
        for (rel, n) in rows {
            assert!(seen.insert(*rel), "{name} {rel}: two rows");
            assert!(*n > 0, "{name} {rel}: a zero row; drop it");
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
        let mut sorted: Vec<&str> = rows.iter().map(|(f, _)| *f).collect();
        sorted.sort();
        assert_eq!(
            sorted,
            rows.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            "{name} rows in path order"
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
        ("let r = Repo::discover(p)?;", "Repo::discover"),
        ("x = vr_fs::ops::trash(&ps);", "vr_fs::ops::"),
    ];
    for (line, want) in samples {
        assert_eq!(patterns_of(line), vec![want], "{line}");
    }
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
"##;
    assert_eq!(scan(src), vec![], "{src}");
}

#[test]
fn place_audit_scanner_skips_cfg_test_items_and_marked_lines() {
    let src = "\
fn real() {
    let a = std::fs::read(p); // place: local-state
    let b = vr_fs::ops::create_file(p); // place: fenced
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
fn place_audit_marker_inside_a_string_exempts_nothing() {
    let src = "notice(\"done // place: fenced\"); std::fs::write(p, b);\n";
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
    ("config_reload.rs", "fn config_kind(", "self.is_remote()"),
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
