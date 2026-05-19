use std::fs;
use std::path::Path;

pub const FILE_NAME: &str = ".workdirignore";

/// One `.workdirignore` line, gitignore/.dockerignore style.
#[derive(Debug, Clone)]
struct Pattern {
    glob: String,
    negated: bool,
    dir_only: bool,
    anchored: bool,
}

/// Ordered exclusion rules read from a repo-root `.workdirignore`.
/// Syntax (subset of .dockerignore / .gitignore): `#` comments, blank lines,
/// `!` negation (re-include), leading `/` or any internal `/` anchors to the
/// repo root, trailing `/` matches directories only, `*` (not `/`), `**`
/// (any, incl `/`), `?` (one, not `/`). Last matching rule wins.
#[derive(Debug, Clone, Default)]
pub struct Ignore {
    patterns: Vec<Pattern>,
}

fn wildcard(p: &[u8], t: &[u8]) -> bool {
    if p.is_empty() {
        return t.is_empty();
    }
    match p[0] {
        b'*' if p.len() >= 2 && p[1] == b'*' => {
            // `**` matches anything, including `/`.
            if p.len() >= 3 && p[2] == b'/' && wildcard(&p[3..], t) {
                return true; // `**/` may match zero leading dirs
            }
            for i in 0..=t.len() {
                if wildcard(&p[2..], &t[i..]) {
                    return true;
                }
            }
            false
        }
        b'*' => {
            for i in 0..=t.len() {
                if wildcard(&p[1..], &t[i..]) {
                    return true;
                }
                if i < t.len() && t[i] == b'/' {
                    break;
                }
            }
            false
        }
        b'?' => !t.is_empty() && t[0] != b'/' && wildcard(&p[1..], &t[1..]),
        c => !t.is_empty() && t[0] == c && wildcard(&p[1..], &t[1..]),
    }
}

impl Pattern {
    fn parse(raw: &str) -> Option<Pattern> {
        // gitignore/.dockerignore: trailing whitespace is not significant
        // (escaped `\ ` is unsupported — rare, and not worth the complexity).
        let line = raw.trim_end();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (negated, rest) = line
            .strip_prefix('!')
            .map_or((false, line), |r| (true, r));
        let (dir_only, rest) = rest
            .strip_suffix('/')
            .map_or((false, rest), |r| (true, r));
        let anchored = rest.starts_with('/') || rest.trim_end_matches('/').contains('/');
        let glob = rest.trim_start_matches('/').to_string();
        if glob.is_empty() {
            return None;
        }
        Some(Pattern {
            glob,
            negated,
            dir_only,
            anchored,
        })
    }

    fn matches(&self, rel: &str, is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        let g = self.glob.as_bytes();
        if self.anchored {
            wildcard(g, rel.as_bytes())
        } else {
            // Unanchored: match at any path depth (each segment boundary).
            std::iter::once(rel)
                .chain(rel.match_indices('/').map(|(i, _)| &rel[i + 1..]))
                .any(|seg| wildcard(g, seg.as_bytes()))
        }
    }
}

impl Ignore {
    /// Read `<root>/.workdirignore`. Missing file → empty (excludes nothing).
    pub fn load(root: &Path) -> Ignore {
        let Ok(text) = fs::read_to_string(root.join(FILE_NAME)) else {
            return Ignore::default();
        };
        Ignore {
            patterns: text.lines().filter_map(Pattern::parse).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// Repo-relative POSIX `rel` excluded from cloning? Last match wins so a
    /// later `!rule` can re-include something an earlier rule excluded.
    pub fn is_excluded(&self, rel: &str, is_dir: bool) -> bool {
        let mut excluded = false;
        for p in &self.patterns {
            if p.matches(rel, is_dir) {
                excluded = !p.negated;
            }
        }
        excluded
    }
}

#[cfg(test)]
mod tests {
    use super::Ignore;

    fn ign(lines: &str) -> Ignore {
        Ignore {
            patterns: lines.lines().filter_map(super::Pattern::parse).collect(),
        }
    }

    mod is_excluded {
        use super::*;

        #[test]
        fn trailing_slash_matches_dir_not_file() {
            let i = ign(".venv/");
            assert!(i.is_excluded(".venv", true));
        }

        #[test]
        fn trailing_slash_rule_skips_same_named_file() {
            let i = ign(".venv/");
            assert!(!i.is_excluded(".venv", false));
        }

        #[test]
        fn unanchored_name_matches_at_any_depth() {
            let i = ign(".cache");
            assert!(i.is_excluded("node_modules/.cache", true));
        }

        #[test]
        fn anchored_root_pattern_does_not_match_nested() {
            let i = ign("/build");
            assert!(!i.is_excluded("src/build", true));
        }

        #[test]
        fn star_does_not_cross_slash() {
            let i = ign("*.log");
            assert!(i.is_excluded("a/b/c.log", false));
        }

        #[test]
        fn double_star_crosses_slash() {
            let i = ign("logs/**/tmp");
            assert!(i.is_excluded("logs/a/b/tmp", true));
        }

        #[test]
        fn negation_reincludes_after_broader_rule() {
            let i = ign("*.env\n!keep.env");
            assert!(!i.is_excluded("keep.env", false));
        }

        #[test]
        fn comment_and_blank_lines_are_ignored() {
            let i = ign("# comment\n\n.venv/");
            assert!(i.is_excluded(".venv", true));
        }
    }
}
