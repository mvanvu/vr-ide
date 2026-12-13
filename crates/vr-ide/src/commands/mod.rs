//! Named commands, one file per group; the registry joins them.

pub mod app;
pub mod calendar;
pub mod cleanup;
pub mod completion;
pub mod dialog;
pub mod edit;
pub mod explorer;
pub mod explorer_menu;
pub mod explorer_ssh;
pub mod file;
pub mod find;
pub mod nav;
pub mod palette;
pub mod registry;
pub mod search;
pub mod slash;
pub mod ssh_dialogs;
pub mod ssh_form;
pub mod tab;
pub mod terminal;
pub mod workspace;

pub use registry::{CmdArgs, CmdResult, CommandSpec, all_commands, command_names, find};
