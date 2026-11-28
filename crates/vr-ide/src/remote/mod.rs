//! The SSH workspace of a window (02_plan-remote.md): connecting, the window's remote state
//! and its life after a drop. The place itself (`App::place`) and the command guard live in
//! [`crate::place`] and [`crate::place_table`].
//!
//! R20 registers the hooks; the connect flow (R28) and the lifecycle (R29) fill these files.

pub mod connect;
pub mod lifecycle;

use std::time::Instant;

use crate::app::App;

/// What the remote side of the UI shows besides the workspace (progress popup, link state),
/// kept on `App::remote_ui`.
#[derive(Debug, Default)]
pub struct RemoteUi {}

/// One pass of the remote side, from `App::tick`: connection progress, link events.
pub fn tick(_app: &mut App, _now: Instant) {}

/// Whether the remote side waits for something the loop should look at soon (a connect in
/// progress); the event loop then polls at the terminal rate.
pub fn busy(_app: &App) -> bool {
    false
}
