//! Retired: the process fence is gone (S12). Server paths are kept off the local disk by
//! types instead: `At` (a place and a path), `LocalPath` (made only by `At::local`), vr-fs's
//! `PlaceFs` (refuses a path or document of another place before any I/O) and
//! `Backing::External` (a server document's local disk methods return `NotLocal`).
//!
//! No library crate checks anything here any more. What is left is the switch the vr-ide guard
//! harness (`crates/vr-ide/tests/remote_guard.rs`) and `place_tests` still name; it decides
//! nothing. S13a deletes this module together with those call sites.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// The message the retired fence refused with; nothing produces it any more.
pub const VIOLATION: &str = "remote path used on the local disk";

static ARMED: AtomicBool = AtomicBool::new(false);

/// Records that a harness asked for the fence; nothing is checked.
pub fn arm(_allowed: Vec<PathBuf>) {
    ARMED.store(true, Ordering::Release);
}

pub fn disarm() {
    ARMED.store(false, Ordering::Release);
}

pub fn armed() -> bool {
    ARMED.load(Ordering::Acquire)
}

/// Kept for the harness's call; there is no refusal left to trap.
pub fn set_trap(_on: bool) {}
