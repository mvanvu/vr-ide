//! ssh launch, ControlMaster and install steps.
//!
//! - [`argv`]: the ssh endpoint vr-ide hands over and every ssh argv built from it.
//! - [`control`]: the window's own control master (socket folder, login argv, check, close).
//! - [`scripts`]: the three constant remote scripts and the rules for their arguments.
//! - [`process`]: ssh child processes as a [`crate::transport::Transport`] or a short run.
//! - [`install`]: probe → (locate, upload) → launch, with progress and cancel.
//!
//! vr-remote parses no user text: the ssh target words come from vr-ide's validator, and the
//! only remote command line is a constant script plus checked positional arguments (SEC-R3).

pub mod argv;
pub mod control;
pub mod install;
pub mod process;
pub mod scripts;

pub use argv::SshEndpoint;
pub use control::ControlMaster;
pub use install::{ConnectOptions, Uninstalled, connect, uninstall};
pub use scripts::InstallDir;
