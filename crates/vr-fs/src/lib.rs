//! File tree, file operations, fuzzy file index and the workspace file system seam.

#[cfg(any(test, feature = "test-util"))]
pub mod conformance;
pub mod file_index;
pub mod ops;
pub mod place;
pub mod tree;

pub use file_index::{FileIndex, IndexMsg};
pub use ops::{
    BatchResult, FakeTrash, FsOpError, SystemTrash, Trash, ensure_within, validate_name,
};
pub use place::{
    LocalFs, PlaceFs, PlaceKind, PlaceNode, PlaceSave, PlaceWatch, SaveHow, Seen, ServerFs,
    WatchSet, WorkspaceFs,
};
pub use tree::{Node, NodeKind, SymlinkTarget, Tree};
pub use vr_core::place::{At, LocalPath, PlaceId};
