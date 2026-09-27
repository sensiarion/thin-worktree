use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};

/// A non-git path relative to the repository root.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    /// Repo-relative POSIX path. Directories keep no trailing slash.
    pub rel: String,
    pub is_dir: bool,
}

/// A worktree as reported by `git worktree list --porcelain`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
}

fn run(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(Error::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(out.stdout)
}

/// `git -C <root> <args>` for its exit status only (no output capture).
/// Err only if git can't be spawned; a non-zero exit is `Ok(false)`.
fn run_status(root: &Path, args: &[&str]) -> Result<bool> {
    Ok(Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .status()?
        .success())
}

/// Repo-relative POSIX path (as stored in [`Entry::rel`]) to a native path.
pub fn rel_to_native(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

/// Resolve the main working-tree root for any directory inside a repo.
pub fn repo_root(dir: &Path) -> Result<PathBuf> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    if !out.status.success() {
        return Err(Error::NotAGitRepo(dir.to_path_buf()));
    }
    let s = String::from_utf8_lossy(&out.stdout);
    Ok(PathBuf::from(s.trim()))
}

fn path_arg(p: &Path) -> Result<&str> {
    p.to_str()
        .ok_or_else(|| Error::InvalidPath(p.display().to_string()))
}

/// `git worktree add` — `-b <branch> [<base>]` for a new branch, or attach an
/// existing `<branch>` (no `-b`, base ignored: a branch already has a tip).
pub fn worktree_add(root: &Path, path: &Path, branch: &str, base: Option<&str>) -> Result<()> {
    let path = path_arg(path)?;
    let mut args = vec!["worktree", "add"];
    if branch_exists(root, branch)? {
        args.push(path);
        args.push(branch);
    } else {
        args.extend(["-b", branch, path]);
        if let Some(base) = base {
            args.push(base);
        }
    }
    run(root, &args)?;
    Ok(())
}

pub fn worktree_remove(root: &Path, path: &Path, force: bool) -> Result<()> {
    let path = path_arg(path)?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path);
    run(root, &args)?;
    Ok(())
}

pub fn worktree_list(root: &Path) -> Result<Vec<Worktree>> {
    let out = run(root, &["worktree", "list", "--porcelain"])?;
    let text = String::from_utf8_lossy(&out);
    let mut worktrees = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                worktrees.push(w);
            }
            cur = Some(Worktree {
                path: PathBuf::from(p),
                branch: None,
                head: None,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(w) = cur.as_mut() {
                w.head = Some(h.to_string());
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(w) = cur.as_mut() {
                w.branch = Some(b.trim_start_matches("refs/heads/").to_string());
            }
        }
    }
    if let Some(w) = cur.take() {
        worktrees.push(w);
    }
    Ok(worktrees)
}

/// The MAIN working tree (first `git worktree list` entry), resolved from
/// anywhere in the repo — including a linked worktree, where
/// `rev-parse --show-toplevel` would point at the worktree itself.
pub fn main_worktree(dir: &Path) -> Result<PathBuf> {
    let out = run(dir, &["worktree", "list", "--porcelain"])
        .map_err(|_| Error::NotAGitRepo(dir.to_path_buf()))?;
    String::from_utf8_lossy(&out)
        .lines()
        .find_map(|l| l.strip_prefix("worktree ").map(PathBuf::from))
        .ok_or_else(|| Error::NotAGitRepo(dir.to_path_buf()))
}

/// A linked worktree, located from anywhere inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktree {
    /// The main working tree the worktree was added from.
    pub main: PathBuf,
    /// The linked worktree's own root — what gets populated, whichever
    /// subdirectory the lookup started from.
    pub top: PathBuf,
}

/// If `dir` is inside a LINKED worktree, return it and its main tree. `None`
/// for the main tree (or any directory inside it) and on any git error —
/// callers (the SessionStart hook) degrade gracefully.
///
/// One git invocation: `--git-dir` and `--git-common-dir` name the same
/// directory exactly when we're in the main tree, and the common gitdir's
/// parent is the main tree (`<main>/.git`).
pub fn linked_worktree(dir: &Path) -> Option<LinkedWorktree> {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "rev-parse",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&out.stdout).ok()?;
    let mut lines = text.lines();
    let top = PathBuf::from(lines.next()?);
    let git_dir = dir.join(lines.next()?);
    let common = dir.join(lines.next()?);
    // Compared as resolved paths, never as the strings git prints: from a
    // subdirectory of the MAIN tree git gives `--git-dir` absolute and
    // `--git-common-dir` relative (`../../.git`). Unequal strings made every
    // subdirectory look like a linked worktree, and SessionStart COW-filled
    // the main tree's node_modules/.env into it.
    if git_dir.canonicalize().ok()? == common.canonicalize().ok()? {
        return None;
    }
    let main = common.parent()?.to_path_buf();
    Some(LinkedWorktree { main, top })
}

/// True if `branch` exists as a local ref in `root`.
pub fn branch_exists(root: &Path, branch: &str) -> Result<bool> {
    run_status(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

fn collect_zero_terminated(bytes: &[u8], out: &mut Vec<Entry>) {
    for raw in bytes.split(|b| *b == 0) {
        if raw.is_empty() {
            continue;
        }
        let mut rel = String::from_utf8_lossy(raw).into_owned();
        // `--directory` makes git append `/` to fully-ignored dirs; strip it
        // and use that as the is_dir signal.
        let is_dir = rel.ends_with('/');
        while rel.ends_with('/') {
            rel.pop();
        }
        if rel.is_empty() || rel == ".git" || rel.starts_with(".git/") {
            continue;
        }
        out.push(Entry { rel, is_dir });
    }
}

/// Every path present on disk that a fresh `git worktree add` would NOT
/// create: gitignored entries (fully-ignored dirs collapsed to a single
/// entry, so `node_modules/` / `target/` are one walk) plus untracked files.
/// Both ls-files invocations run concurrently — each forks git and is
/// dominated by latency, so overlapping them ~halves wall time.
pub fn non_git_entries(root: &Path) -> Result<Vec<Entry>> {
    const BASE: &[&str] = &[
        "ls-files",
        "-z",
        "--others",
        "--exclude-standard",
        "--directory",
    ];
    let (ignored, untracked) = std::thread::scope(|s| -> Result<(Vec<u8>, Vec<u8>)> {
        let mut with_ignored: Vec<&str> = BASE.to_vec();
        with_ignored.insert(3, "--ignored");
        let i = s.spawn(move || run(root, &with_ignored));
        let u = s.spawn(|| run(root, BASE));
        Ok((
            i.join().expect("ls-files --ignored thread")?,
            u.join().expect("ls-files thread")?,
        ))
    })?;

    let mut entries = Vec::new();
    collect_zero_terminated(&ignored, &mut entries);
    collect_zero_terminated(&untracked, &mut entries);

    entries.sort_unstable_by(|a, b| a.rel.cmp(&b.rel));
    entries.dedup_by(|a, b| a.rel == b.rel);
    Ok(entries)
}

/// True if `rel` is tracked in the index at `root`.
pub fn is_tracked(root: &Path, rel: &str) -> Result<bool> {
    run_status(root, &["ls-files", "--error-unmatch", "--", rel])
}
