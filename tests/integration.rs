use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use thin_worktree::error::Error;
use thin_worktree::worktree;

struct Fixture {
    _repo_tmp: TempDir,
    _wt_tmp: TempDir,
    repo: PathBuf,
    worktree_path: PathBuf,
}

impl Fixture {
    fn create_default(&self) -> worktree::CreateReport {
        worktree::create(&self.repo, "feature", None, Some(&self.worktree_path))
            .expect("create worktree")
    }
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?} failed");
}

/// A repo with one committed tracked file, plus gitignored `.env` and
/// `node_modules/pkg/index.js` that a fresh worktree would NOT contain.
fn setup() -> Fixture {
    let repo_tmp = TempDir::new().expect("repo tmp");
    let wt_tmp = TempDir::new().expect("worktree tmp");
    let repo = repo_tmp.path().to_path_buf();

    git(&repo, &["-c", "init.defaultBranch=main", "init"]);
    git(&repo, &["config", "user.email", "t@t.t"]);
    git(&repo, &["config", "user.name", "t"]);

    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    fs::write(repo.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
    git(&repo, &["add", "tracked.txt", ".gitignore"]);
    git(&repo, &["commit", "-m", "init"]);

    fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
    fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
    fs::write(repo.join("node_modules/pkg/index.js"), "module.exports={}\n").unwrap();

    let worktree_path = wt_tmp.path().join("wt");
    Fixture {
        _repo_tmp: repo_tmp,
        _wt_tmp: wt_tmp,
        repo,
        worktree_path,
    }
}

mod create {
    use super::*;

    #[test]
    fn clones_gitignored_files_into_new_worktree() {
        let fx = setup();

        fx.create_default();

        assert_eq!(
            fs::read_to_string(fx.worktree_path.join(".env")).unwrap(),
            "SECRET=1\n",
            "gitignored .env should be COW-cloned into the worktree"
        );
    }

    #[test]
    fn clones_nested_gitignored_dir() {
        let fx = setup();

        fx.create_default();

        assert!(
            fx.worktree_path.join("node_modules/pkg/index.js").is_file(),
            "ignored node_modules tree should be cloned"
        );
    }

    #[test]
    fn keeps_tracked_files_from_git_checkout() {
        let fx = setup();

        fx.create_default();

        assert_eq!(
            fs::read_to_string(fx.worktree_path.join("tracked.txt")).unwrap(),
            "tracked\n"
        );
    }

    #[test]
    fn does_not_copy_dot_git_directory() {
        let fx = setup();

        fx.create_default();

        // git worktrees use a `.git` FILE pointer, never a copied objects dir.
        assert!(
            fx.worktree_path.join(".git").is_file(),
            ".git must be the git-managed pointer file, not a cloned dir"
        );
    }

    #[test]
    fn returns_error_when_not_a_git_repo() {
        let tmp = TempDir::new().unwrap();

        let err = worktree::create(tmp.path(), "x", None, None).unwrap_err();

        assert!(matches!(err, Error::NotAGitRepo(_)), "got {err:?}");
    }

    #[test]
    fn second_create_same_path_is_idempotent() {
        let fx = setup();
        fx.create_default();

        let again = worktree::create(&fx.repo, "feature", None, Some(&fx.worktree_path));

        assert!(again.is_ok(), "re-create must not error: {again:?}");
        assert!(fx.worktree_path.join(".env").is_file());
    }

    #[test]
    fn create_on_top_of_raw_worktree_just_populates() {
        let fx = setup();
        let wt = fx.worktree_path.to_str().unwrap();
        git(&fx.repo, &["worktree", "add", "-b", "feature", wt]);

        // No -b retry, no "already exists" error — just COW-fills it.
        fx.create_default();

        assert!(fx.worktree_path.join(".env").is_file());
    }

    #[test]
    fn worktree_inside_repo_does_not_recurse() {
        let fx = setup();
        // Claude Code style: .claude/worktrees/<slug> inside the main tree.
        let inside = fx.repo.join(".claude/worktrees/wt");

        worktree::create(&fx.repo, "feature", None, Some(&inside)).unwrap();

        assert!(inside.join(".env").is_file(), "non-git files cloned");
        assert!(
            !inside.join(".claude/worktrees/wt").exists(),
            "must not clone the worktree into itself"
        );
    }
}

mod cow_isolation {
    use super::*;

    #[test]
    fn editing_worktree_clone_does_not_touch_main_tree() {
        let fx = setup();
        fx.create_default();

        fs::write(fx.worktree_path.join(".env"), "SECRET=changed\n").unwrap();

        assert_eq!(
            fs::read_to_string(fx.repo.join(".env")).unwrap(),
            "SECRET=1\n",
            "COW clone must be independent — main tree .env unchanged"
        );
    }
}

mod status {
    use super::*;

    #[test]
    fn reports_modified_non_git_file() {
        let fx = setup();
        fx.create_default();
        fs::write(fx.worktree_path.join(".env"), "SECRET=changed-bigger\n").unwrap();

        let report = worktree::status(&fx.repo, &fx.worktree_path).unwrap();

        assert!(
            report.modified.iter().any(|p| p == ".env"),
            "expected .env in modified, got {report:?}"
        );
    }
}

mod promote {
    use super::*;

    #[test]
    fn copies_changed_non_git_file_back_to_main() {
        let fx = setup();
        fx.create_default();
        fs::write(fx.worktree_path.join(".env"), "SECRET=promoted\n").unwrap();

        worktree::promote(&fx.repo, &fx.worktree_path, &[".env".to_string()]).unwrap();

        assert_eq!(
            fs::read_to_string(fx.repo.join(".env")).unwrap(),
            "SECRET=promoted\n"
        );
    }

    #[test]
    fn rejects_git_tracked_path() {
        let fx = setup();
        fx.create_default();

        let err = worktree::promote(&fx.repo, &fx.worktree_path, &["tracked.txt".to_string()])
            .unwrap_err();

        assert!(matches!(err, Error::TrackedPathRejected(_)), "got {err:?}");
    }

    #[test]
    fn rejects_path_traversal() {
        let fx = setup();
        fx.create_default();

        let err = worktree::promote(&fx.repo, &fx.worktree_path, &["../escape".to_string()])
            .unwrap_err();

        assert!(matches!(err, Error::InvalidPath(_)), "got {err:?}");
    }
}

mod populate {
    use super::*;

    #[test]
    fn cow_populates_a_worktree_created_by_raw_git() {
        let fx = setup();
        let wt = fx.worktree_path.to_str().unwrap();
        git(&fx.repo, &["worktree", "add", "-b", "feature", wt]);

        worktree::populate(&fx.repo, &fx.worktree_path).expect("populate");

        assert_eq!(
            fs::read_to_string(fx.worktree_path.join(".env")).unwrap(),
            "SECRET=1\n",
            "populate must COW non-git files into an externally-created worktree"
        );
    }

    #[test]
    fn populate_is_idempotent() {
        let fx = setup();
        let wt = fx.worktree_path.to_str().unwrap();
        git(&fx.repo, &["worktree", "add", "-b", "feature", wt]);

        worktree::populate(&fx.repo, &fx.worktree_path).unwrap();
        let second = worktree::populate(&fx.repo, &fx.worktree_path);

        assert!(second.is_ok(), "re-running populate must not error: {second:?}");
    }
}

mod linked_worktree {
    use super::*;
    use thin_worktree::git;

    fn canon(p: &Path) -> PathBuf {
        p.canonicalize().expect("path exists")
    }

    fn add_raw_worktree(fx: &Fixture) {
        let wt = fx.worktree_path.to_str().unwrap();
        git(&fx.repo, &["worktree", "add", "-b", "feature", wt]);
    }

    #[test]
    fn returns_none_in_main_tree_root() {
        let fx = setup();

        assert_eq!(git::linked_worktree(&fx.repo), None);
    }

    #[test]
    fn returns_none_in_main_tree_subdirectory() {
        // git prints --git-dir absolute and --git-common-dir relative from
        // here; a string comparison took this for a linked worktree.
        let fx = setup();
        let sub = fx.repo.join("src/deep");
        fs::create_dir_all(&sub).unwrap();

        assert_eq!(git::linked_worktree(&sub), None);
    }

    #[test]
    fn finds_main_tree_from_linked_worktree_root() {
        let fx = setup();
        add_raw_worktree(&fx);

        let linked = git::linked_worktree(&fx.worktree_path).expect("linked worktree");

        assert_eq!(canon(&linked.main), canon(&fx.repo));
    }

    #[test]
    fn reports_worktree_root_from_its_subdirectory() {
        let fx = setup();
        add_raw_worktree(&fx);
        let sub = fx.worktree_path.join("nested");
        fs::create_dir_all(&sub).unwrap();

        let linked = git::linked_worktree(&sub).expect("linked worktree");

        assert_eq!(canon(&linked.top), canon(&fx.worktree_path));
    }
}

mod workdirignore {
    use super::*;

    #[test]
    fn excludes_listed_dir_from_clone() {
        let fx = setup();
        fs::write(fx.repo.join(".workdirignore"), "node_modules/\n").unwrap();

        fx.create_default();

        assert!(
            !fx.worktree_path.join("node_modules").exists(),
            "node_modules should be skipped by .workdirignore"
        );
    }

    #[test]
    fn still_clones_non_excluded_files() {
        let fx = setup();
        fs::write(fx.repo.join(".workdirignore"), "node_modules/\n").unwrap();

        fx.create_default();

        assert!(
            fx.worktree_path.join(".env").is_file(),
            ".env must still be cloned when only node_modules is excluded"
        );
    }

    #[test]
    fn report_marks_workdirignore_applied() {
        let fx = setup();
        fs::write(fx.repo.join(".workdirignore"), "node_modules/\n").unwrap();

        let report = fx.create_default();

        assert!(report.populate.workdirignore_applied && report.populate.stats.excluded >= 1);
    }
}

mod venvs {
    use super::*;
    use thin_worktree::venv::VenvManager;

    #[test]
    fn stdlib_venv_is_flagged_non_relocatable() {
        let fx = setup();
        let status = Command::new("python3")
            .args(["-m", "venv", ".venv"])
            .current_dir(&fx.repo)
            .status()
            .expect("python3 runs");
        if !status.success() {
            eprintln!("skipping: python3 -m venv unavailable");
            return;
        }
        fs::write(fx.repo.join(".gitignore"), ".env\nnode_modules/\n.venv/\n").unwrap();

        let report = fx.create_default();

        let venv = report
            .populate
            .venvs
            .iter()
            .find(|v| v.path == ".venv")
            .expect("cloned .venv detected");
        assert!(
            matches!(venv.manager, VenvManager::Stdlib) && venv.warning.is_some(),
            "stdlib venv must carry a non-relocatable warning, got {venv:?}"
        );
    }
}

mod remove {
    use super::*;

    #[test]
    fn removed_worktree_drops_out_of_list() {
        let fx = setup();
        fx.create_default();

        worktree::remove(&fx.repo, &fx.worktree_path, true).unwrap();

        let listed = worktree::list(&fx.repo).unwrap();
        assert!(
            !listed.iter().any(|w| w.path == fx.worktree_path),
            "removed worktree still listed: {listed:?}"
        );
    }
}
