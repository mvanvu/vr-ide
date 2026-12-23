//! vr-ide application: state, commands, rendering and the terminal event loop.
//!
//! The binary (`main.rs`) only sets up the terminal; everything else lives here so that
//! commands and rendering can be driven in tests without a terminal.

pub mod app;
mod app_workspace;
pub mod changes;
pub mod cli;
mod click_targets;
pub mod clipboard;
mod clock;
pub mod commands;
mod config_reload;
pub mod desktop;
pub mod detach;
pub mod divider;
pub mod event_loop;
pub mod folder_picker;
pub mod frontend;
pub mod git;
pub mod i18n;
pub mod links;
mod lunar;
pub mod media;
pub mod media_copy;
pub mod media_player;
pub mod monitor;
pub mod newest;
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
pub mod ssh_conn;
pub mod syntax;
pub mod theme;
pub mod time;
pub mod ui;
#[cfg(feature = "window")]
pub mod window_frontend;
pub mod workspace;

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod blame_column_tests;
#[cfg(test)]
mod changes_tests;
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
mod divider_tests;
#[cfg(test)]
mod empty_workspace_tests;
#[cfg(test)]
mod exec_tests;
#[cfg(test)]
mod explorer_git_tests;
#[cfg(test)]
mod explorer_icon_tests;
#[cfg(test)]
mod explorer_menu_tests;
#[cfg(test)]
mod explorer_tests;
#[cfg(test)]
mod explorer_tree_tests;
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
mod lost_save_tests;
#[cfg(test)]
mod media_notice_tests;
#[cfg(test)]
mod media_reconnect_tests;
#[cfg(test)]
mod media_svg_tests;
#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod media_video_tests;
#[cfg(test)]
mod nested_add_tests;
#[cfg(test)]
mod newest_tests;
#[cfg(test)]
mod place_audit_tests;
#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod popup_cards_tests;
#[cfg(test)]
mod reload_tests;
#[cfg(test)]
mod remote_connect_tests;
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
mod slash2_tests;
#[cfg(test)]
mod slash_tests;
#[cfg(test)]
mod ssh_dialogs_tests;
#[cfg(test)]
mod ssh_form_tests;
#[cfg(test)]
mod syntax_tests;
#[cfg(test)]
mod terminal_full_tests;
#[cfg(test)]
mod terminal_marks_tests;
#[cfg(test)]
mod terminal_right_tests;
#[cfg(test)]
mod terminal_tab_drag_tests;
#[cfg(test)]
mod terminal_tests;
#[cfg(test)]
mod tmp_tests;
#[cfg(test)]
mod welcome_rule_tests;
#[cfg(all(test, feature = "window"))]
mod window_frontend_tests;
#[cfg(test)]
mod workspace_tests;
#[cfg(test)]
mod workspace_ui_tests;
#[cfg(test)]
mod workspaces_section_tests;

#[cfg(test)]
mod remote_setting_tests;
