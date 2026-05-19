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

## Install as a Claude Code plugin (recommended)

The repo *is* a Claude Code plugin: it bundles the MCP server plus two hooks.

```sh
cargo install --path .          # puts `thin-worktree` on PATH (hooks need it)
```

Then in Claude Code:

```
/plugin marketplace add /path/to/thin-worktree
/plugin install thin-worktree
```

This wires up:
- the **`thin-worktree` MCP server** (tools below),
- a **SessionStart** hook that tells the agent the capability exists and how
  to use it (no need to prompt it),
- a **PostToolUse** guarded **auto-COW** hook: a raw `git worktree add` is
  automatically COW-populated — only on a reflink-capable FS, idempotent,
  silent no-op otherwise (never breaks the command).

Cursor / other MCP clients: register the server directly —
`{"command":"thin-worktree"}` — hooks are Claude Code-specific.

## MCP tools

| Tool | Purpose |
|------|---------|
| `create_worktree` | `git worktree add` + COW-clone all non-git files into it. |
| `populate_worktree` | COW-clone non-git files into an *existing* worktree (idempotent). |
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

## Excluding paths: `.workdirignore`

Some non-git paths must **not** be cloned — they bake an absolute path or
machine state and break when relocated: a non-relocatable `.venv/`, unix
sockets, pid/lock files, host-specific caches.

Put a `.workdirignore` at the **repo root**. Syntax is
.dockerignore/.gitignore style:

```gitignore
# skip a non-relocatable venv (recreate it fresh in the worktree)
.venv/
# host-specific caches anywhere
**/.cache/
*.sock
# but keep this one
!important.sock
```

Rules: `#` comment, `!` re-include, leading or internal `/` anchors to repo
root, trailing `/` = directory-only, `*` (not `/`), `**` (any incl `/`), `?`
(one, not `/`). Last matching rule wins. Applied both to top-level non-git
entries and to paths nested inside cloned dirs. The `create_worktree` report
shows `workdirignore_applied` and `stats.excluded`.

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

### Python virtualenvs

Package contents (`site-packages`, incl. multi-GB deps like torch) are
reflinked and **never reinstalled** — they are path-independent. Only the tiny
venv *scaffolding* (`activate`, `pyvenv.cfg`, `bin/` console-script shebangs)
bakes an absolute path and goes stale when cloned to a new location.

`create_worktree` scans cloned non-git dirs for `pyvenv.cfg` and reports each
venv under `venvs` with a `manager` + `warning`:

| `manager` | Meaning | Action in the worktree |
|-----------|---------|------------------------|
| `uv_relocatable` | `uv venv --relocatable` — scaffolding is path-independent | Nothing, just works |
| `uv` | `uv venv` default | Use `uv run` / `<venv>/bin/python -m <tool>` (works); `activate`/scripts point at the original path |
| `stdlib` | `python -m venv` / virtualenv / poetry in-project | Use `<venv>/bin/python -m <tool>` (works); `activate`/`pip`/scripts point at the original path |

Poetry's default (non-in-project) venv lives outside the repo, so it isn't
cloned at all — both worktrees share it. For per-worktree isolation, prefer
`uv venv --relocatable`.
