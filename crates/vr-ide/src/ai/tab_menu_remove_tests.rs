//! D-WS2-11 (AC-U4, AC-U5): the list of accounts to remove leaves out every account a session
//! uses, in this window or another vr-ide window (its hold, D17); a direct remove of one is
//! refused with a notice naming where it is used, and nothing is deleted.

use std::path::PathBuf;

use vr_term::{Grid, TermStatus};

use super::*;
use crate::ai::AiSession;
use crate::ai::spawn::StartMode;
use crate::commands::terminal::TermTab;

fn session(account: Option<&str>) -> AiSession {
    AiSession::new(
        TermTab::fake(Grid::default(), "claude", TermStatus::Running),
        "claude",
        account.map(str::to_string),
        PathBuf::from("/w"),
        StartMode::New,
    )
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// The menu of tab `i` turned into the remove list: its rows' account names, or `None` when no
/// list opened.
fn remove_list(app: &mut App, i: usize) -> Option<Vec<String>> {
    open(app, i, (0, 0));
    let at = app
        .ai
        .menu
        .as_ref()?
        .rows
        .iter()
        .position(|r| *r == Row::Remove)?;
    choose(app, at);
    let menu = app.ai.menu.as_ref()?;
    assert_eq!(menu.title, REMOVE_TITLE);
    let names = menu
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::RemoveAccount(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    close(app);
    Some(names)
}

#[test]
fn accounts_in_use_here_or_in_another_window_are_not_offered() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    app.ai.state_dir = Some(state.clone());
    for name in ["alt", "home", "work"] {
        accounts::create(&state, "claude", name).unwrap();
    }
    // Tab 1 here runs on `work`; a session of another vr-ide window holds `home`.
    app.ai.sessions = vec![session(Some("work"))];
    let other = accounts::hold(&state, "home").unwrap();
    assert_eq!(remove_list(&mut app, 0), Some(vec!["alt".to_string()]));
    // Asked for by name all the same (the picker's `del`): refused before any question, the
    // folder stays (AC-U5).
    crate::ai::ask_remove_account(&mut app, "claude", "home");
    assert!(app.dialog.is_none());
    assert_eq!(
        notices(&app).last().unwrap(),
        "Not removed: home is in use by another session (in this or another vr-ide window); close it first"
    );
    crate::ai::answer_remove_account(&mut app, "home");
    assert!(state.join("accounts/home").is_dir(), "nothing deleted");
    crate::ai::ask_remove_account(&mut app, "claude", "work");
    assert!(app.dialog.is_none());
    assert_eq!(
        notices(&app).last().unwrap(),
        "Not removed: close the session on work first, tab 1"
    );
    assert!(state.join("accounts/work").is_dir());
    // The probe let go of the lock: the other window's hold and this window's start still work.
    accounts::hold(&state, "alt").unwrap();
    // Every account in use: one notice, no list.
    let alt = accounts::hold(&state, "alt").unwrap();
    assert_eq!(remove_list(&mut app, 0), None);
    assert_eq!(
        notices(&app).last().unwrap(),
        "every claude account is in use by an open session; close it to remove the account"
    );
    // The other window closed its session: `home` is offered and asked about again.
    drop(other);
    drop(alt);
    assert_eq!(
        remove_list(&mut app, 0),
        Some(vec!["alt".to_string(), "home".to_string()])
    );
    crate::ai::ask_remove_account(&mut app, "claude", "home");
    assert!(app.dialog.is_some(), "asked (SEC-17)");
}

/// `accounts::in_use` only looks: a free account stays free (a shared hold is taken after
/// it), a held one reads in use, a missing one does not.
#[test]
fn in_use_probes_without_keeping_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path();
    accounts::create(state, "claude", "work").unwrap();
    assert!(!accounts::in_use(state, "work"));
    let held = accounts::hold(state, "work").unwrap();
    assert!(accounts::in_use(state, "work"));
    drop(held);
    assert!(!accounts::in_use(state, "work"));
    accounts::hold_exclusive(state, "work").unwrap();
    assert!(!accounts::in_use(state, "nope"));
    assert!(!accounts::in_use(state, "../x"));
}

/// An exited login tab still holds its account until it is let go: the remove list lets it go
/// first, as the removal does, so the account is offered.
#[test]
fn an_exited_login_tab_does_not_keep_its_account_off_the_list() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    app.ai.state_dir = Some(state.clone());
    for name in ["alt", "work"] {
        accounts::create(&state, "claude", name).unwrap();
    }
    app.ai.sessions = vec![session(Some("work"))];
    let mut login = TermTab::fake(Grid::default(), "claude", TermStatus::Exited(0));
    login.login = Some(("alt".into(), accounts::hold(&state, "alt").unwrap()));
    app.terminal.tabs.push(login);
    assert_eq!(remove_list(&mut app, 0), Some(vec!["alt".to_string()]));
    assert!(app.terminal.tabs.iter().all(|t| t.login.is_none()));
}
