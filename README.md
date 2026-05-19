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

No build step. Prebuilt binaries ship through
[mcp-bin](https://github.com/sensiarion/mcp-bin): `npx -y mcp-bin
sensiarion/thin-worktree` resolves the arch-matched binary from the latest
GitHub release on first launch and caches it in `~/.mcp-bin`. Prebuilt
targets: **macOS arm64, Linux x86_64, Linux arm64, Windows x86_64** (Intel
macOS: build from source — `cargo build --release`).

### As a Claude Code plugin (recommended)

The repo *is* a Claude Code plugin — bundled MCP server + two hooks:

```
/plugin marketplace add sensiarion/thin-worktree
/plugin install thin-worktree
```

Wires up:
- the **MCP server** (`npx -y mcp-bin sensiarion/thin-worktree@vX`, tools below),
- a **SessionStart** hook so the agent knows the capability exists,
- a **PostToolUse** guarded **auto-COW** hook: a raw `git worktree add` is
  auto COW-populated — only on a reflink-capable FS, idempotent, silent
  no-op otherwise (never breaks the command).

The hooks run the `thin-worktree` binary directly (multiplatform — no
shell/python), via the **exact versioned mcp-bin cache path**:

```
$HOME/.mcp-bin/sensiarion-thin-worktree/v<version>/thin-worktree
```

so a hook always runs the binary matching the pinned plugin version (never a
drifting `latest`). `cargo xtask bump` rewrites this path in lockstep with
the crate version — **on a version update this path moves with it**, so the
binary must be cached for that version (it is, after the MCP server launches
once for the pinned tag). No `PATH` setup needed for hooks.

Optionally add `~/.mcp-bin/bin` to `PATH` to use `thin-worktree` as a normal
CLI (mcp-bin symlinks the newest cached version there):

```sh
export PATH="$HOME/.mcp-bin/bin:$PATH"          # ~/.zshrc / ~/.bashrc
```
```powershell
$env:Path = "$HOME\.mcp-bin\bin;$env:Path"      # $PROFILE
```

### Plain MCP client (Cursor, etc.)

`.mcp.json` / `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "thin-worktree": {
      "command": "npx",
      "args": ["-y", "mcp-bin", "sensiarion/thin-worktree"]
    }
  }
}
```

Hooks are Claude-Code-specific; other clients get the MCP tools only.

### From source

```sh
cargo install --path .   # puts `thin-worktree` on PATH directly
```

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

## Releasing (maintainers / agents)

The version is hand-duplicated (Cargo.toml, the plugin `"version"`, and the
plugin's **pinned `sensiarion/thin-worktree@vX` mcp-bin tag**). The pin must
match the crate version — mcp-bin caches a tag forever, so a stale pin would
keep serving the old binary. **Never edit them individually** — one command
keeps them in lockstep (the MCP handshake version follows
`CARGO_PKG_VERSION`, so it needs no separate edit):

```
cargo xtask bump 0.2.0     # Cargo.toml + plugin.json version + pinned tag
# then:
#  1. add a CHANGELOG.md entry (BREAKING: prefix if applicable)
#  2. cargo build            # refreshes Cargo.lock
#  3. commit, git tag -a v0.2.0 -m v0.2.0
#  4. git push origin main && git push origin v0.2.0
```

Pushing a `v*` tag triggers `.github/workflows/release.yml` (cargo-dist):
builds macOS arm64 + Linux x64/arm64 + Windows x64 archives, each with a
`.sha256`, and publishes the GitHub release. mcp-bin downloads and
checksum-verifies from there.
