//! Source audit of the SSH surface (SEC-S2-18, SEC-S2-25, SEC-S2-26, AC-1).
//!
//! The non-test code of every crate is read line by line (comments and test-only items left
//! out) and held to fixed tables:
//! - every ssh spawn goes through `SshEndpoint::command` and is one of the allowed kinds: the
//!   master, a channel, a control request (`-O check` / `-O exit`), the config query (`-G`) and
//!   the version check (`-V`); nothing else builds a process whose program names ssh;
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

/// The non-test code lines of `src`: comments removed, items under a test-only attribute left
/// out (counted by braces; an item without a body ends at its `;`).
fn code_lines(src: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut skip = false;
    let mut depth = 0i32;
    let mut opened = false;
    for (n, (code, bare)) in split_lines(src).into_iter().enumerate() {
        let t = code.trim();
        if !skip && test_attr(t) {
            skip = true;
            depth = 0;
            opened = false;
        }
        if skip {
            for c in bare.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            let attr_only = t.starts_with("#[") && t.ends_with(']');
            if (opened && depth <= 0) || (!opened && !attr_only && t.ends_with(';')) {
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
/// process; every call of a `.command(` method is one of the allowed kinds (or the supervision
/// shim, which runs this binary).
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
        "crates/vr-ide/src/supervise/watchdog.rs",
        "Shim::current().command(",
        1,
        "the supervision shim: this binary, not ssh",
    ),
];

/// Builders of a process: none but `SshEndpoint::command` names ssh.
const BUILDERS: &[&str] = &["Command::new(", "CommandBuilder::new("];

#[test]
fn ssh_sources_every_ssh_spawn_is_on_the_allow_list() {
    let code = product_code();
    let calls: Vec<&Line> = (code.iter())
        .filter(|l| l.code.contains(".command(") || l.code.contains("Command::new(&self.ssh)"))
        .collect();
    let mut wrong = against(&calls, SPAWNS);
    for l in &code {
        let builds = BUILDERS.iter().any(|b| l.code.contains(b));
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
