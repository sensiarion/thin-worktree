use std::path::PathBuf;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, Content, Implementation, ProtocolVersion, ServerCapabilities, ServerInfo,
};
use rmcp::{schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler};
use serde::Serialize;

use crate::worktree;

const INSTRUCTIONS: &str = "\
thin-worktree creates git worktrees whose non-git files (everything gitignored \
or untracked: node_modules/, Cargo target/, .env, local config) are \
COPY-ON-WRITE clones of the main working tree.

What this means for you, the agent:
- A new worktree is fully usable immediately: deps and env files are already \
  there. No reinstall needed.
- Those clones are INDEPENDENT. Rebuilding target/, mutating node_modules, \
  editing .env in the worktree is cheap and does NOT affect the main tree.
- Non-git changes are NOT auto-synced back. Call `worktree_status` to see \
  changed/added/deleted non-git files, then `promote` to copy chosen ones \
  back to the main tree.
- Git-tracked changes flow back via normal git/branch/PR flow, NOT promote \
  (promote refuses tracked paths).
- COW-only: on a filesystem without reflink support, `create_worktree` \
  hard-fails instead of doing a huge full copy. Use APFS / btrfs / \
  XFS(reflink=1) / Windows ReFS Dev Drive.

Excluding paths that break when relocated:
- Some non-git paths must NOT be cloned because they bake an absolute path \
  or machine state: non-relocatable `.venv/` (see venv warnings in the \
  create report), unix sockets, pid/lock files, machine-specific caches.
- Create/edit a `.workdirignore` file at the REPO ROOT to skip them. Syntax \
  is .dockerignore/.gitignore style: `#` comments, `!` to re-include, \
  leading or internal `/` anchors to the repo root, trailing `/` = \
  directory-only, `*` (not `/`), `**` (any), `?`. Last matching rule wins.
- Example `.workdirignore`: a line `.venv/` skips a non-relocatable venv so \
  the agent recreates it fresh in the worktree instead of inheriting a \
  stale one. The create report shows `workdirignore_applied` and \
  `stats.excluded` (count skipped). Prefer this over letting a broken venv \
  or socket get cloned.

Tools: create_worktree, list_worktrees, worktree_status, promote, \
remove_worktree.";

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct CreateArgs {
    /// Name of the new branch to create for the worktree.
    pub branch: String,
    /// Base commit/branch for the new branch. Defaults to current HEAD.
    pub base: Option<String>,
    /// Worktree directory. Defaults to a sibling of the repo named
    /// `<repo>-<branch>`. Must be outside the main working tree.
    pub path: Option<String>,
    /// Any directory inside the target repo. Defaults to the server's CWD.
    pub repo: Option<String>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct WorktreeArg {
    /// Path to the worktree.
    pub worktree: String,
    /// Any directory inside the target repo. Defaults to the server's CWD.
    pub repo: Option<String>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct PromoteArgs {
    /// Path to the worktree to promote changes FROM.
    pub worktree: String,
    /// Repo-relative non-git paths to COW-copy back into the main tree.
    pub paths: Vec<String>,
    /// Any directory inside the target repo. Defaults to the server's CWD.
    pub repo: Option<String>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct RemoveArgs {
    /// Path to the worktree to remove.
    pub worktree: String,
    /// Pass --force to git worktree remove (discards non-git changes).
    pub force: Option<bool>,
    /// Any directory inside the target repo. Defaults to the server's CWD.
    pub repo: Option<String>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct RepoArg {
    /// Any directory inside the target repo. Defaults to the server's CWD.
    pub repo: Option<String>,
}

#[derive(Clone)]
pub struct ThinWorktree {
    // Required by rmcp's #[tool_router]/#[tool_handler]; consumed only via the
    // generated handler + Clone, so direct-read dead-code analysis misses it.
    #[expect(dead_code, reason = "held for rmcp tool routing")]
    tool_router: ToolRouter<ThinWorktree>,
}

impl Default for ThinWorktree {
    fn default() -> Self {
        Self::new()
    }
}

fn resolve_repo(repo: Option<String>) -> PathBuf {
    repo.map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn ok_json<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
    Ok(CallToolResult::success(vec![Content::text(text)]))
}

async fn blocking<T, F>(f: F) -> Result<T, McpError>
where
    F: FnOnce() -> crate::Result<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(McpError::internal_error(e.to_string(), None)),
        Err(join) => Err(McpError::internal_error(
            format!("task panicked: {join}"),
            None,
        )),
    }
}

#[tool_router]
impl ThinWorktree {
    #[must_use]
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Create a git worktree and COW-clone all non-git files (node_modules, target, .env, untracked/ignored) into it. Reflink-only: hard-fails on filesystems without copy-on-write instead of a full copy."
    )]
    async fn create_worktree(
        &self,
        Parameters(args): Parameters<CreateArgs>,
    ) -> Result<CallToolResult, McpError> {
        let report = blocking(move || {
            let repo = resolve_repo(args.repo);
            worktree::create(
                &repo,
                &args.branch,
                args.base.as_deref(),
                args.path.as_deref().map(std::path::Path::new),
            )
        })
        .await?;
        ok_json(&report)
    }

    #[tool(description = "List git worktrees (path, branch, HEAD).")]
    async fn list_worktrees(
        &self,
        Parameters(args): Parameters<RepoArg>,
    ) -> Result<CallToolResult, McpError> {
        let worktrees = blocking(move || worktree::list(&resolve_repo(args.repo))).await?;
        ok_json(&worktrees)
    }

    #[tool(
        description = "Show non-git file delta (added/modified/deleted) between a worktree and the main tree, so you know what `promote` would move."
    )]
    async fn worktree_status(
        &self,
        Parameters(args): Parameters<WorktreeArg>,
    ) -> Result<CallToolResult, McpError> {
        let report = blocking(move || {
            worktree::status(&resolve_repo(args.repo), std::path::Path::new(&args.worktree))
        })
        .await?;
        ok_json(&report)
    }

    #[tool(
        description = "COW-copy selected changed non-git files from a worktree back into the main tree. Refuses git-tracked paths — use normal git/branch flow for those."
    )]
    async fn promote(
        &self,
        Parameters(args): Parameters<PromoteArgs>,
    ) -> Result<CallToolResult, McpError> {
        let report = blocking(move || {
            worktree::promote(
                &resolve_repo(args.repo),
                std::path::Path::new(&args.worktree),
                &args.paths,
            )
        })
        .await?;
        ok_json(&report)
    }

    #[tool(
        description = "Remove a worktree (git worktree remove). With force=true, discards its non-git changes."
    )]
    async fn remove_worktree(
        &self,
        Parameters(args): Parameters<RemoveArgs>,
    ) -> Result<CallToolResult, McpError> {
        blocking(move || {
            worktree::remove(
                &resolve_repo(args.repo),
                std::path::Path::new(&args.worktree),
                args.force.unwrap_or(false),
            )
        })
        .await?;
        ok_json(&serde_json::json!({ "removed": true }))
    }
}

#[tool_handler]
impl ServerHandler for ThinWorktree {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_protocol_version(ProtocolVersion::V_2024_11_05)
            .with_instructions(INSTRUCTIONS.to_string())
    }
}
