//! Native team orchestration: board model, store, scheduler, process supervision, the MCP
//! control channel and the task git lifecycle. Each submodule is filled by its own task row.

/// The team state folder at a repo root (D110; formerly `.ai-dev-team`).
pub const STATE_DIR: &str = ".vr-team";

/// The state folder before D110. A read-only viewer (`orch::store::BoardStore::open` with
/// `Access::ReadOnly`) uses it, one folder as a whole, only while [`STATE_DIR`] does not exist;
/// nothing ever writes to it.
pub const LEGACY_STATE_DIR: &str = ".ai-dev-team";

pub mod accounts;
pub mod board;
pub mod board_md;
pub mod heavy;
pub mod lifecycle;
pub mod mcp;
pub mod mcp_proto;
pub mod merge;
pub mod peer;
pub mod runtime;
pub mod sched;
pub mod shim;
pub mod store;
pub mod stream;
pub mod tools;
pub mod watchdog;
pub mod worker;
