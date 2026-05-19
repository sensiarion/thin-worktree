use std::fs;
use std::path::Path;

use crate::git::Entry;

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VenvManager {
    /// `uv venv --relocatable`: scaffolding is path-independent.
    UvRelocatable,
    /// `uv venv` (default): `uv run` / `python -m` work, but `activate`
    /// and console scripts keep the original path.
    Uv,
    /// stdlib `python -m venv` / virtualenv / poetry in-project: not
    /// relocatable, `activate` + console scripts keep the original path.
    Stdlib,
}

#[derive(Debug, serde::Serialize)]
pub struct VenvInfo {
    /// Worktree-relative path of the venv root.
    pub path: String,
    pub manager: VenvManager,
    pub relocatable: bool,
    /// Set when the cloned venv has a stale absolute path baked in.
    pub warning: Option<String>,
}

fn cfg_has(cfg: &str, key: &str, value: &str) -> bool {
    cfg.lines().any(|line| {
        let mut parts = line.splitn(2, '=');
        let k = parts.next().map(str::trim).unwrap_or_default();
        let v = parts.next().map(str::trim).unwrap_or_default();
        k == key && v.eq_ignore_ascii_case(value)
    })
}

fn cfg_has_key(cfg: &str, key: &str) -> bool {
    cfg.lines()
        .any(|line| line.split('=').next().map(str::trim) == Some(key))
}

const UV_WARN: &str = "uv venv: site-packages (incl. heavy deps like torch) \
are reflinked and import fine, but `activate` and `bin/` console scripts \
still point at the ORIGINAL path. Works as-is via `uv run` / \
`<venv>/bin/python -m <tool>`. For a clean fix, ASK THE USER FIRST, then in \
the worktree: `uv venv --relocatable .venv && uv sync` (caches reused, no \
full re-download).";

const STDLIB_WARN: &str = "venv is not relocatable: site-packages are \
reflinked and `<venv>/bin/python -m pip` works, but `activate`, `pip`, and \
console scripts still point at the ORIGINAL path. Works as-is via \
`<venv>/bin/python -m <tool>`. For a clean fix, ASK THE USER FIRST, then add \
`.venv/` to `.workdirignore` and recreate in the worktree (uv \
`uv venv --relocatable && uv sync`, or `python3 -m venv` + pip, or \
`poetry install`); package caches are reused.";

fn classify(venv_dir: &Path, rel: &str) -> VenvInfo {
    let cfg = fs::read_to_string(venv_dir.join("pyvenv.cfg")).unwrap_or_default();
    let is_uv = cfg_has_key(&cfg, "uv");
    let relocatable = cfg_has(&cfg, "relocatable", "true");

    let (manager, warning) = if relocatable {
        (VenvManager::UvRelocatable, None)
    } else if is_uv {
        (VenvManager::Uv, Some(UV_WARN.to_string()))
    } else {
        (VenvManager::Stdlib, Some(STDLIB_WARN.to_string()))
    };

    VenvInfo {
        path: rel.to_string(),
        manager,
        relocatable,
        warning,
    }
}

/// Find Python virtualenvs among the cloned non-git entries (a venv root has
/// a `pyvenv.cfg`) and classify their relocatability so the agent is warned
/// when scaffolding paths went stale. Cheap: only probes cloned dir entries.
pub fn scan(worktree: &Path, entries: &[Entry]) -> Vec<VenvInfo> {
    let mut venvs = Vec::new();
    for entry in entries {
        if !entry.is_dir {
            continue;
        }
        let native: std::path::PathBuf = entry.rel.split('/').collect();
        let dir = worktree.join(&native);
        if dir.join("pyvenv.cfg").is_file() {
            venvs.push(classify(&dir, &entry.rel));
        }
    }
    venvs
}
