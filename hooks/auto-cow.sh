#!/bin/sh
# thin-worktree — PostToolUse(Bash) guarded auto-COW hook.
#
# When the agent runs a raw `git worktree add`, COW-populate the new worktree
# with all non-git files. Guarded + non-fatal: if thin-worktree or python3 is
# missing, the FS lacks reflink, or the path isn't a worktree, it silently
# does nothing (never breaks the agent's command). Idempotent.

command -v thin-worktree >/dev/null 2>&1 || exit 0
command -v python3 >/dev/null 2>&1 || exit 0

# Read the hook's JSON from stdin now; the python heredoc below occupies
# python's own stdin, so we hand the payload over via an env var instead.
HOOK_INPUT=$(cat)
[ -n "$HOOK_INPUT" ] || exit 0

# Parse → emit "<repo>\t<worktree_path>" or nothing.
parsed=$(HOOK_INPUT="$HOOK_INPUT" python3 - <<'PY'
import json, os, shlex, sys

try:
    data = json.loads(os.environ.get("HOOK_INPUT", ""))
except Exception:
    sys.exit(0)

if data.get("tool_name") != "Bash":
    sys.exit(0)

cmd = (data.get("tool_input") or {}).get("command") or ""
cwd = data.get("cwd") or os.getcwd()

try:
    tokens = shlex.split(cmd)
except ValueError:
    sys.exit(0)

# Locate `... worktree add ...` (also handles `git -C DIR worktree add`).
i = 0
found = None
repo_dir = cwd
while i < len(tokens) - 1:
    if tokens[i] == "-C" and i + 1 < len(tokens):
        repo_dir = tokens[i + 1]
    if tokens[i] == "worktree" and tokens[i + 1] == "add":
        found = i + 2
        break
    i += 1
if found is None:
    sys.exit(0)

VALUE_OPTS = {"-b", "-B", "--reason", "--orphan"}
path = None
j = found
while j < len(tokens):
    t = tokens[j]
    if t == "--":
        j += 1
        continue
    if t in VALUE_OPTS:
        j += 2
        continue
    if t.startswith("-"):
        j += 1
        continue
    path = t
    break
if not path:
    sys.exit(0)

if not os.path.isabs(repo_dir):
    repo_dir = os.path.join(cwd, repo_dir)
if not os.path.isabs(path):
    path = os.path.join(cwd, path)

print(repo_dir + "\t" + path)
PY
)

[ -n "$parsed" ] || exit 0

repo=$(printf '%s' "$parsed" | cut -f1)
wt=$(printf '%s' "$parsed" | cut -f2)

[ -d "$wt" ] || exit 0

# populate self-guards: probes reflink and errors (we swallow) on non-COW FS
# or if the path isn't a git worktree. Idempotent on re-run.
out=$(thin-worktree populate --worktree "$wt" --repo "$repo" 2>/dev/null) || exit 0

printf 'thin-worktree: COW-populated %s with non-git files (node_modules/target/.env etc). Check the `venvs` field if a Python venv was cloned.\n' "$wt"
exit 0
