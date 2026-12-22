//! Source audit of the SSH surface (SEC-S2-18, SEC-S2-25, SEC-S2-26, AC-1).
//!
//! The non-test code of every crate is read line by line (comments and test-only items left
//! out) and held to fixed tables:
//! - every ssh spawn goes through `SshEndpoint::command` and is one of the allowed kinds: the
//!   master, a channel, a control request (`-O check` / `-O exit`), the config query (`-G`) and
//!   the version check (`-V`); nothing else builds a process whose program names ssh;
//! - the ssh path (`find_ssh`) goes straight into `SshEndpoint::new`, and `SshEndpoint::ssh` is a
//!   private field read only by the endpoint's own methods the tables list, so the path reaches no
//!   other process builder;
//! - `ssh-keygen` appears only as text (the hint vr-ide shows and copies, never runs);
//! - `known_hosts` is only parsed from `ssh -G` and read, never written;
//! - AC-1: no command, palette title, slash command or key binding names SSH.
//!
//! A new line that names one of these fails here until the table says why it is allowed.

use std::path::{Path, PathBuf};

use vr_config::{DEFAULT_KEYMAP, Keymap};
use vr_ide::commands::all_commands;
use vr_ide::commands::slash::SLASH_COMMANDS;
use vr_ide::i18n::{Lang, command_title};

/// A code line of a source file: its repo-relative path, line number and text without comments.
#[derive(Debug)]
struct Line {
    file: String,
    no: usize,
    code: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A file of a crate's `src` tree that holds test code only.
fn test_only(rel: &Path) -> bool {
    let name = rel.file_name().unwrap_or_default().to_string_lossy();
    name.ends_with("_tests.rs")
        || matches!(&*name, "tests.rs" | "testutil.rs" | "testkit.rs")
        || rel
            .components()
            .any(|c| matches!(c.as_os_str().to_str(), Some("tests" | "testkit")))
}

/// An attribute that limits the next item to test builds (or the test-only features).
fn test_attr(t: &str) -> bool {
    [
        "#[cfg(test",
        "#[cfg(all(test",
        "#[cfg(any(test",
        "#[cfg(feature = \"testkit\")]",
        "#[cfg(feature = \"test-util\")]",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

/// Per line of `src`: the text without comments (string contents kept) and the text without
/// comments, strings and char literals (for brace counting).
fn split_lines(src: &str) -> Vec<(String, String)> {
    #[derive(Clone, Copy, PartialEq)]
    enum S {
        Code,
        LineComment,
        Block(u32),
        Str,
        Raw(usize),
    }
    let chars: Vec<char> = src.chars().collect();
    let mut out = vec![(String::new(), String::new())];
    let mut s = S::Code;
    let mut i = 0;
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\n' {
            if s == S::LineComment {
                s = S::Code;
            }
            out.push((String::new(), String::new()));
            i += 1;
            continue;
        }
        let (code, bare) = out.last_mut().unwrap();
        match s {
            S::LineComment => {}
            S::Block(d) => {
                if c == '*' && next == Some('/') {
                    s = if d == 1 { S::Code } else { S::Block(d - 1) };
                    i += 1;
                } else if c == '/' && next == Some('*') {
                    s = S::Block(d + 1);
                    i += 1;
                }
            }
            S::Str => {
                code.push(c);
                if c == '\\' {
                    if let Some(n) = next.filter(|n| *n != '\n') {
                        code.push(n);
                        i += 1;
                    }
                } else if c == '"' {
                    bare.push('"');
                    s = S::Code;
                }
            }
            S::Raw(hashes) => {
                code.push(c);
                if c == '"' && (1..=hashes).all(|k| chars.get(i + k) == Some(&'#')) {
                    for _ in 0..hashes {
                        code.push('#');
                    }
                    bare.push('"');
                    i += hashes;
                    s = S::Code;
                }
            }
            S::Code => {
                if c == '/' && next == Some('/') {
                    s = S::LineComment;
                } else if c == '/' && next == Some('*') {
                    s = S::Block(1);
                    i += 1;
                } else if c == '"' {
                    code.push(c);
                    bare.push(c);
                    s = S::Str;
                } else if c == 'r'
                    && (i == 0
                        || !ident(chars[i - 1])
                        || (chars[i - 1] == 'b' && (i < 2 || !ident(chars[i - 2]))))
                    && matches!(next, Some('"' | '#'))
                {
                    let hashes = chars[i + 1..].iter().take_while(|c| **c == '#').count();
                    if chars.get(i + 1 + hashes) == Some(&'"') {
                        code.push('r');
                        code.extend(std::iter::repeat_n('#', hashes));
                        code.push('"');
                        bare.push('"');
                        i += 1 + hashes;
                        s = S::Raw(hashes);
                    } else {
                        code.push(c);
                        bare.push(c);
                    }
                } else if c == '\'' {
                    // A char literal (`'{'`, `'\n'`, `'\u{7f}'`); a lifetime has no closing quote
                    // right after its first char.
                    let end = if next == Some('\\') {
                        chars[i + 2..]
                            .iter()
                            .position(|c| *c == '\'')
                            .map(|p| i + 2 + p)
                    } else if chars.get(i + 2) == Some(&'\'') {
                        Some(i + 2)
                    } else {
                        None
                    };
                    match end {
                        Some(e) => {
                            code.extend(&chars[i..=e]);
                            bare.push_str("' '");
                            i = e;
                        }
                        None => {
                            code.push(c);
                            bare.push(c);
                        }
                    }
                } else {
                    code.push(c);
                    bare.push(c);
                }
            }
        }
        i += 1;
    }
    out
}

/// `t` without its leading attributes (`#[...]`, brackets matched).
fn strip_attrs(mut t: &str) -> &str {
    while let Some(rest) = t.strip_prefix("#[") {
        let mut depth = 1;
        let end = rest.char_indices().find_map(|(i, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(i)
        });
        match end {
            Some(i) => t = rest[i + 1..].trim_start(),
            None => return "",
        }
    }
    t
}

/// The first word of an item (after `pub`, `pub(...)`, `async`, `unsafe`, `extern "C"`) is one
/// that starts a function, type, module, impl, use, const, static or macro: such an item ends at
/// its `;` or its closing brace, never at a comma.
fn starts_item(t: &str) -> bool {
    let mut words = t.split_whitespace().peekable();
    // A qualifier, or the ABI string of `extern "C"`.
    while words
        .next_if(|w| {
            *w == "pub"
                || w.starts_with("pub(")
                || w.starts_with('"')
                || matches!(*w, "async" | "unsafe" | "extern")
        })
        .is_some()
    {}
    words.next().is_some_and(|w| {
        matches!(
            w,
            "fn" | "struct"
                | "enum"
                | "union"
                | "impl"
                | "mod"
                | "trait"
                | "use"
                | "const"
                | "static"
                | "type"
                | "macro_rules!"
        ) || w.starts_with("fn") && !w[2..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

/// The non-test code lines of `src`: comments removed, items under a test-only attribute left
/// out. An item is counted by brackets: it ends where its braces close, at its `;`, at its
/// comma when it is a field, a struct-literal field, a variant or a match arm without braces,
/// or where the block around it closes (that line is kept).
fn code_lines(src: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut skip = false;
    let mut depth = 0i32;
    let mut opened = false;
    let mut item = false;
    let mut started = false;
    for (n, (code, bare)) in split_lines(src).into_iter().enumerate() {
        let t = code.trim();
        if !skip && test_attr(t) {
            skip = true;
            depth = 0;
            opened = false;
            item = false;
            started = false;
        }
        if skip {
            let rest = strip_attrs(t);
            if !started && !rest.is_empty() {
                started = true;
                item = starts_item(rest);
            }
            let mut outer_closed = false;
            for c in bare.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '(' | '[' => depth += 1,
                    '}' | ')' | ']' => depth -= 1,
                    _ => {}
                }
                if depth < 0 {
                    outer_closed = true;
                    break;
                }
            }
            if outer_closed {
                // The block around the item closed on this line: the item ended before it.
                skip = false;
                out.push((n + 1, code));
                continue;
            }
            let ends = if opened {
                depth <= 0
            } else {
                started && depth == 0 && (t.ends_with(';') || (!item && t.ends_with(',')))
            };
            if ends {
                skip = false;
            }
            continue;
        }
        if !code.trim().is_empty() {
            out.push((n + 1, code));
        }
    }
    out
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// Every non-test code line of every crate's `src` tree.
fn product_code() -> Vec<Line> {
    let root = repo_root();
    let mut crates: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path().join("src"))
        .filter(|p| p.is_dir())
        .collect();
    crates.sort();
    assert!(crates.len() >= 10, "every crate is read: {crates:?}");
    let mut lines = Vec::new();
    for src in crates {
        let mut files = Vec::new();
        rs_files(&src, &mut files);
        for f in files {
            let rel = f.strip_prefix(&root).unwrap().to_path_buf();
            if test_only(
                rel.strip_prefix(rel.iter().take(3).collect::<PathBuf>())
                    .unwrap(),
            ) {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            for (no, code) in code_lines(&text) {
                lines.push(Line {
                    file: rel.to_string_lossy().into_owned(),
                    no,
                    code,
                });
            }
        }
    }
    lines
}

/// An allowed line: the file it is in, a part of its code, how many lines of that file hold it,
/// and why it is allowed.
type Allowed = (&'static str, &'static str, usize, &'static str);

/// Holds the `hits` (lines one of the audits picked) to `table`: every hit matches an entry, and
/// each entry matches exactly its number of lines. Returns what is wrong.
fn against(hits: &[&Line], table: &[Allowed]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut seen = vec![0usize; table.len()];
    for l in hits {
        match table
            .iter()
            .position(|(f, part, _, _)| l.file == *f && l.code.contains(part))
        {
            Some(i) => seen[i] += 1,
            None => wrong.push(format!(
                "{}:{}: not on the list: {}",
                l.file,
                l.no,
                l.code.trim()
            )),
        }
    }
    for ((f, part, want, why), got) in table.iter().zip(seen) {
        if got != *want {
            wrong.push(format!(
                "{f}: {got} line(s) hold `{part}` ({why}), want {want}"
            ));
        }
    }
    wrong
}

/// SEC-S2-26: the ssh spawns. `SshEndpoint::command` is the one place that builds the ssh
/// process; every call of a `.command(` method is one of the allowed kinds.
const SPAWNS: &[Allowed] = &[
    (
        "crates/vr-remote/src/ssh/argv.rs",
        "Command::new(&self.ssh)",
        1,
        "SshEndpoint::command: the ssh process, argv only",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "ep.command(&words)",
        1,
        "the master (master_argv)",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "ep.command(&[\"-V\".into()])",
        1,
        "the version check before the master (ssh -V, D-SSH2-61)",
    ),
    (
        "crates/vr-remote/src/ssh/control.rs",
        "ep.command(&argv::config(ep))",
        1,
        "the config query (ssh -G)",
    ),
    (
        "crates/vr-remote/src/ssh/control.rs",
        "ep.command(&argv::control(self, ep, \"check\"))",
        2,
        "the control check (ssh -O check)",
    ),
    (
        "crates/vr-remote/src/ssh/control.rs",
        "ep.command(&argv::control(self, ep, \"exit\"))",
        1,
        "the control exit (ssh -O exit)",
    ),
    (
        "crates/vr-remote/src/ssh/install.rs",
        "self.ep.command(&argv)",
        2,
        "a channel over the master (argv::channel)",
    ),
    (
        "crates/vr-ide/src/app.rs",
        "place_table::command(name)",
        1,
        "a place-table lookup, not a spawn",
    ),
];

/// Builders of a process: none but `SshEndpoint::command` names ssh.
const BUILDERS: &[&str] = &["Command::new(", "CommandBuilder::new("];

/// Where `code` calls one of the [`BUILDERS`] (a whole name: `RemoteCommand::new(` is not one),
/// the text after the opening parenthesis.
fn builder_args(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for b in BUILDERS {
        for (at, _) in code.match_indices(b) {
            let whole = !code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            if whole {
                out.push(code[at + b.len()..].trim_start());
            }
        }
    }
    out
}

#[test]
fn ssh_sources_every_ssh_spawn_is_on_the_allow_list() {
    let code = product_code();
    let calls: Vec<&Line> = (code.iter())
        .filter(|l| {
            l.code.contains(".command(")
                || l.code.contains("::command(")
                || l.code.contains("Command::new(&self.ssh)")
        })
        .collect();
    let mut wrong = against(&calls, SPAWNS);
    for l in &code {
        let builds = !builder_args(&l.code).is_empty();
        if builds
            && l.code.to_lowercase().contains("ssh")
            && !l.code.contains("Command::new(&self.ssh)")
        {
            wrong.push(format!(
                "{}:{}: builds a process naming ssh: {}",
                l.file,
                l.no,
                l.code.trim()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SEC-S2-26: every string literal of shipped code that names ssh as a program
/// ([`names_ssh_word`]: `"ssh"`, a command line starting `"ssh "`, a path ending in `/ssh`). A
/// program passed as a variable or an argv handed to a runner names ssh through one of these, or
/// through the path `find_ssh` returns, which [`ssh_sources_find_ssh_feeds_only_the_endpoints`]
/// and [`ssh_sources_every_endpoint_path_read_is_listed`] follow.
const SSH_WORDS: &[Allowed] = &[
    (
        "crates/vr-remote/src/ssh/argv.rs",
        "vr_core::find_program(\"ssh\", path_env)",
        1,
        "find_ssh: the path SshEndpoint::command runs",
    ),
    (
        "crates/vr-ide/src/links.rs",
        "\"ssh\",",
        1,
        "REMOTE_PROGRAMS: a foreground program's name is compared, nothing is run",
    ),
    (
        "crates/vr-remote/src/error.rs",
        "#[error(\"ssh ",
        2,
        "error text",
    ),
    (
        "crates/vr-remote/src/error.rs",
        "format!(\"ssh ended (exit code {c})",
        1,
        "error text",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "#[error(\"ssh ",
        2,
        "error text",
    ),
    (
        "crates/vr-remote/src/ssh/process.rs",
        "io::Error::other(\"ssh pipes missing\")",
        1,
        "error text",
    ),
];

/// `code` holds a string literal that names ssh as a program: `"ssh"`, a command line starting
/// `"ssh "`, or a path to it (`"/usr/bin/ssh"`, `"{dir}/ssh -T …"`).
fn names_ssh_word(code: &str) -> bool {
    code.contains("\"ssh\"")
        || code.contains("\"ssh ")
        || code.contains("/ssh\"")
        || code.contains("/ssh ")
}

#[test]
fn ssh_sources_every_ssh_word_is_listed() {
    let code = product_code();
    let hits: Vec<&Line> = code.iter().filter(|l| names_ssh_word(&l.code)).collect();
    let wrong = against(&hits, SSH_WORDS);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The forms of an ssh program name the word audit picks, and the ssh-named text it leaves.
#[test]
fn ssh_sources_ssh_word_forms() {
    for hit in [
        r#"Command::new("ssh")"#,
        r#"sh("ssh -T host")"#,
        r#"const P: &str = "/usr/bin/ssh";"#,
        r#"format!("{dir}/ssh")"#,
        r#"format!("{dir}/ssh -T {host}")"#,
        r#"dir.join("bin/ssh")"#,
    ] {
        assert!(names_ssh_word(hit), "{hit}");
    }
    for miss in [
        r#"home.join(".ssh")"#,
        r#""~/.ssh/config""#,
        r#""ssh-keygen -R host""#,
        r#"app.ssh.registry"#,
    ] {
        assert!(!names_ssh_word(miss), "{miss}");
    }
}

/// Every process builder of shipped code whose program is not a string literal, and the program
/// it runs. A literal program is checked by [`ssh_sources_every_ssh_spawn_is_on_the_allow_list`].
const PROGRAMS: &[Allowed] = &[
    (
        "crates/vr-remote/src/ssh/argv.rs",
        "Command::new(&self.ssh)",
        1,
        "ssh (SshEndpoint::command, held to SPAWNS)",
    ),
    (
        "crates/vr-git/src/cmd.rs",
        "Command::new(&self.inner.exe)",
        1,
        "git, the binary vr-git found",
    ),
    (
        "crates/vr-media/src/launch.rs",
        "Command::new(job.program)",
        1,
        "a media helper on this machine, by absolute path: ffprobe and ffmpeg (find_program), \
         or this binary as the SVG drawing child (/proc/self/exe)",
    ),
    (
        "crates/vr-ide/src/desktop.rs",
        "Command::new(prog)",
        1,
        "update-desktop-database, found on PATH by that name",
    ),
    (
        "crates/vr-ide/src/links.rs",
        "Command::new(program)",
        1,
        "the system opener (OPENER: xdg-open / open)",
    ),
    (
        "crates/vr-ide/src/main.rs",
        "Command::new(exe)",
        1,
        "vr-ide itself (current_exe) in a session of its own",
    ),
    (
        "crates/vr-ide/src/reload.rs",
        "Command::new(exe)",
        1,
        "the new vr-ide binary's probe",
    ),
    (
        "crates/vr-ide/src/reload.rs",
        "Command::new(&plan.exe)",
        1,
        "the new vr-ide binary a reload starts",
    ),
    (
        "crates/vr-remote/src/fetch.rs",
        "Command::new(curl)",
        1,
        "curl, found on PATH by that name (find_curl)",
    ),
    (
        "crates/vr-server/src/pty.rs",
        "Command::new(&l.program)",
        1,
        "the server's PTY program (its shell), on the server",
    ),
    (
        "crates/vr-term/src/terminal.rs",
        "CommandBuilder::new(&opts.shell)",
        1,
        "the local terminal's shell",
    ),
];

#[test]
fn ssh_sources_every_program_variable_is_listed() {
    let code = product_code();
    let hits: Vec<&Line> = code
        .iter()
        .filter(|l| builder_args(&l.code).iter().any(|a| !a.starts_with('"')))
        .collect();
    let wrong = against(&hits, PROGRAMS);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `code` names `word` as a whole identifier.
fn names_ident(code: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word)
        .any(|(at, _)| !code[..at].ends_with(ident) && !code[at + word.len()..].starts_with(ident))
}

/// SEC-S2-26: every shipped line that names `find_ssh` (the path of the local ssh). Each call
/// is `let ssh = find_ssh(…)` followed at once by `SshEndpoint::new(` taking `ssh` as its first
/// argument, so the path moves into the endpoint and no other use of it compiles
/// ([`ssh_sources_find_ssh_feeds_only_the_endpoints`]).
const FIND_SSH: &[Allowed] = &[
    (ENDPOINT_FILE, "pub fn find_ssh(", 1, "the definition"),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "find_ssh",
        2,
        "the import and MasterBackend::plan's endpoint",
    ),
    (
        "crates/vr-ide/src/remote/connect.rs",
        "find_ssh",
        2,
        "the import and SshBackend::plan's endpoint",
    ),
];

/// Every shipped line that builds an `SshEndpoint` or names it as a path, an alias or a rename
/// ([`endpoint_builds`]). Outside its own module only `SshEndpoint::new` can build one (the `ssh`
/// field is private), so each caller is listed with where its program comes from.
const ENDPOINTS: &[Allowed] = &[
    (
        ENDPOINT_FILE,
        "pub struct SshEndpoint {",
        1,
        "the declaration",
    ),
    (
        ENDPOINT_FILE,
        "impl SshEndpoint {",
        1,
        "its methods (the reads of `self.ssh` are held by PATH_READS)",
    ),
    (
        ENDPOINT_FILE,
        "impl fmt::Debug for SshEndpoint {",
        1,
        "Debug without the ssh path",
    ),
    (
        ENDPOINT_FILE,
        ") -> Self {",
        1,
        "SshEndpoint::new's signature",
    ),
    (
        ENDPOINT_FILE,
        "Self {",
        1,
        "SshEndpoint::new: the one literal, `ssh` as given",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "let ep = SshEndpoint::new(",
        1,
        "MasterBackend::plan: ssh from find_ssh",
    ),
    (
        "crates/vr-ide/src/remote/connect.rs",
        "let ep = SshEndpoint::new(",
        1,
        "SshBackend::plan: ssh from find_ssh",
    ),
];

/// `code` builds an `SshEndpoint` or names one other than as a type: `SshEndpoint` followed by
/// ` {` (a literal, a pattern, a declaration or an impl), `<SshEndpoint>::`, `for SshEndpoint` (any impl of a trait for it), `::` (`new` or another associated
/// item, also as a function value) or ` as ` (a rename), or after `=` (a type alias); in the
/// endpoint's own file also `Self {` and `Self::`.
fn endpoint_builds(file: &str, code: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let named = code.match_indices("SshEndpoint").any(|(at, w)| {
        let (before, rest) = (&code[..at], &code[at + w.len()..]);
        !before.ends_with(ident)
            && !rest.starts_with(ident)
            && (rest.trim_start().starts_with('{')
                || (before.trim_end().ends_with('<') && rest.starts_with(">::"))
                || before.trim_end().ends_with(" for")
                || rest.starts_with("::")
                || rest.starts_with(" as ")
                || before.trim_end().ends_with('='))
    });
    let own = file == ENDPOINT_FILE && (code.contains("Self {") || code.contains("Self::"));
    named || own
}

#[test]
fn ssh_sources_find_ssh_feeds_only_the_endpoints() {
    let code = product_code();
    let mut wrong = Vec::new();
    let mut hits = Vec::new();
    for (i, l) in code.iter().enumerate() {
        if !names_ident(&l.code, "find_ssh") {
            continue;
        }
        hits.push(l);
        let t = l.code.trim();
        if t.contains("find_ssh as") {
            wrong.push(format!("{}:{}: find_ssh renamed: {t}", l.file, l.no));
        }
        if !t.contains("find_ssh(") || t.starts_with("pub fn find_ssh(") {
            continue;
        }
        let next = |k: usize| {
            code.get(i + k)
                .filter(|n| n.file == l.file)
                .map_or("", |n| n.code.trim())
        };
        if !(t.starts_with("let ssh = find_ssh(")
            && next(1).ends_with("= SshEndpoint::new(")
            && next(2) == "ssh,")
        {
            wrong.push(format!(
                "{}:{}: the path of find_ssh does not go straight into SshEndpoint::new: \
                 {t} / {} / {}",
                l.file,
                l.no,
                next(1),
                next(2)
            ));
        }
    }
    wrong.extend(against(&hits, FIND_SSH));
    let builds: Vec<&Line> = code
        .iter()
        .filter(|l| endpoint_builds(&l.file, &l.code))
        .collect();
    wrong.extend(against(&builds, ENDPOINTS));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The forms [`endpoint_builds`] picks, and the uses of the type it leaves.
#[test]
fn ssh_sources_endpoint_build_forms() {
    let other = "crates/vr-ide/src/x.rs";
    for (file, hit) in [
        (other, "        let ep = SshEndpoint::new("),
        (other, "    .map(SshEndpoint::new)"),
        (other, "    let e = SshEndpoint {"),
        (other, "    let SshEndpoint { target, .. } = ep;"),
        (other, "use vr_remote::ssh::argv::SshEndpoint as Ep;"),
        (other, "type Ep = SshEndpoint;"),
        (other, "    let ep = <SshEndpoint>::new(p, t, e, r, c);"),
        (other, "impl<T: AsRef<Path>> From<T> for SshEndpoint {"),
        (other, "impl<T> From<T> for SshEndpoint"),
        (ENDPOINT_FILE, "        Self {"),
        (ENDPOINT_FILE, "        Self::new(p, t, e, r, c)"),
    ] {
        assert!(endpoint_builds(file, hit), "{hit}");
    }
    for miss in [
        "use vr_remote::ssh::argv::{SshEndpoint, clean_path, find_ssh};",
        "    ep: &SshEndpoint,",
        "pub fn new(ep: SshEndpoint, cm: ControlMaster) -> SshConnector {",
        "    pub ep: SshEndpoint,",
        "    let v: Vec<Option<SshEndpoint>> = Vec::new();",
        "    let k = Box<dyn Fn() -> SshEndpoint>;",
        "    let x = MySshEndpoint { a };",
        "        Self { a }",
    ] {
        assert!(!endpoint_builds(other, miss), "{miss}");
    }
}

/// The one file that can see the private `SshEndpoint::ssh` field (it declares no child module).
const ENDPOINT_FILE: &str = "crates/vr-remote/src/ssh/argv.rs";

/// Macros [`ENDPOINT_FILE`] may call: none of them can expand to a read of `.ssh` written elsewhere.
const ENDPOINT_MACROS: &[&str] = &[
    "vec",
    "format",
    "write",
    "writeln",
    "matches",
    "assert",
    "assert_eq",
    "debug_assert",
    "panic",
    "unreachable",
];

/// The macro calls in `code` that are not on [`ENDPOINT_MACROS`] (`include!` is never on it).
fn endpoint_file_macros(code: &str) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (at, _) in code.match_indices('!') {
        let rest = code[at + 1..].trim_start();
        if !rest.starts_with(['(', '[', '{']) {
            continue;
        }
        let name: String = (code[..at].chars().rev())
            .take_while(|c| ident(*c) || *c == ':')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let last = name.rsplit("::").next().unwrap_or_default();
        let prefix = &name[..name.len() - last.len()];
        let listed = ENDPOINT_MACROS.contains(&last) && matches!(prefix, "" | "std::" | "core::");
        if !last.is_empty() && !listed {
            out.push(name);
        }
    }
    out
}

/// The attribute lines `SshEndpoint` may carry: a derive that builds no value from outside text
/// (`Deserialize`) and hands no field out (`Serialize`).
const ENDPOINT_ATTRS: &[&str] = &["#[derive(Clone, PartialEq, Eq)]"];

/// The attribute lines right above `pub struct SshEndpoint {` in `lines` (comments already gone)
/// that are not exactly [`ENDPOINT_ATTRS`], or `None` when the struct is not there.
fn endpoint_attr_problem(lines: &[&str]) -> Option<String> {
    let at = lines
        .iter()
        .position(|l| l.trim() == "pub struct SshEndpoint {")?;
    let attrs: Vec<&str> = (lines[..at].iter().rev())
        .map(|l| l.trim())
        .take_while(|l| l.starts_with("#["))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (attrs != ENDPOINT_ATTRS).then(|| format!("attributes {attrs:?} are not {ENDPOINT_ATTRS:?}"))
}

/// The attribute check on the struct's lines.
#[test]
fn ssh_sources_endpoint_attr_forms() {
    let ok = [
        "use a;",
        "#[derive(Clone, PartialEq, Eq)]",
        "pub struct SshEndpoint {",
    ];
    assert_eq!(endpoint_attr_problem(&ok), None);
    for bad in [
        vec![
            "#[derive(Clone, PartialEq, Eq, Deserialize)]",
            "pub struct SshEndpoint {",
        ],
        vec![
            "#[derive(Clone, PartialEq, Eq, Serialize)]",
            "pub struct SshEndpoint {",
        ],
        vec![
            "#[derive(Clone, PartialEq, Eq)]",
            "#[serde(default)]",
            "pub struct SshEndpoint {",
        ],
        vec![
            "#[derive(Clone, PartialEq, Eq)]",
            "#[derive(Deserialize)]",
            "pub struct SshEndpoint {",
        ],
        vec![
            "#[my_attr]",
            "#[derive(Clone, PartialEq, Eq)]",
            "pub struct SshEndpoint {",
        ],
        vec!["pub struct SshEndpoint {"],
    ] {
        assert!(endpoint_attr_problem(&bad).is_some(), "{bad:?}");
    }
    assert!(endpoint_attr_problem(&["fn x() {}"]).is_none());
}

/// The macro calls [`endpoint_file_macros`] flags and the text it leaves.
#[test]
fn ssh_sources_endpoint_file_macro_forms() {
    for (code, want) in [
        ("    let v = vec![1];", 0),
        ("    let s = std::format!(\"{a}\");", 0),
        ("    if a != b {}", 0),
        ("    macro_rules! rd { ($e:expr) => { $e.ssh }; }", 0),
        ("    let p = rd!(ep);", 1),
        ("    let s = crate::format!(\"{a}\");", 1),
        ("    let s = core::write!(f, \"x\");", 0),
        ("    let p = rd![ep];", 1),
        ("    rd! { ep }", 1),
        ("    let p = crate::rd!(ep);", 1),
        ("include!(\"read.rs\");", 1),
        ("    let n = vec![include!(\"x\")];", 1),
    ] {
        assert_eq!(endpoint_file_macros(code).len(), want, "{code}");
    }
}

/// How many times `code` reads a field named `ssh`: `.ssh` after a receiver (a name, `)`, `]`,
/// `?`, `}`, or a chain broken before `.ssh`). `.ssh(` is a method call, and `".ssh"` /
/// `/.ssh/` are text.
fn endpoint_path_reads(code: &str) -> usize {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut n = 0;
    for (at, _) in code.match_indices(".ssh") {
        let receiver = match code[..at].chars().next_back() {
            Some(c) => ident(c) || matches!(c, ')' | ']' | '?' | '}'),
            None => true,
        } || code[..at].trim().is_empty();
        let rest = &code[at + 4..];
        if receiver && !rest.starts_with(ident) && !rest.starts_with('(') {
            n += 1;
        }
    }
    n
}

/// SEC-S2-26: the lines of [`ENDPOINT_FILE`] that read `SshEndpoint::ssh`. The field is private,
/// so the compiler refuses a read anywhere else; here a new read (an accessor handing the path
/// out) fails until the table says why: the path may reach a process builder only through
/// `SshEndpoint::command`.
const PATH_READS: &[Allowed] = &[
    (
        ENDPOINT_FILE,
        "Command::new(&self.ssh)",
        1,
        "SshEndpoint::command: the one ssh builder",
    ),
    (
        ENDPOINT_FILE,
        "self.ssh.is_absolute()",
        1,
        "SshEndpoint::has_absolute_ssh: the installer refuses a relative ssh path (a bool only)",
    ),
];

#[test]
fn ssh_sources_every_endpoint_path_read_is_listed() {
    let code = product_code();
    let own: Vec<&Line> = code.iter().filter(|l| l.file == ENDPOINT_FILE).collect();
    let mut wrong = Vec::new();
    let field = (own.iter())
        .skip_while(|l| l.code.trim() != "pub struct SshEndpoint {")
        .skip(1)
        .take_while(|l| l.code.trim() != "}")
        .find(|l| names_ident(&l.code, "ssh"));
    match field {
        Some(l) if l.code.trim() == "ssh: PathBuf," => {}
        Some(l) => wrong.push(format!(
            "{}:{}: SshEndpoint::ssh is not a private field: {}",
            l.file,
            l.no,
            l.code.trim()
        )),
        None => wrong.push(format!("{ENDPOINT_FILE}: no `ssh` field in SshEndpoint")),
    }
    for l in &own {
        let mut words = (strip_attrs(l.code.trim()).split_whitespace())
            .skip_while(|w| *w == "pub" || w.starts_with("pub("));
        if words.next() == Some("mod") {
            wrong.push(format!(
                "{}:{}: a child module sees the private ssh field: {}",
                l.file,
                l.no,
                l.code.trim()
            ));
        }
    }
    let lines: Vec<&str> = own.iter().map(|l| l.code.as_str()).collect();
    if let Some(why) = endpoint_attr_problem(&lines) {
        wrong.push(format!("{ENDPOINT_FILE}: SshEndpoint: {why}"));
    }
    for l in &own {
        for m in endpoint_file_macros(&l.code) {
            wrong.push(format!(
                "{}:{}: macro call `{m}!` can expand to a read of the ssh field",
                l.file, l.no
            ));
        }
    }
    let hits: Vec<&Line> = (own.into_iter())
        .filter(|l| endpoint_path_reads(&l.code) > 0)
        .collect();
    wrong.extend(against(&hits, PATH_READS));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The reads [`endpoint_path_reads`] picks and the text it leaves.
#[test]
fn ssh_sources_endpoint_path_read_forms() {
    for (code, want) in [
        ("    let p = ep.ssh.clone();", 1),
        ("    Command::new(&self.ssh)", 1),
        ("    if !link.ep.ssh.is_absolute() {", 1),
        ("    let p = make()?.ssh;", 1),
        ("    let p = eps[0].ssh;", 1),
        ("    let p = match e { E::A(x) => x, E::B(x) => x }.ssh;", 1),
        ("    let p = ep", 0),
        ("        .ssh", 1),
        ("        .ssh;", 1),
        ("    app.places.ssh(place)", 0),
        ("    home.join(\".ssh\")", 0),
        ("    let k = \"~/.ssh/config\";", 0),
        ("    let ssh_dir = x.ssh_dir;", 0),
        ("    f(&a.ssh, &b.ssh)", 2),
    ] {
        assert_eq!(endpoint_path_reads(code), want, "{code}");
    }
}

/// SEC-S2-18: `ssh-keygen` is the text of the changed-key hint only (shown and copied, never
/// run).
const KEYGEN: &[Allowed] = &[
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "format!(\"ssh-keygen -R {alias}\")",
        1,
        "changed-key hint text",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "format!(\"ssh-keygen -R {host}\")",
        1,
        "changed-key hint text",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "format!(\"ssh-keygen -R '[{host}]:{port}'\")",
        1,
        "changed-key hint text",
    ),
    (
        "crates/vr-ide/src/commands/ssh_dialogs.rs",
        "format!(\"ssh-keygen -R {host}\")",
        1,
        "the dialog's [Copy Command] text",
    ),
    (
        "crates/vr-ide/src/commands/ssh_dialogs.rs",
        "format!(\"ssh-keygen -R '[{host}]:{port}'\")",
        1,
        "the dialog's [Copy Command] text",
    ),
    (
        "crates/vr-ide/src/commands/ssh_dialogs.rs",
        "strip_prefix(\"ssh-keygen -R \")",
        1,
        "the dialog checks the hint it shows",
    ),
];

/// Calls that start a program.
const SPAWN_CALLS: &[&str] = &[
    "Command::new(",
    "CommandBuilder::new(",
    ".command(",
    ".spawn(",
    ".exec(",
    ".status(",
    ".output(",
    "process::run(",
    "process::spawn(",
];

#[test]
fn ssh_sources_ssh_keygen_is_text_only() {
    let code = product_code();
    let hits: Vec<&Line> = code
        .iter()
        .filter(|l| l.code.contains("ssh-keygen"))
        .collect();
    let mut wrong = against(&hits, KEYGEN);
    for l in &code {
        let spawns = SPAWN_CALLS.iter().any(|c| l.code.contains(c));
        if spawns && l.code.to_lowercase().contains("keygen") {
            wrong.push(format!(
                "{}:{}: starts a program naming keygen: {}",
                l.file,
                l.no,
                l.code.trim()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SEC-S2-18: `known_hosts` is parsed from `ssh -G` (its paths) and read (is host-key checking
/// on); nothing writes it.
const KNOWN_HOSTS: &[Allowed] = &[
    (
        "crates/vr-remote/src/ssh/master.rs",
        "pub known_hosts: Vec<PathBuf>,",
        1,
        "the field of the parsed ssh -G answer",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "let mut known_hosts = Vec::new();",
        1,
        "parsing ssh -G",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "Some(\"userknownhostsfile\") => known_hosts = ",
        1,
        "parsing ssh -G",
    ),
    (
        "crates/vr-remote/src/ssh/master.rs",
        "known_hosts,",
        1,
        "parsing ssh -G",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        ".known_hosts",
        1,
        "keeps_host_keys reads the first path",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "pub fn in_plain_known_hosts(own: &[u8]) -> bool {",
        1,
        "is the refused key in the file ssh-keygen -R edits",
    ),
    (
        "crates/vr-ide/src/ssh_conn/attempt.rs",
        "file == home.join(\".ssh/known_hosts\")",
        1,
        "a path compared with the one ssh named; the file is not opened",
    ),
    (
        "crates/vr-ide/src/ssh_conn/registry.rs",
        "attempt::in_plain_known_hosts(&own)",
        1,
        "asked for a failed connect",
    ),
    (
        "crates/vr-ide/src/ssh_conn/connector.rs",
        "attempt::in_plain_known_hosts(&own())",
        1,
        "asked for a failed reconnect",
    ),
    (
        "crates/vr-ide/src/ssh_conn/registry.rs",
        "\"ssh_attempt.no_known_hosts\"",
        1,
        "the text key of the no-known-hosts detail",
    ),
    (
        "crates/vr-remote/src/ssh/argv.rs",
        "\"UserKnownHostsFile\",",
        1,
        "argv::FORBIDDEN: an option vr-remote never passes",
    ),
    (
        "crates/vr-remote/src/ssh/argv.rs",
        "\"GlobalKnownHostsFile\",",
        1,
        "argv::FORBIDDEN: an option vr-remote never passes",
    ),
];

/// Calls that write or move a file.
const WRITE_CALLS: &[&str] = &[
    "write",
    "OpenOptions",
    "File::create",
    "create_dir",
    "rename",
    "remove_file",
    "copy",
    "append",
    "set_permissions",
];

#[test]
fn ssh_sources_known_hosts_is_never_written() {
    let code = product_code();
    let hits: Vec<&Line> = code
        .iter()
        .filter(|l| {
            let c = l.code.to_lowercase();
            c.contains("known_hosts") || c.contains("knownhosts")
        })
        .collect();
    let mut wrong = against(&hits, KNOWN_HOSTS);
    for l in &hits {
        if let Some(w) = WRITE_CALLS.iter().find(|w| l.code.contains(*w)) {
            wrong.push(format!(
                "{}:{}: `{w}` on a known_hosts line: {}",
                l.file,
                l.no,
                l.code.trim()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn names_ssh(text: &str) -> bool {
    text.to_lowercase().contains("ssh")
}

/// AC-1: SSH has no entry in the command table (and so the palette, which lists a part of it,
/// in either language), the slash commands or the keymap: it is reached from the explorer's SSH
/// section only.
#[test]
fn ssh_sources_no_command_slash_word_or_key_names_ssh() {
    let mut wrong = Vec::new();
    for c in all_commands() {
        for (what, text) in [
            ("name", c.name),
            ("title", c.title),
            ("title (en)", command_title(Lang::En, c.name, c.title)),
            ("title (vi)", command_title(Lang::Vi, c.name, c.title)),
        ] {
            if names_ssh(text) {
                wrong.push(format!("command {}: {what} {text:?}", c.name));
            }
        }
    }
    for s in SLASH_COMMANDS {
        for (what, text) in [
            ("name", s.name),
            ("args", s.args),
            ("description", s.description),
        ] {
            if names_ssh(text) {
                wrong.push(format!("slash /{}: {what} {text:?}", s.name));
            }
        }
    }
    let (keymap, warnings) = Keymap::load(None);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut bound = 0;
    for (ctx, chord, cmd) in keymap.bindings() {
        bound += 1;
        if names_ssh(cmd) {
            wrong.push(format!("key {chord:?} ({ctx:?}): {cmd}"));
        }
    }
    assert!(bound > 20, "the default keymap is read: {bound} bindings");
    for (n, line) in DEFAULT_KEYMAP.lines().enumerate() {
        let code = line.split('#').next().unwrap_or("");
        if names_ssh(code) {
            wrong.push(format!("defaults/keymap.toml:{}: {line}", n + 1));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The scanner leaves out comments and test-only items and keeps string contents, so the
/// audits above read the code that ships.
#[test]
fn ssh_sources_scanner_reads_only_shipped_code() {
    let src = r##"fn a() { let u = "http://x"; } // ssh-keygen in a comment
/// doc: known_hosts
/* block ssh-keygen
   still block */
fn b<'a>(x: &'a str) -> char { let _ = r#"raw "ssh-keygen" here"#; '{' }
#[cfg(test)]
mod tests {
    fn c() { let _ = "ssh-keygen }"; let _ = '}'; }
}
#[cfg(test)] mod more;
#[cfg(feature = "testkit")]
pub fn kit() {
    Command::new("ssh");
}
fn d() { Command::new("ssh-keygen"); }
"##;
    let lines = code_lines(src);
    let text: Vec<&str> = lines.iter().map(|(_, c)| c.as_str()).collect();
    assert_eq!(lines.len(), 3, "{text:?}");
    assert_eq!(
        lines[0],
        (1, "fn a() { let u = \"http://x\"; } ".to_string())
    );
    assert_eq!(lines[1].0, 5);
    assert!(
        lines[1].1.contains("r#\"raw \"ssh-keygen\" here\"#"),
        "{text:?}"
    );
    assert!(lines[1].1.contains("'{'"), "{text:?}");
    assert_eq!(
        lines[2],
        (15, "fn d() { Command::new(\"ssh-keygen\"); }".to_string())
    );
    assert!(test_only(Path::new("src/ui/tests/welcome_tests.rs")));
    assert!(test_only(Path::new("src/place_audit_tests.rs")));
    assert!(!test_only(Path::new("src/ssh_conn/attempt.rs")));

    // The audits catch a line they do not list.
    let line = Line {
        file: "crates/vr-ide/src/x.rs".into(),
        no: 1,
        code: "let c = ep.command(&argv::config(ep));".into(),
    };
    let wrong = against(&[&line], SPAWNS);
    assert!(
        wrong.iter().any(|w| w.contains("not on the list")),
        "{wrong:?}"
    );
}

/// A test-only struct field, struct-literal field or enum variant ends at its comma (or at the
/// brace that closes its block): the shipped lines after it are read. A test-only function keeps
/// its signature, `where` clause and body out.
#[test]
fn ssh_sources_scanner_ends_a_test_only_field_at_its_comma() {
    let src = r##"struct S {
    #[cfg(test)]
    ran: Vec<u8>,
    kept_field: u8,
}
fn e() -> S {
    S {
        #[cfg(test)]
        ran: Vec::new(),
        kept_literal: { Command::new("ssh-keygen"); 1 },
    }
}
enum E {
    #[cfg(test)]
    #[allow(dead_code)]
    RanVariant,
    KeptVariant,
    #[cfg(any(test, feature = "testkit"))]
    RanLast
}
#[cfg(test)]
fn g<T>(
    ran_arg: T,
) -> u8
where
    T: Clone,
{
    Command::new("ran"); 0
}
fn kept_fn() { Command::new("ssh"); }
"##;
    let lines = code_lines(src);
    let text: Vec<&str> = lines.iter().map(|(_, c)| c.trim()).collect();
    for kept in [
        "kept_field: u8,",
        "kept_literal: { Command::new(\"ssh-keygen\"); 1 },",
        "KeptVariant,",
        "fn kept_fn() { Command::new(\"ssh\"); }",
    ] {
        assert!(text.contains(&kept), "{kept}: {text:?}");
    }
    assert!(
        text.iter()
            .all(|l| !l.contains("ran") && !l.contains("Ran") && !l.starts_with("#[")),
        "{text:?}"
    );
    // The braces that close the struct, the literal, `e` and the enum stay.
    assert_eq!(
        text.iter().filter(|l| l.starts_with('}')).count(),
        4,
        "{text:?}"
    );
}
