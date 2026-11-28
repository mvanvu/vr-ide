//! Child process bookkeeping.
//!
//! The connection hands the children over here when it ends: on a drop it calls
//! [`stop_reading`], waits its grace while [`live`] reports children, then calls [`cleanup`];
//! on `Shutdown` it calls [`cleanup`] at once (D32, SEC-R20).

use crate::dispatch::Ctx;

/// Per-connection state of this module.
#[derive(Debug, Default)]
pub struct State {}

/// Number of tracked children still running.
pub fn live(_ctx: &Ctx) -> usize {
    0
}

/// After a drop: stop reading the PTYs, so children block on a full PTY instead of running on
/// unseen.
pub fn stop_reading(_ctx: &Ctx) {}

/// The kill ladder on every tracked group and adopted descendant.
pub fn cleanup(_ctx: &Ctx) {}
