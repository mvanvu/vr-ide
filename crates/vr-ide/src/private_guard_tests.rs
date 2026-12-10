//! SEC-16 outside links: a workspace root that holds vr-ide's state folder (a root at `$HOME`)
//! never opens, lists, indexes or searches a file of a protected private folder.

use std::fs;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::explorer;

/// A root holding `.local/state/vr-ide` with `accounts/work/.credentials.json`,
/// `recent.toml` and `src/main.rs`; the app's state is that folder, protected as the editor's
/// start would.
fn home() -> (tempfile::TempDir, App, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let state = root.join(".local/state/vr-ide");
    let accounts = state.join("accounts");
    fs::create_dir_all(accounts.join("work")).unwrap();
    fs::write(
        accounts.join("work/.credentials.json"),
        "{\"token\":\"x\"}\n",
    )
    .unwrap();
    fs::write(state.join("recent.toml"), "\n").unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    vr_core::private::protect(&accounts);
    let (mut app, _) = test_app(root);
    app.state_dir = Some(state);
    (d, app, accounts)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn private_guard_open_path_refuses_a_file_of_an_account_folder() {
    let (d, mut app, accounts) = home();
    let creds = accounts.join("work/.credentials.json");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&creds, d.path().join("creds")).unwrap();
    let mut targets = vec![
        creds.clone(),
        // Relative to the root, a file not made yet, a `..` detour.
        PathBuf::from(".local/state/vr-ide/accounts/work/.credentials.json"),
        accounts.join("work/new.txt"),
        d.path()
            .join("src/../.local/state/vr-ide/accounts/work/.credentials.json"),
    ];
    #[cfg(unix)]
    targets.push(d.path().join("creds"));
    for t in targets {
        let e = app.open_path(&t).unwrap_err().to_string();
        assert!(e.contains("private folder"), "{t:?}: {e}");
        assert!(
            app.docs.iter().all(|doc| doc.path.is_none()),
            "{t:?} opened"
        );
    }
    // Any other file still opens.
    app.open_path(&d.path().join("src/main.rs")).unwrap();
    assert_eq!(
        app.docs.last().and_then(|doc| doc.path.clone()),
        Some(d.path().join("src/main.rs"))
    );
}

#[test]
fn private_guard_explorer_with_hidden_files_shown_never_lists_the_folder() {
    let (d, mut app, accounts) = home();
    app.explorer.visible = true;
    explorer::ensure_loaded(&mut app);
    // Hidden files are shown by default; the toggle runs only when a setting turned them off.
    if !app.explorer.tree.show_hidden() {
        app.run_command("explorer.toggle_hidden", crate::commands::CmdArgs::None);
    }
    assert!(app.explorer.tree.show_hidden());
    let state = d.path().join(".local/state/vr-ide");
    for dir in [
        d.path().join(".local"),
        d.path().join(".local/state"),
        state,
    ] {
        app.explorer.expand(&dir).unwrap();
    }
    let paths: Vec<&Path> = app.explorer.rows.iter().map(|r| r.path.as_path()).collect();
    assert!(
        paths.contains(&d.path().join(".local/state/vr-ide/recent.toml").as_path()),
        "{paths:?}"
    );
    assert!(!paths.iter().any(|p| p.starts_with(&accounts)), "{paths:?}");
    // Asked for the folder itself, the listing is empty.
    let _ = app.explorer.expand(&accounts);
    assert!(
        !app.explorer
            .rows
            .iter()
            .any(|r| r.path.starts_with(accounts.join("work"))),
        "nothing inside is listed"
    );
}

#[test]
fn private_guard_go_to_file_never_offers_a_file_of_the_folder() {
    let (_d, mut app, _) = home();
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.index_rx.is_some() {
        assert!(std::time::Instant::now() < deadline, "index never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.drain_index();
    }
    let files: Vec<String> = app
        .file_index
        .as_ref()
        .unwrap()
        .files()
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, [".local/state/vr-ide/recent.toml", "src/main.rs"]);
    app.handle_key(key(KeyCode::Esc));
}

#[test]
fn private_guard_slash_check_and_open_share_one_list() {
    let (_d, app, accounts) = home();
    assert!(crate::commands::slash::in_accounts(
        &app,
        &accounts.join("work")
    ));
    assert!(vr_core::private::is_private(
        &accounts.join("work/.credentials.json")
    ));
    assert!(!crate::commands::slash::in_accounts(
        &app,
        &accounts.parent().unwrap().join("recent.toml")
    ));
}

#[test]
fn private_guard_startup_protects_the_accounts_folder() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    let creds = state.join("accounts/work/.credentials.json");
    fs::create_dir_all(creds.parent().unwrap()).unwrap();
    fs::write(&creds, "{\"token\":\"x\"}\n").unwrap();
    assert!(!vr_core::private::is_private(&creds));
    let (app, _) = App::load_workspace_in(
        crate::workspace::Workspace::single(d.path().to_path_buf()),
        Box::new(crate::clipboard::MemoryClipboard::new()),
        d.path().join("config"),
        state,
    );
    assert!(vr_core::private::is_private(&creds));
    drop(app);
}
