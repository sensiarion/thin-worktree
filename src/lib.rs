//! COW-cloning git worktree engine.
//!
//! Creates git worktrees and reflinks (copy-on-write) every non-git file
//! (gitignored + untracked) from the main working tree into them, so heavy
//! dirs like `node_modules/` and Cargo `target/` are shared on disk until
//! written. COW-only: hard-fails on filesystems without reflink support
//! instead of silently doing a full copy.

pub mod clone;
pub mod error;
pub mod git;
pub mod hook;
pub mod ignore;
pub mod server;
pub mod venv;
pub mod worktree;

pub use error::{Error, Result};
