//! vr-ide application: state, commands, rendering and the terminal event loop.
//!
//! The binary (`main.rs`) only sets up the terminal; everything else lives here so that
//! commands and rendering can be driven in tests without a terminal.

pub mod ai;
pub mod app;
mod app_workspace;
pub mod cleanup;
pub mod cli;
pub mod clipboard;
pub mod commands;
mod config_reload;
pub mod desktop;
pub mod detach;
pub mod event_loop;
pub mod folder_picker;
pub mod frontend;
pub mod git;
pub mod i18n;
pub mod links;
pub mod monitor;
pub mod newest;
pub mod orch;
pub mod place;
pub mod place_jobs;
pub mod place_table;
pub mod places;
mod recent_files;
pub mod recovery;
pub mod reload;
pub mod remote;
pub mod session;
pub mod ssh;
pub mod syntax;
pub mod theme;
pub mod ui;
#[cfg(feature = "window")]
pub mod window_frontend;
pub mod workspace;

#[cfg(test)]
mod ai_account_tests;
#[cfg(test)]
mod ai_changes_tests;
#[cfg(test)]
mod ai_claude_screen_tests;
#[cfg(test)]
mod ai_folder_tests;
#[cfg(test)]
mod ai_path_tests;
#[cfg(test)]
mod ai_switch_tests;
#[cfg(test)]
mod ai_team_cmds_tests;
#[cfg(test)]
mod ai_team_tests;
#[cfg(test)]
mod ai_tests;
#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod blame_column_tests;
#[cfg(test)]
mod completion_tests;
#[cfg(test)]
mod config_reload_tests;
#[cfg(test)]
mod context_keys_tests;
#[cfg(test)]
mod desktop_tests;
#[cfg(test)]
mod detach_tests;
#[cfg(test)]
mod dialog_tests;
#[cfg(test)]
mod empty_workspace_tests;
#[cfg(test)]
mod explorer_menu_tests;
#[cfg(test)]
mod explorer_tests;
#[cfg(test)]
mod find_tests;
#[cfg(test)]
mod git_tests;
#[cfg(test)]
mod i18n_tests;
#[cfg(test)]
mod ime_paste_tests;
#[cfg(test)]
mod language_snapshot_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod mode_tests;
#[cfg(test)]
mod nested_add_tests;
#[cfg(test)]
mod newest_tests;
#[cfg(test)]
mod place_audit_tests;
#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod private_guard_tests;
#[cfg(test)]
mod reload_tests;
#[cfg(test)]
mod remote_ai_tests;
#[cfg(test)]
mod remote_connect_tests;
#[cfg(test)]
mod remote_connect_wiring_tests;
#[cfg(test)]
mod remote_connect_ws_tests;
#[cfg(test)]
mod remote_explorer_tests;
#[cfg(test)]
mod remote_file_tests;
#[cfg(test)]
mod remote_forget_tests;
#[cfg(test)]
mod remote_git_tests;
#[cfg(test)]
mod remote_lifecycle_tests;
#[cfg(test)]
mod remote_search_tests;
#[cfg(test)]
mod remote_terminal_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod session_view_tests;
#[cfg(test)]
mod slash2_tests;
#[cfg(test)]
mod slash_tests;
#[cfg(test)]
mod ssh_tests;
#[cfg(test)]
mod syntax_tests;
#[cfg(test)]
mod terminal_full_tests;
#[cfg(test)]
mod terminal_right_tests;
#[cfg(test)]
mod terminal_tab_drag_tests;
#[cfg(test)]
mod terminal_tests;
#[cfg(all(test, feature = "window"))]
mod window_frontend_tests;
#[cfg(test)]
mod workspace_tests;
#[cfg(test)]
mod workspace_ui_tests;

#[cfg(test)]
mod remote_setting_tests;
