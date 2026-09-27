//! Claude Code hook entry points, implemented in-binary so the plugin needs
//! no shell/python — works identically on macOS, Linux and Windows.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{git, worktree};

/// Injected as SessionStart context so the agent knows the capability exists.
pub const SESSION_START: &str = "\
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
- `uv_relocatable` -> just works.
- `uv` / `stdlib` (warning set) -> site-packages (incl. torch) import fine;
  only `activate`/`pip`/console scripts hold the original path. Works as-is
  via `<venv>/bin/python -m <tool>` or `uv run`. To recreate cleanly it is
  DESTRUCTIVE/SLOW — ASK THE USER FIRST, then follow the report's guidance
  (uv `--relocatable` + `uv sync`, or `.workdirignore` + recreate; caches
  reused so heavy deps don't fully re-download).";

/// SessionStart entry point. Claude Code starts a session INSIDE the new
/// worktree (CLI `--worktree`, EnterWorktree, desktop parallel sessions),
/// and it creates the worktree itself — never via the Bash tool, so the
/// PostToolUse auto-COW never sees it. Here we detect "this session is in a
/// linked worktree" and idempotently COW-fill it from the main tree (a
/// no-op if already filled / not reflink-capable). Always returns the
/// awareness context to print.
pub fn session_start() -> String {
    let Ok(cwd) = std::env::current_dir() else {
        return SESSION_START.to_string();
    };
    let Some(linked) = git::linked_worktree(&cwd) else {
        return SESSION_START.to_string();
    };
    // The worktree's root, not the session's cwd: a session started in a
    // subdirectory would otherwise get the whole tree's non-git files there.
    match worktree::populate(&linked.main, &linked.top) {
        Ok(r) => format!(
            "{SESSION_START}\n\n[thin-worktree] auto-COW into this worktree: \
             {} non-git entries, {} files (run `worktree_status` to see \
             non-git changes; `venvs` field flags non-relocatable venvs).",
            r.non_git_entries, r.stats.files
        ),
        Err(_) => SESSION_START.to_string(),
    }
}

/// Minimal POSIX-ish word split: handles spaces, single/double quotes and
/// backslash escapes — enough to recover the args of a `git worktree add`
/// command line. Returns `None` on an unterminated quote.
fn split_command(input: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '\'' => {
                has = true;
                let mut closed = false;
                for q in chars.by_ref() {
                    if q == '\'' {
                        closed = true;
                        break;
                    }
                    cur.push(q);
                }
                if !closed {
                    return None; // unterminated single quote
                }
            }
            '"' => {
                has = true;
                let mut closed = false;
                while let Some(q) = chars.next() {
                    if q == '"' {
                        closed = true;
                        break;
                    }
                    if q == '\\' && chars.peek().is_some_and(|&n| matches!(n, '"' | '\\' | '$' | '`')) {
                        cur.push(chars.next().expect("peeked"));
                        continue;
                    }
                    cur.push(q);
                }
                if !closed {
                    return None; // unterminated double quote
                }
            }
            '\\' => {
                has = true;
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            _ => {
                has = true;
                cur.push(c);
            }
        }
    }
    if has {
        words.push(cur);
    }
    Some(words)
}

/// `git worktree add` options that consume the following token as a value.
const VALUE_OPTS: &[&str] = &["-b", "-B", "--reason", "--orphan"];

/// From a tokenized command, find a `git worktree add` and return
/// `(repo_dir_token, worktree_path_token)` if present.
fn extract_worktree_add(tokens: &[String]) -> Option<(Option<&str>, &str)> {
    let mut repo: Option<&str> = None;
    let mut i = 0;
    while i + 1 < tokens.len() {
        if tokens[i] == "-C" {
            repo = tokens.get(i + 1).map(String::as_str);
        }
        if tokens[i] == "worktree" && tokens[i + 1] == "add" {
            let mut j = i + 2;
            while j < tokens.len() {
                let t = tokens[j].as_str();
                if t == "--" {
                    j += 1;
                    continue;
                }
                if VALUE_OPTS.contains(&t) {
                    j += 2;
                    continue;
                }
                if t.starts_with('-') {
                    j += 1;
                    continue;
                }
                return Some((repo, t));
            }
            return None;
        }
        i += 1;
    }
    None
}

fn resolve(base: &Path, p: &str) -> PathBuf {
    let pb = Path::new(p);
    if pb.is_absolute() {
        pb.to_path_buf()
    } else {
        base.join(pb)
    }
}

/// PostToolUse(Bash) guarded auto-COW. Reads the hook JSON from `reader`.
/// Always succeeds for the caller's purposes (never breaks the agent's
/// command): on any miss it just returns `None`. On a successful populate it
/// returns a one-line summary to print as hook context.
pub fn auto_cow(mut reader: impl Read) -> Option<String> {
    let mut buf = String::new();
    reader.read_to_string(&mut buf).ok()?;
    // Runs after EVERY Bash tool call; only a `git worktree add` is relevant.
    // Cheap substring bail before the full JSON parse + tokenize.
    if !buf.contains("worktree add") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&buf).ok()?;

    if v.get("tool_name").and_then(|x| x.as_str()) != Some("Bash") {
        return None;
    }
    let command = v
        .get("tool_input")
        .and_then(|t| t.get("command"))
        .and_then(|c| c.as_str())?;
    let cwd = v
        .get("cwd")
        .and_then(|c| c.as_str())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;

    let tokens = split_command(command)?;
    let (repo_tok, path_tok) = extract_worktree_add(&tokens)?;

    let repo = repo_tok.map_or_else(|| cwd.clone(), |r| resolve(&cwd, r));
    let worktree = resolve(&cwd, path_tok);
    if !worktree.is_dir() {
        return None;
    }

    // populate self-guards: probes reflink (errors on non-COW FS, swallowed
    // here) and is idempotent, so a re-run after MCP create is harmless.
    let report = worktree::populate(&repo, &worktree).ok()?;
    Some(format!(
        "thin-worktree: COW-populated {} ({} non-git entries, {} files{}). \
         Check the `venvs` field if a Python venv was cloned.",
        worktree.display(),
        report.non_git_entries,
        report.stats.files,
        if report.workdirignore_applied {
            format!(", {} excluded by .workdirignore", report.stats.excluded)
        } else {
            String::new()
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod split_command {
        use super::*;

        #[test]
        fn splits_plain_words() {
            assert_eq!(
                split_command("git worktree add ../wt").unwrap(),
                vec!["git", "worktree", "add", "../wt"]
            );
        }

        #[test]
        fn keeps_quoted_path_with_spaces() {
            assert_eq!(
                split_command("git worktree add \"my wt\"").unwrap(),
                vec!["git", "worktree", "add", "my wt"]
            );
        }

        #[test]
        fn none_on_unterminated_quote() {
            assert!(split_command("git worktree add \"oops").is_none());
        }
    }

    mod extract_worktree_add {
        use super::*;

        fn toks(s: &str) -> Vec<String> {
            split_command(s).unwrap()
        }

        #[test]
        fn finds_path_after_branch_option() {
            let t = toks("git worktree add -b feat ../wt");
            let (repo, path) = extract_worktree_add(&t).unwrap();
            assert!(repo.is_none() && path == "../wt");
        }

        #[test]
        fn honors_dash_c_repo_dir() {
            let t = toks("git -C /r worktree add /w");
            let (repo, path) = extract_worktree_add(&t).unwrap();
            assert_eq!((repo, path), (Some("/r"), "/w"));
        }

        #[test]
        fn none_when_not_worktree_add() {
            let t = toks("git status");
            assert!(extract_worktree_add(&t).is_none());
        }
    }
}
