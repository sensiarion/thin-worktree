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

/// Value of `key = <value>` in a `pyvenv.cfg`, trimmed; `None` if absent.
fn cfg_get<'a>(cfg: &'a str, key: &str) -> Option<&'a str> {
    cfg.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

const UV_WARN: &str = "uv venv: site-packages (incl. torch) import fine; \
activate/console-scripts hold old path. Use `uv run`/`<venv>/bin/python -m X` \
as-is. Clean fix (ASK USER FIRST): `uv venv --relocatable .venv && uv sync`.";

const STDLIB_WARN: &str = "venv not relocatable: site-packages import fine \
via `<venv>/bin/python -m X`; activate/pip/scripts hold old path. Clean fix \
(ASK USER FIRST): add `.venv/` to .workdirignore + recreate (uv \
`uv venv --relocatable && uv sync` / `python3 -m venv`+pip / `poetry \
install`); caches reused.";

fn classify(venv_dir: &Path, rel: &str) -> VenvInfo {
    let cfg = fs::read_to_string(venv_dir.join("pyvenv.cfg")).unwrap_or_default();
    let is_uv = cfg_get(&cfg, "uv").is_some();
    let relocatable = cfg_get(&cfg, "relocatable")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));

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
        let dir = worktree.join(crate::git::rel_to_native(&entry.rel));
        if dir.join("pyvenv.cfg").is_file() {
            venvs.push(classify(&dir, &entry.rel));
        }
    }
    venvs
}
