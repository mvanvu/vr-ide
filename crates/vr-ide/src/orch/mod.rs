//! Native team orchestration: board model, store, scheduler, process supervision, the MCP
//! control channel and the task git lifecycle. Each submodule is filled by its own task row.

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
pub mod store;
pub mod stream;
pub mod tools;
pub mod watchdog;
pub mod worker;
