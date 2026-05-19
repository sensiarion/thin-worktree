# Changelog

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
- Claude Code plugin: bundled MCP server, SessionStart awareness hook, and a
  guarded auto-COW hook on raw `git worktree add` (both implemented in the
  binary — no shell/python; works on macOS, Linux, Windows).
- Shipped via [mcp-bin](https://github.com/sensiarion/mcp-bin); prebuilt
  binaries for macOS arm64, Linux x86_64/arm64, Windows x86_64 (cargo-dist).
