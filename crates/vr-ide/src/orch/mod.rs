//! Native team orchestration: board model, store, scheduler, process supervision, the MCP
//! control channel and the task git lifecycle. Each submodule is filled by its own task row.

/// The team state folder at a repo root: the ai-dev-team plugin's own folder (D120).
pub const STATE_DIR: &str = ".ai-dev-team";

/// The state folder vr-ide used before D120. [`migrate`] moves it to [`STATE_DIR`] once; until
/// then a read-only viewer (`orch::store::BoardStore::open` with `Access::ReadOnly`) uses it,
/// one folder as a whole, only while [`STATE_DIR`] does not exist; nothing else writes to it.
pub const LEGACY_STATE_DIR: &str = ".vr-team";

pub mod accounts;
pub mod board;
pub mod board_md;
pub mod heavy;
pub mod lifecycle;
pub mod mcp;
pub mod mcp_proto;
pub mod merge;
pub mod migrate;
// The native monitor (P3): one file per task row, all `mon_` prefixed.
pub mod mon_apply;
pub mod mon_collect;
pub mod mon_detect;
pub mod mon_digest;
pub mod mon_model;
pub mod mon_override;
pub mod mon_pr;
pub mod mon_run;
pub mod mon_store;
pub mod mon_task;
pub mod mon_validate;
pub mod peer;
pub mod runtime;
pub mod sched;
pub mod shim;
pub mod store;
pub mod stream;
pub mod tools;
pub mod watchdog;
pub mod worker;
