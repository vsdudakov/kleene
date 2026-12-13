//! Filesystem policies shared by every consumer.
pub mod isolated;
pub mod paths;
pub use isolated::{Patch, ProjectTree, ScratchCopy, Workspace};
pub mod bulk;
pub mod foreach;
