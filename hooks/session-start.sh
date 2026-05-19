#!/bin/sh
# thin-worktree — SessionStart awareness hook.
# stdout is injected as session context so the agent knows the capability
# exists without being told.

cat <<'EOF'
THIN-WORKTREE ACTIVE — space-efficient git worktrees via copy-on-write.

Creating a git worktree normally loses all non-git files (node_modules/,
Cargo target/, .env, local config) — setups break and naive copies waste
gigabytes. This plugin reflinks (copy-on-write) every non-git file into the
worktree: independent, near-zero extra disk until written, no risk to the
main tree.

How to use:
- Prefer the `thin-worktree` MCP tools over a bare `git worktree add`:
  create_worktree, populate_worktree, list_worktrees, worktree_status,
  promote, remove_worktree.
- If you DO run a raw `git worktree add`, the auto-COW hook populates it
  automatically (guarded: only on a reflink-capable FS — APFS / btrfs /
  XFS reflink / ReFS Dev Drive; idempotent; silent skip otherwise).
- Non-git changes do NOT auto-sync back. Use `worktree_status` to see them
  and `promote` to copy chosen ones to the main tree. Tracked changes use
  the normal git/branch/PR flow.

Excluding breakable paths:
- Put a `.workdirignore` at the repo root (.dockerignore/.gitignore syntax)
  to skip paths that bake an absolute path / machine state: non-relocatable
  `.venv/`, unix sockets, pid/lock files, host-specific caches.

Python venvs (see `venvs[]` in create/populate report):
- `uv_relocatable` → just works.
- `uv` / `stdlib` (warning set) → site-packages (incl. torch) import fine;
  only `activate`/`pip`/console scripts hold the original path. Works as-is
  via `<venv>/bin/python -m <tool>` or `uv run`. To recreate cleanly it is
  DESTRUCTIVE/SLOW — ASK THE USER FIRST, then follow the report's guidance
  (uv `--relocatable` + `uv sync`, or `.workdirignore` + recreate; caches
  reused so heavy deps don't fully re-download).
EOF
