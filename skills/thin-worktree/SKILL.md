---
name: thin-worktree
description: Copy-on-write git worktrees — every non-git file (node_modules/, target/, .env, local config) is reflinked into the new worktree so deps and environment work immediately, with near-zero extra disk. Use this skill whenever creating a worktree, branching off for parallel work, or spinning up an isolated workspace; prefer the thin-worktree MCP tools over raw `git worktree add`. Also use inside subagents — the plugin's SessionStart hook does not reach them.
---

# thin-worktree — COW git worktrees

A fresh `git worktree` only contains git-tracked files — `.env`,
`node_modules/`, Cargo `target/` are missing. `thin-worktree` reflinks
every non-git file from the main tree into the new worktree: deps work
immediately, disk stays near-free until divergence, and the main tree
cannot be corrupted.

The MCP server already advertises its own usage rules (the
`instructions` payload). This file is the **skill-side** companion:
short, triggered when the user's prompt mentions a new
worktree/branch/isolated workspace, focused on what the MCP
instructions can't reach.

## Subagent note

The plugin's SessionStart hook injects awareness context into the
**top-level** session only — it does not reach subagent contexts
(Explore, general-purpose, Task). Inside a subagent, this skill is
your standing directive: when the user wants a parallel workspace,
branch, or isolated checkout, use the MCP tools below — not raw
`git worktree add`.

## When to reach for it

- The user asks for a new worktree, parallel branch, or isolated
  workspace.
- You're about to suggest `git worktree add` — use `create_worktree`
  instead so the new tree comes with its non-git files.
- You're in an existing worktree missing deps (created via raw
  `git worktree add` somewhere the auto-COW hook didn't run) — use
  `populate_worktree`; it's idempotent.

## MCP tools (quick reference)

| Tool | Purpose |
|------|---------|
| `create_worktree` | `git worktree add` + COW-clone all non-git files. |
| `populate_worktree` | COW-clone non-git files into an existing worktree (idempotent). |
| `list_worktrees` | List worktrees (path, branch, HEAD). |
| `worktree_status` | Non-git delta vs the main tree. |
| `promote` | COW-copy chosen non-git files back to the main tree. |
| `remove_worktree` | `git worktree remove` (`force` optional). |

## Workflow examples

Create a worktree for a feature branch:

```
create_worktree(branch: "feat/new-api", path: "../myrepo-feat")
```

Inspect non-git changes inside it:

```
worktree_status(worktree: "../myrepo-feat")
```

Copy a tuned `.env` back to the main tree:

```
promote(worktree: "../myrepo-feat", paths: [".env"])
```

Remove when done:

```
remove_worktree(worktree: "../myrepo-feat", force: true)
```
