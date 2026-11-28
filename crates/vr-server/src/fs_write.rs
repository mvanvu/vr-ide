//! Write-side file system handlers (save, create, rename, delete).

use std::sync::Arc;

use vr_proto::msg::{Request, RpcError};

use crate::dispatch::{Ctx, Stream};

/// Per-connection state of this module.
#[derive(Debug, Default)]
pub struct State {}

/// Answers the requests `dispatch` routes here. Not implemented yet: every request is refused
/// as unsupported.
pub fn handle(_ctx: &Arc<Ctx>, stream: Stream, _req: Request) {
    stream.finish(Err(RpcError::Unsupported));
}
