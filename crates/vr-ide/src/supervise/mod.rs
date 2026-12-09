//! Process supervision for the children vr-ide starts itself (Disk Cleanup's git, tool and
//! docker runs): the process-group [`watchdog`] and the `orch-shim` supervision [`shim`] it puts
//! in front of a command, so nothing a run started outlives vr-ide.

pub mod shim;
pub mod watchdog;
