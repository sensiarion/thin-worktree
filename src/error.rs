use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not inside a git repository: {0}")]
    NotAGitRepo(PathBuf),

    #[error("git {args} failed:\n{stderr}")]
    Git { args: String, stderr: String },

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(
        "filesystem at {path} does not support copy-on-write (reflink). \
         thin-worktree is COW-only and will NOT fall back to a full copy. \
         Use a reflink-capable filesystem: APFS (macOS), btrfs or \
         XFS(reflink=1) (Linux), or a ReFS Dev Drive (Windows). \
         Underlying error: {source}"
    )]
    ReflinkUnsupported {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("reflink failed for {path}: {source}")]
    Reflink {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("refusing to promote git-tracked path '{0}': tracked files must flow back via normal git/branch flow, not promote")]
    TrackedPathRejected(String),

    #[error("invalid path '{0}': must be relative and stay inside the worktree")]
    InvalidPath(String),

    #[error("path not found in worktree: {0}")]
    PathNotFound(String),

    #[error("worktree path {0} is inside the repository; choose a path outside the main working tree")]
    WorktreeInsideRepo(PathBuf),
}
