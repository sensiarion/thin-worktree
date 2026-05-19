use std::fs;
use std::path::Path;

use crate::error::{Error, Result};
use crate::ignore::Ignore;

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct CloneStats {
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    /// Paths skipped due to `.workdirignore`.
    pub excluded: u64,
    /// Logical bytes cloned (physical disk use is ~0 until written, thanks to COW).
    pub bytes: u64,
}

const PROBE_SRC: &str = ".thin-worktree-reflink-probe.src";
const PROBE_DST: &str = ".thin-worktree-reflink-probe.dst";

/// Verify the target filesystem supports reflink BEFORE cloning anything.
/// COW-only: a failure here is a hard error, never a silent full-copy fallback.
pub fn probe_reflink(dir: &Path) -> Result<()> {
    let src = dir.join(PROBE_SRC);
    let dst = dir.join(PROBE_DST);
    let _ = fs::remove_file(&src);
    let _ = fs::remove_file(&dst);
    fs::write(&src, b"thin-worktree probe")?;
    let result = reflink_copy::reflink(&src, &dst);
    let _ = fs::remove_file(&src);
    let _ = fs::remove_file(&dst);
    result.map_err(|source| Error::ReflinkUnsupported {
        path: dir.to_path_buf(),
        source,
    })
}

fn remove_any(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn reflink_file(src: &Path, dst: &Path, stats: &mut CloneStats) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.symlink_metadata().is_ok() {
        remove_any(dst)?;
    }
    reflink_copy::reflink(src, dst).map_err(|source| Error::Reflink {
        path: src.to_path_buf(),
        source,
    })?;
    // One stat for both size and mode (src is a regular file here —
    // symlinks go through clone_symlink).
    let meta = fs::symlink_metadata(src)?;
    fs::set_permissions(dst, meta.permissions())?;
    stats.files += 1;
    stats.bytes += meta.len();
    Ok(())
}

fn clone_symlink(src: &Path, dst: &Path, stats: &mut CloneStats) -> Result<()> {
    let target = fs::read_link(src)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.symlink_metadata().is_ok() {
        remove_any(dst)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, dst)?;
    #[cfg(windows)]
    {
        let resolved = src.parent().map_or_else(|| target.clone(), |p| p.join(&target));
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(&target, dst)?;
        } else {
            std::os::windows::fs::symlink_file(&target, dst)?;
        }
    }
    #[cfg(not(any(unix, windows)))]
    return Err(Error::InvalidPath(format!(
        "symlinks unsupported on this platform: {}",
        src.display()
    )));
    stats.symlinks += 1;
    Ok(())
}

fn clone_tree(
    src: &Path,
    dst: &Path,
    rel: &str,
    ignore: &Ignore,
    stats: &mut CloneStats,
) -> Result<()> {
    fs::create_dir_all(dst)?;
    stats.dirs += 1;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let child_rel = format!("{rel}/{}", name.to_string_lossy());
        let is_dir = file_type.is_dir() && !file_type.is_symlink();
        if ignore.is_excluded(&child_rel, is_dir) {
            stats.excluded += 1;
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if file_type.is_symlink() {
            clone_symlink(&from, &to, stats)?;
        } else if file_type.is_dir() {
            clone_tree(&from, &to, &child_rel, ignore, stats)?;
        } else {
            reflink_file(&from, &to, stats)?;
        }
    }
    Ok(())
}

/// COW-clone one repo-relative entry from `src_root` into `dst_root`.
/// Files/dirs are reflinked; symlinks are recreated as symlinks. Used for
/// both worktree creation and `promote` (just swap the roots).
pub fn clone_entry(
    src_root: &Path,
    dst_root: &Path,
    rel: &str,
    ignore: &Ignore,
    stats: &mut CloneStats,
) -> Result<()> {
    let native = crate::git::rel_to_native(rel);
    let src = src_root.join(&native);
    let dst = dst_root.join(&native);
    let meta = src
        .symlink_metadata()
        .map_err(|_| Error::PathNotFound(rel.to_string()))?;
    let is_dir = meta.is_dir() && !meta.file_type().is_symlink();
    if ignore.is_excluded(rel, is_dir) {
        stats.excluded += 1;
        return Ok(());
    }
    if meta.file_type().is_symlink() {
        clone_symlink(&src, &dst, stats)
    } else if meta.is_dir() {
        clone_tree(&src, &dst, rel, ignore, stats)
    } else {
        reflink_file(&src, &dst, stats)
    }
}
