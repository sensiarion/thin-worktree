# thin-worktree

An MCP server (and CLI) that makes `git worktree` cheap for agents.

A fresh `git worktree` only contains git-tracked files. Your `.env`,
`node_modules/`, and Cargo `target/` are missing — so setups break and naive
copies explode disk (a Rust `target/` is easily 3–12 GB per worktree).

`thin-worktree` creates the worktree, then **copy-on-write (reflink) clones
every non-git file** (gitignored + untracked) from the main working tree into
it. The clone is independent but shares disk blocks until written — near-zero
extra space until divergence, and **no risk of corrupting the main tree** (it
is not a symlink).

## COW-only, by design

There is **no full-copy fallback**. On a filesystem without reflink support
`create_worktree` hard-fails (a full copy would defeat the entire point).
Supported: **APFS** (macOS), **btrfs** / **XFS `reflink=1`** / bcachefs
(Linux), **ReFS Dev Drive** (Windows).

## Install

```sh
cargo install --path .
# or: cargo build --release  -> target/release/thin-worktree
```

Register with Claude Code:

```sh
claude mcp add thin-worktree -- thin-worktree
```

(Run the command from inside the repo you want to manage, or pass `repo` to
each tool. The server's working directory is the default repo.)

## MCP tools

| Tool | Purpose |
|------|---------|
| `create_worktree` | `git worktree add` + COW-clone all non-git files into it. |
| `list_worktrees` | List worktrees (path, branch, HEAD). |
| `worktree_status` | Non-git delta (added/modified/deleted) vs the main tree. |
| `promote` | COW-copy chosen changed non-git files back to the main tree. Rejects git-tracked paths. |
| `remove_worktree` | `git worktree remove` (with optional `force`). |

The server advertises these semantics in its MCP `instructions` so the agent
knows non-git changes need explicit `promote`, while tracked changes use the
normal git/branch/PR flow.

## CLI (same logic, for scripts/testing)

```sh
thin-worktree create  --branch feat --path ../myrepo-feat
thin-worktree list
thin-worktree status  --worktree ../myrepo-feat
thin-worktree promote --worktree ../myrepo-feat --path .env --path .config/local.toml
thin-worktree remove  --worktree ../myrepo-feat --force
thin-worktree serve     # explicit MCP stdio server (default with no subcommand)
```

## Caveats

- **Cargo `target/`**: Cargo embeds absolute paths in some artifacts, so a few
  things may rebuild after the move. The reflink itself is near-free, so this
  still beats both a from-scratch build and a full copy. Each worktree gets
  its own cloned `target/` (a shared `CARGO_TARGET_DIR` corrupts under
  concurrent builds).
- **Many small files** (huge `node_modules`): reflink is per-file, so the
  bottleneck is the inode/metadata count, not bytes — fast, but not instant.
- **Worktree path must be outside the main tree** (enforced).
- Windows symlink recreation needs Developer Mode / privilege.
