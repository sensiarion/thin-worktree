use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::clone::{clone_entry, probe_reflink, CloneStats};
use crate::error::{Error, Result};
use crate::git;
use crate::ignore::Ignore;
use crate::venv::{self, VenvInfo};

const LIST_CAP: usize = 500;

#[derive(Debug, serde::Serialize)]
pub struct PopulateReport {
    pub worktree: PathBuf,
    pub non_git_entries: usize,
    pub stats: CloneStats,
    /// Always true on success: contents are reflinked, not full-copied.
    pub copy_on_write: bool,
    /// Whether a repo-root `.workdirignore` was applied. `stats.excluded`
    /// counts paths it skipped.
    pub workdirignore_applied: bool,
    /// Python virtualenvs found among the cloned files, with relocatability
    /// warnings (non-relocatable venvs keep the original absolute path in
    /// `activate`/console scripts).
    pub venvs: Vec<VenvInfo>,
}

#[derive(Debug, serde::Serialize)]
pub struct CreateReport {
    pub branch: String,
    pub base: Option<String>,
    #[serde(flatten)]
    pub populate: PopulateReport,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct StatusReport {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    /// True if any list was capped at LIST_CAP entries.
    pub truncated: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct PromoteReport {
    pub promoted: Vec<String>,
    pub stats: CloneStats,
}

fn sanitize_branch(branch: &str) -> String {
    branch.replace(['/', '\\'], "-")
}

fn abs(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn default_worktree_path(root: &Path, branch: &str) -> PathBuf {
    let name = root
        .file_name()
        .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
    let parent = root.parent().unwrap_or(root);
    parent.join(format!("{name}-{}", sanitize_branch(branch)))
}

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// True if either path is the other, or contains it (component-wise).
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// COW-clone every non-git file from `root` into an already-existing
/// `worktree`. Probes reflink support up front and hard-fails rather than
/// ever doing a full copy. Idempotent: re-running re-reflinks in place, so
/// it is safe to call from a post-`git worktree add` hook.
fn populate_inner(root: &Path, worktree: &Path) -> Result<PopulateReport> {
    probe_reflink(worktree)?;

    let entries = git::non_git_entries(root)?;
    let ignore = Ignore::load(root);
    let workdirignore_applied = !ignore.is_empty();
    // When the worktree lives INSIDE the main tree (e.g. Claude Code's
    // .claude/worktrees/<slug>) the worktree dir and its parent show up as
    // non-git entries; cloning them would copy the worktree into itself.
    // `root` is canonicalized ONCE here; per-entry paths are joined onto it
    // lexically (no per-entry canonicalize syscall on big node_modules).
    let root_c = canon(root);
    let wt_c = canon(worktree);
    let mut stats = CloneStats::default();
    for entry in &entries {
        let native = git::rel_to_native(&entry.rel);
        if overlaps(&root_c.join(&native), &wt_c) {
            stats.excluded += 1;
            continue;
        }
        clone_entry(root, worktree, &entry.rel, &ignore, &mut stats)?;
    }

    let venvs = venv::scan(worktree, &entries);

    Ok(PopulateReport {
        worktree: worktree.to_path_buf(),
        non_git_entries: entries.len(),
        stats,
        copy_on_write: true,
        workdirignore_applied,
        venvs,
    })
}

/// COW-populate an existing worktree (e.g. one created by a raw
/// `git worktree add`). Used by the CLI `populate` and the auto-COW hook.
pub fn populate(repo_dir: &Path, worktree: &Path) -> Result<PopulateReport> {
    let root = git::repo_root(repo_dir)?;
    if !worktree.is_dir() {
        return Err(Error::PathNotFound(worktree.display().to_string()));
    }
    populate_inner(&root, worktree)
}

/// Create a worktree, then COW-clone every non-git file into it.
/// Probes reflink support up front and hard-fails (leaving the bare git
/// worktree for `remove_worktree`) rather than ever doing a full copy.
pub fn create(
    repo_dir: &Path,
    branch: &str,
    base: Option<&str>,
    path: Option<&Path>,
) -> Result<CreateReport> {
    let root = git::repo_root(repo_dir)?;
    let worktree = match path {
        Some(p) => abs(p)?,
        None => default_worktree_path(&root, branch),
    };
    if canon(&worktree) == canon(&root) {
        return Err(Error::WorktreeInsideRepo(worktree));
    }

    // Idempotent: if the path is already a registered worktree or an
    // existing git worktree dir, don't re-`git worktree add` (which would
    // error) — just COW-fill it. Covers double create_worktree calls and
    // creating on top of an existing/Claude-Code-made worktree.
    let wt_c = canon(&worktree);
    let registered = git::worktree_list(&root)?
        .iter()
        .any(|w| canon(&w.path) == wt_c);
    let already = registered || worktree.join(".git").exists();
    if !already {
        git::worktree_add(&root, &worktree, branch, base)?;
    }
    let populate = populate_inner(&root, &worktree)?;

    Ok(CreateReport {
        branch: branch.to_string(),
        base: base.map(str::to_string),
        populate,
    })
}

fn file_index(root: &Path) -> Result<BTreeMap<String, (u64, i64)>> {
    let mut index = BTreeMap::new();
    for entry in git::non_git_entries(root)? {
        let abs_path = root.join(git::rel_to_native(&entry.rel));
        if entry.is_dir {
            walk_into_index(&abs_path, &entry.rel, &mut index)?;
        } else if let Ok(meta) = abs_path.symlink_metadata() {
            index.insert(entry.rel.clone(), sig(&meta));
        }
    }
    Ok(index)
}

fn sig(meta: &std::fs::Metadata) -> (u64, i64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    (meta.len(), mtime)
}

fn walk_into_index(dir: &Path, rel_prefix: &str, index: &mut BTreeMap<String, (u64, i64)>) -> Result<()> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in read {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let child_rel = format!("{rel_prefix}/{}", entry.file_name().to_string_lossy());
        if file_type.is_dir() && !file_type.is_symlink() {
            walk_into_index(&entry.path(), &child_rel, index)?;
        } else if let Ok(meta) = entry.path().symlink_metadata() {
            index.insert(child_rel, sig(&meta));
        }
    }
    Ok(())
}

/// Delta of non-git files between the main tree and a worktree, so the agent
/// knows what `promote` would move back.
pub fn status(repo_dir: &Path, worktree: &Path) -> Result<StatusReport> {
    let root = git::repo_root(repo_dir)?;
    let main = file_index(&root)?;
    let tree = file_index(worktree)?;

    let mut report = StatusReport::default();
    for (rel, tree_sig) in &tree {
        match main.get(rel) {
            None => report.added.push(rel.clone()),
            Some(main_sig) if main_sig != tree_sig => report.modified.push(rel.clone()),
            Some(_) => {}
        }
    }
    for rel in main.keys() {
        if !tree.contains_key(rel) {
            report.deleted.push(rel.clone());
        }
    }
    for list in [&mut report.added, &mut report.modified, &mut report.deleted] {
        if list.len() > LIST_CAP {
            list.truncate(LIST_CAP);
            report.truncated = true;
        }
    }
    Ok(report)
}

fn validate_rel(rel: &str) -> Result<()> {
    let p = Path::new(rel);
    if rel.is_empty()
        || p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(Error::InvalidPath(rel.to_string()));
    }
    Ok(())
}

/// COW-clone selected changed non-git files from a worktree back into the
/// main tree. Refuses git-tracked paths (those use normal git flow).
pub fn promote(repo_dir: &Path, worktree: &Path, paths: &[String]) -> Result<PromoteReport> {
    let root = git::repo_root(repo_dir)?;
    let mut stats = CloneStats::default();
    let mut promoted = Vec::new();
    for rel in paths {
        validate_rel(rel)?;
        if git::is_tracked(&root, rel)? {
            return Err(Error::TrackedPathRejected(rel.clone()));
        }
        clone_entry(worktree, &root, rel, &Ignore::default(), &mut stats)?;
        promoted.push(rel.clone());
    }
    Ok(PromoteReport { promoted, stats })
}

pub fn remove(repo_dir: &Path, worktree: &Path, force: bool) -> Result<()> {
    let root = git::repo_root(repo_dir)?;
    git::worktree_remove(&root, worktree, force)
}

pub fn list(repo_dir: &Path) -> Result<Vec<git::Worktree>> {
    let root = git::repo_root(repo_dir)?;
    git::worktree_list(&root)
}
