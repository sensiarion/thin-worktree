# Changelog

## Unreleased

- Fix: a session started in a subdirectory of the main tree no longer
  gets the main tree's non-git files cloned into that subdirectory. From a
  subdirectory, git prints `--git-dir` absolute and `--git-common-dir`
  relative; 0.1.1 compared the two as strings, took every subdirectory for
  a linked worktree, and SessionStart COW-filled `node_modules/`, `.env`
  and the rest into it — cut short by the 5 s hook timeout, so partially.
  The paths are now compared resolved.
- SessionStart in a subdirectory of a real linked worktree populates the
  worktree's root, not the subdirectory. `git::linked_worktree` replaces
  `linked_worktree_main` and returns both the main tree and the root.

## 0.1.2

- New bundled skill at `skills/thin-worktree/SKILL.md`. It triggers
  the thin-worktree MCP tools whenever the user asks for a new
  worktree / parallel branch / isolated workspace, and stays active
  inside subagent contexts (Explore, general-purpose, Task) where
  the SessionStart hook does not reach. No code or behavior change —
  the MCP server and hooks are unchanged.

## 0.1.1

- Faster session start: `linked_worktree_main` is now a single
  `git rev-parse` call instead of two git invocations + canonicalize syscalls.
- Faster populate: the two `git ls-files` invocations run concurrently;
  the inside-repo overlap check is skipped entirely for sibling worktrees
  (no per-entry path allocation in the common case).
- Cheaper PostToolUse hook: the substring guard skips the JSON parse
  unless the Bash command contains `worktree add` (was `worktree`).
- Internal cleanups: tighter venv warnings, dedup'd test scaffolding,
  no user-facing API or behavior change.

## 0.1.0

- Initial release: `thin-worktree` MCP server + CLI.
- `create_worktree` / `populate_worktree`: create or fill a git worktree by
  copy-on-write (reflink) cloning every non-git file (node_modules/, Cargo
  target/, .env, untracked/ignored). COW-only — hard-fails on filesystems
  without reflink instead of doing a full copy.
- `worktree_status` / `promote`: see non-git changes in a worktree and copy
  selected ones back to the main tree (tracked files use normal git flow).
- `.workdirignore` (repo root, .dockerignore/.gitignore syntax) excludes
  paths that break when relocated (non-relocatable `.venv/`, sockets, …).
- Python venv detection: `venvs[]` in the report flags uv-relocatable vs
  non-relocatable scaffolding with permission-gated recreate guidance.
- `create_worktree` is idempotent: a second call on the same path, or
  creating on top of an existing/Claude-Code-made worktree (incl. inside
  `.claude/worktrees/`), just COW-fills it instead of erroring; existing
  branches are attached, not recreated. The worktree path is self-excluded
  from the clone set so an inside-repo worktree never recurses.
- Claude Code plugin: bundled MCP server + two in-binary hooks (no
  shell/python; macOS/Linux/Windows). SessionStart also auto-COW-fills the
  worktree when the session starts inside one (Claude Code creates worktrees
  internally, not via Bash); PostToolUse covers raw `git worktree add`
  (Cursor/manual). Hooks invoke the exact versioned mcp-bin cache path so
  they never run a drifting `latest`; `cargo xtask bump` keeps it in lockstep.
- Shipped via [mcp-bin](https://github.com/sensiarion/mcp-bin); prebuilt
  binaries for macOS arm64, Linux x86_64/arm64, Windows x86_64 (cargo-dist).
