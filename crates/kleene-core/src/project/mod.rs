//! Project analysis shared by tools, language adapters and subprocesses.
pub use crate::languages::checks as check;
pub mod context;
pub use crate::languages::diagnostics;
pub mod diff;
pub mod gather;
pub use crate::languages::imports;
pub mod locate;
pub use crate::languages::mutations as mutants;
pub mod candidates;
pub mod search;
