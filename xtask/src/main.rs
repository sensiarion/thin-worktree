//! Dev tasks. Currently: `cargo xtask bump <version>`.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

fn root() -> Result<PathBuf> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("workspace root")?
        .to_path_buf())
}

/// Set the release version everywhere it is hand-duplicated, so the plugin's
/// pinned mcp-bin tag never drifts from the crate version (mcp-bin caches a
/// bare/`@latest` spec forever, so a stale tag would keep the old binary).
/// The MCP handshake version is NOT here — it derives from CARGO_PKG_VERSION
/// at build time, so the Cargo.toml bump covers it automatically.
fn bump(new: &str) -> Result<()> {
    let root = root()?;
    let cargo = std::fs::read_to_string(root.join("Cargo.toml"))?;
    let old = cargo
        .split("name = \"thin-worktree\"\nversion = \"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .context("package version not found in Cargo.toml")?
        .to_string();
    if old == new {
        println!("already {new}");
        return Ok(());
    }

    struct Replacement {
        rel: &'static str,
        from: String,
        to: String,
        required: bool,
    }
    let r = |rel, from, to, required| Replacement { rel, from, to, required };
    let plan = [
        r(
            "Cargo.toml",
            format!("name = \"thin-worktree\"\nversion = \"{old}\""),
            format!("name = \"thin-worktree\"\nversion = \"{new}\""),
            true,
        ),
        r(
            ".claude-plugin/plugin.json",
            format!("\"version\": \"{old}\""),
            format!("\"version\": \"{new}\""),
            true,
        ),
        r(
            ".claude-plugin/plugin.json",
            format!("sensiarion/thin-worktree@v{old}"),
            format!("sensiarion/thin-worktree@v{new}"),
            true,
        ),
        // Versioned binary path the plugin hooks invoke (mcp-bin cache
        // layout: ~/.mcp-bin/<owner>-<repo>/<tag>/<binary>). Must track the
        // crate version or the hooks would run a stale binary.
        r(
            ".claude-plugin/plugin.json",
            format!("sensiarion-thin-worktree/v{old}/thin-worktree"),
            format!("sensiarion-thin-worktree/v{new}/thin-worktree"),
            true,
        ),
        r(
            ".mcp.json",
            format!("sensiarion/thin-worktree@v{old}"),
            format!("sensiarion/thin-worktree@v{new}"),
            false,
        ),
    ];

    // Validate every required pattern and apply all edits IN MEMORY before
    // touching disk. Edits accumulate per file (several plan entries target
    // the same plugin.json), then each file is written exactly once — both
    // atomic (a missing required pattern aborts with no writes) and correct
    // (no read-modify-write clobber between same-file edits).
    let mut buffers: Vec<(PathBuf, String)> = Vec::new();
    for step in &plan {
        let p = root.join(step.rel);
        let idx = match buffers.iter().position(|(bp, _)| bp == &p) {
            Some(i) => Some(i),
            None => match std::fs::read_to_string(&p) {
                Ok(c) => {
                    buffers.push((p.clone(), c));
                    Some(buffers.len() - 1)
                }
                Err(_) if !step.required => None,
                Err(e) => return Err(e).context(format!("missing {}", step.rel)),
            },
        };
        let Some(idx) = idx else { continue };
        if !buffers[idx].1.contains(&step.from) {
            if step.required {
                bail!("pattern not found in {}: {}", step.rel, step.from);
            }
            continue;
        }
        buffers[idx].1 = buffers[idx].1.replace(&step.from, &step.to);
    }
    for (path, content) in buffers {
        std::fs::write(&path, content).with_context(|| path.display().to_string())?;
    }

    println!(
        "bumped {old} -> {new} (Cargo.toml + plugin.json version + pinned \
         mcp-bin tag + versioned hook binary path; MCP handshake follows \
         CARGO_PKG_VERSION).\nnext: CHANGELOG.md entry, `cargo build` \
         (lock), commit, `git tag -a v{new} -m v{new}`, push --follow-tags"
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bump") => {
            let v = args.get(1).context("usage: cargo xtask bump <version>")?;
            bump(v)
        }
        other => bail!("unknown task {other:?}; available: bump <version>"),
    }
}
