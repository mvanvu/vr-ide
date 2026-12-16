//! vr-ide's shell integration scripts in real shells: the user's own start-up files run and
//! stay unchanged, their PROMPT_COMMAND and DEBUG trap keep working with the right `$?`, and
//! every command gets its mark with its exit status. zsh runs only where it is installed.

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use vr_term::{CommandMark, CommandState, Grid, SpawnExtras, SpawnOptions, Terminal};

const T: Duration = Duration::from_secs(15);

fn shell(name: &str) -> Option<PathBuf> {
    ["/bin", "/usr/bin", "/usr/local/bin"]
        .iter()
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

fn start(shell: &Path, args: &[&str], home: &Path, dir: &Path) -> (Terminal, std::sync::Arc<Wake>) {
    let opts = SpawnOptions {
        shell: shell.to_path_buf(),
        args: args.iter().map(OsString::from).collect(),
        cwd: home.to_path_buf(),
        env: vec![
            ("HOME".into(), home.as_os_str().to_owned()),
            ("HISTFILE".into(), home.join(".hist").into_os_string()),
        ],
        cols: 60,
        rows: 12,
        scrollback: 1000,
    };
    let extras = SpawnExtras {
        env_remove: ["ENV", "BASH_ENV", "ZDOTDIR", "PROMPT_COMMAND"]
            .map(OsString::from)
            .to_vec(),
        shell_integration: Some(dir.to_path_buf()),
        ..SpawnExtras::default()
    };
    spawn_extras(opts, extras)
}

fn until(
    term: &Terminal,
    wake: &Wake,
    pred: impl Fn(&Grid, &[CommandMark]) -> bool,
) -> (Grid, Vec<CommandMark>) {
    let deadline = Instant::now() + T;
    loop {
        let seen = wake.count();
        let (g, m) = term.snapshot_marked();
        if pred(&g, &m) {
            return (g, m);
        }
        assert!(
            Instant::now() < deadline,
            "not reached: {m:?}\n{}",
            screen(&g)
        );
        wake.wait(seen, Duration::from_millis(100));
    }
}

fn rows_with(g: &Grid, text: &str) -> Vec<usize> {
    (0..g.rows)
        .filter(|&r| g.row_text(r).starts_with(text))
        .collect()
}

fn state_at(m: &[CommandMark], row: usize) -> Option<CommandState> {
    m.iter().find(|m| m.row == row).map(|m| m.state)
}

const BASHRC: &str = r#"PS1='[$?]> '
PROMPT_COMMAND='printf "pc%s " "$?" >> "$HOME/pc.log"'
trap 'printf x >> "$HOME/dbg.log"' DEBUG
"#;

#[test]
fn bash_runs_the_users_rc_and_marks_each_command_with_its_status() {
    let Some(bash) = shell("bash") else {
        eprintln!("bash not installed: skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".bashrc"), BASHRC).unwrap();
    let (term, wake) = start(&bash, &[], home.path(), dir.path());
    assert!(term.shell_integration());
    // The user's PS1, unchanged on screen, with its prompt marked.
    let (g, m) = until(&term, &wake, |g, m| {
        g.row_text(0) == "[0]>" && !m.is_empty()
    });
    assert_eq!(
        state_at(&m, 0),
        Some(CommandState::Pending),
        "\n{}",
        screen(&g)
    );

    term.write(b"false\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| !rows_with(g, "[1]>").is_empty());
    assert_eq!(
        state_at(&m, 0),
        Some(CommandState::Failed(1)),
        "\n{}",
        screen(&g)
    );
    let next = rows_with(&g, "[1]>")[0];
    assert_eq!(state_at(&m, next), Some(CommandState::Pending));

    // An empty line: no command, so no mark; `$?` is still the last command's.
    term.write(b"\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| rows_with(g, "[1]>").len() == 2);
    let empty = rows_with(&g, "[1]>")[0];
    assert_eq!(state_at(&m, empty), None, "{m:?}\n{}", screen(&g));

    // `$?` as the command left it, in the command line and the prompt.
    term.write(b"(exit 3)\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| !rows_with(g, "[3]>").is_empty());
    let ran = rows_with(&g, "[1]>")[1];
    assert_eq!(state_at(&m, ran), Some(CommandState::Failed(3)));
    term.write(b"echo got=$?\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| {
        has_text(g, "got=3") && rows_with(g, "[0]>").len() == 2
    });
    let echo = rows_with(&g, "[3]>")[0];
    assert_eq!(
        state_at(&m, echo),
        Some(CommandState::Success),
        "\n{}",
        screen(&g)
    );

    // The user's PROMPT_COMMAND saw each command's own status; their DEBUG trap still runs.
    let pc = std::fs::read_to_string(home.path().join("pc.log")).unwrap();
    assert!(pc.contains("pc1 pc1 pc3 pc0"), "{pc}");
    let dbg = std::fs::read_to_string(home.path().join("dbg.log")).unwrap();
    assert!(dbg.len() >= 4, "{dbg}");
    // The user's file is untouched; the scripts live in vr-ide's folder only.
    assert_eq!(
        std::fs::read_to_string(home.path().join(".bashrc")).unwrap(),
        BASHRC
    );
    assert!(dir.path().join("vr-ide.bash").is_file());
    // The variables that carried the injection are gone from the shell.
    term.write(b"echo [${VR_IDE_INJECTION-unset}]\n").unwrap();
    until(&term, &wake, |g, _| has_text(g, "[unset]"));
}

#[test]
fn bash_keeps_a_prompt_command_array_and_a_ps1_set_later() {
    let Some(bash) = shell("bash") else {
        eprintln!("bash not installed: skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".bashrc"),
        "PS1='a> '\nPROMPT_COMMAND=('printf 1 >> \"$HOME/pc.log\"' 'printf 2 >> \"$HOME/pc.log\"')\n",
    )
    .unwrap();
    let (term, wake) = start(&bash, &[], home.path(), dir.path());
    until(&term, &wake, |g, m| g.row_text(0) == "a>" && !m.is_empty());
    // A PS1 the user sets at the prompt is wrapped again.
    term.write(b"PS1='b> '\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| !rows_with(g, "b>").is_empty());
    let b = rows_with(&g, "b>")[0];
    assert_eq!(
        state_at(&m, b),
        Some(CommandState::Pending),
        "\n{}",
        screen(&g)
    );
    assert_eq!(state_at(&m, 0), Some(CommandState::Success));
    let pc = std::fs::read_to_string(home.path().join("pc.log")).unwrap();
    assert!(pc.starts_with("1212"), "both entries run, in order: {pc}");
}

#[test]
fn a_bash_login_shell_reads_the_users_profile() {
    let Some(bash) = shell("bash") else {
        eprintln!("bash not installed: skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".bash_profile"), "PS1='login> '\n").unwrap();
    std::fs::write(home.path().join(".bashrc"), "PS1='rc> '\n").unwrap();
    let (term, wake) = start(&bash, &["-l"], home.path(), dir.path());
    let (_, m) = until(&term, &wake, |g, m| {
        g.row_text(0) == "login>" && !m.is_empty()
    });
    assert_eq!(state_at(&m, 0), Some(CommandState::Pending));
    term.write(b"shopt -q login_shell && echo is-login\n")
        .unwrap();
    until(&term, &wake, |g, _| has_text(g, "is-login"));
}

#[test]
fn other_shells_and_argument_lists_start_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let integration = dir.path().join("si");
    let (term, wake) = start(
        Path::new("/bin/sh"),
        &["-c", "echo plain; sleep 30"],
        home.path(),
        &integration,
    );
    assert!(!term.shell_integration());
    wait_for(&term, &wake, T, |g| g.row_text(0) == "plain");
    assert!(!integration.exists(), "nothing written for sh");
    if let Some(bash) = shell("bash") {
        let (term, wake) = start(
            &bash,
            &["-c", "echo [$VR_IDE_INJECTION]; sleep 30"],
            home.path(),
            &integration,
        );
        assert!(!term.shell_integration());
        wait_for(&term, &wake, T, |g| g.row_text(0) == "[]");
    }
}

#[test]
fn zsh_runs_the_users_rc_and_marks_each_command_where_installed() {
    let Some(zsh) = shell("zsh") else {
        eprintln!("zsh not installed: skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".zshrc"),
        "PS1='[%?]> '\nprecmd() { print -n \"pc$? \" >> $HOME/pc.log }\n",
    )
    .unwrap();
    let (term, wake) = start(&zsh, &[], home.path(), dir.path());
    assert!(term.shell_integration());
    until(&term, &wake, |g, m| {
        g.row_text(0) == "[0]>" && !m.is_empty()
    });
    term.write(b"false\n").unwrap();
    let (g, m) = until(&term, &wake, |g, _| !rows_with(g, "[1]>").is_empty());
    assert_eq!(
        state_at(&m, 0),
        Some(CommandState::Failed(1)),
        "\n{}",
        screen(&g)
    );
    term.write(b"echo zd=$ZDOTDIR\n").unwrap();
    let home_text = format!("zd={}", home.path().display());
    until(&term, &wake, |g, _| has_text(g, &home_text));
    let pc = std::fs::read_to_string(home.path().join("pc.log")).unwrap();
    assert!(pc.contains("pc1"), "{pc}");
}
