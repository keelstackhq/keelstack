//! Whose Vite+ archives a run may read and write (spec §6.1): one repository, and in it the
//! run's own ref, then the refs it falls back to.

use sha2::{Digest, Sha256};

/// Key segment for a run without `GITHUB_REPOSITORY` or `GITHUB_REF`. [`segment`] always ends
/// in a hash, so no repository or ref can produce it.
const LOCAL: &str = "local";

/// Longest readable part of a segment.
const MAX_READABLE: usize = 40;

/// `raw` as one key segment: at most 40 readable characters (others than `[A-Za-z0-9._-]`
/// become `_`), `-`, and 32 hex characters of the SHA-256 of all of `raw`. The readable part is
/// lossy; the hash keeps two different values apart, also on case-insensitive file systems.
fn segment(raw: &str) -> String {
    let readable: String = raw
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '.' | '_' | '-' => c,
            _ => '_',
        })
        .take(MAX_READABLE)
        .collect();
    let hash: String = Sha256::digest(raw.as_bytes())[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{readable}-{hash}")
}

/// The repository and refs of a run, as key segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    repo: String,
    /// The only ref `vp save` writes.
    own: String,
    /// Refs `vp restore` tries after `own`, in order.
    fallbacks: Vec<String>,
}

impl Scope {
    /// `repo` is `owner/name`; `own` and `fallbacks` are full refs (`refs/heads/main`). A
    /// missing `repo` or `own` is the fixed segment `local`; a repeated ref is dropped.
    pub fn new(repo: Option<&str>, own: Option<&str>, fallbacks: &[String]) -> Self {
        let or_local = |v: Option<&str>| v.map_or_else(|| LOCAL.to_string(), segment);
        let own = or_local(own);
        let mut rest: Vec<String> = Vec::new();
        for f in fallbacks.iter().map(|f| segment(f)) {
            if f != own && !rest.contains(&f) {
                rest.push(f);
            }
        }
        Self {
            repo: or_local(repo),
            own,
            fallbacks: rest,
        }
    }

    /// The scope of this GitHub Actions job: `GITHUB_REPOSITORY` and `GITHUB_REF`, falling back
    /// to `GITHUB_BASE_REF` (pull requests), then to the default branch named by the event
    /// payload. Empty variables count as unset; an unreadable payload only costs that fallback.
    pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let var = |k: &str| lookup(k).filter(|v| !v.is_empty());
        let default_branch = var("GITHUB_EVENT_PATH")
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
            .and_then(|e| {
                Some(
                    e.pointer("/repository/default_branch")?
                        .as_str()?
                        .to_owned(),
                )
            })
            .filter(|b| !b.is_empty());
        let fallbacks: Vec<String> = [var("GITHUB_BASE_REF"), default_branch]
            .into_iter()
            .flatten()
            .map(|b| format!("refs/heads/{b}"))
            .collect();
        Self::new(
            var("GITHUB_REPOSITORY").as_deref(),
            var("GITHUB_REF").as_deref(),
            &fallbacks,
        )
    }

    fn prefix_of(&self, prefix: &str, cache_version: &str, r: &str, os_arch: &str) -> String {
        format!("{prefix}vp2/{cache_version}/{}/{r}/{os_arch}/", self.repo)
    }

    /// `{prefix}vp2/{cache_version}/{repo}/{ref}/{os_arch}/` of the run's own ref. `vp2` is the
    /// layout version: archives under `vp/` had no repository or ref and are never read.
    pub fn own_prefix(&self, prefix: &str, cache_version: &str, os_arch: &str) -> String {
        self.prefix_of(prefix, cache_version, &self.own, os_arch)
    }

    /// The prefixes restore looks under, in order: the own ref first.
    pub fn restore_prefixes(
        &self,
        prefix: &str,
        cache_version: &str,
        os_arch: &str,
    ) -> Vec<String> {
        std::iter::once(&self.own)
            .chain(&self.fallbacks)
            .map(|r| self.prefix_of(prefix, cache_version, r, os_arch))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::valid_segment;

    #[test]
    fn segments_are_valid_and_never_collide() {
        let long = "x".repeat(300);
        let raws = [
            "refs/heads/a/b".to_string(),
            "refs/heads/a_b".into(),
            "refs/heads/a-b".into(),
            "refs/heads/A-b".into(),
            "refs_heads_a_b".into(),
            format!("refs/heads/{long}1"),
            format!("refs/heads/{long}2"),
            "refs/heads/é".into(),
            "refs/heads/ü".into(),
            "local".into(),
            LOCAL.to_uppercase(),
            "..".into(),
            ".".into(),
            String::new(),
            segment("refs/heads/a/b"),
        ];
        let mut seen = std::collections::HashSet::from([LOCAL.to_string()]);
        for raw in &raws {
            let s = segment(raw);
            assert!(valid_segment(&s), "{s}");
            assert!(s.len() <= MAX_READABLE + 33, "{s}");
            // Lowercased: must stay apart on a case-insensitive file system too.
            assert!(seen.insert(s.to_lowercase()), "{raw} collides: {s}");
        }
        // The key layout: a changed encoding needs a new layout version.
        assert_eq!(
            segment("refs/heads/main"),
            "refs_heads_main-f921bd05e68b03740c450e565e0e6173"
        );
    }

    fn env(vars: &[(&str, &str)]) -> Scope {
        Scope::from_env(|k| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn github_env_gives_own_then_base_then_default() {
        let d = tempfile::tempdir().unwrap();
        let event = d.path().join("event.json");
        std::fs::write(&event, r#"{"repository":{"default_branch":"main"}}"#).unwrap();
        let event = event.to_str().unwrap();
        let heads = |names: &[&str]| -> Vec<String> {
            names.iter().map(|n| format!("refs/heads/{n}")).collect()
        };
        let pr = |base: &str, event: &str| {
            env(&[
                ("GITHUB_REPOSITORY", "o/r"),
                ("GITHUB_REF", "refs/pull/7/merge"),
                ("GITHUB_BASE_REF", base),
                ("GITHUB_EVENT_PATH", event),
            ])
        };
        let want = |own: &str, rest: &[&str]| Scope::new(Some("o/r"), Some(own), &heads(rest));
        let own = "refs/pull/7/merge";
        assert_eq!(pr("release", event), want(own, &["release", "main"]));
        assert_eq!(pr("release", event).fallbacks.len(), 2);
        assert_eq!(pr("main", event), want(own, &["main"]));
        // No payload, or one that is not JSON: only the base ref.
        assert_eq!(pr("release", "/no/such/file"), want(own, &["release"]));
        std::fs::write(d.path().join("bad"), "{").unwrap();
        let bad = d.path().join("bad");
        assert_eq!(
            pr("release", bad.to_str().unwrap()),
            want(own, &["release"])
        );
        // A push to the default branch has nothing to fall back to.
        let push = env(&[
            ("GITHUB_REPOSITORY", "o/r"),
            ("GITHUB_REF", "refs/heads/main"),
            ("GITHUB_BASE_REF", ""),
            ("GITHUB_EVENT_PATH", event),
        ]);
        assert_eq!(push, want("refs/heads/main", &[]));
        assert_eq!(push.restore_prefixes("cache/", "v1", "linux-x64").len(), 1);
    }

    #[test]
    fn outside_github_the_scope_is_local() {
        for s in [
            env(&[]),
            env(&[("GITHUB_REPOSITORY", ""), ("GITHUB_REF", "")]),
        ] {
            assert_eq!(
                s.restore_prefixes("cache/", "v1", "linux-x64"),
                ["cache/vp2/v1/local/local/linux-x64/"]
            );
            assert_eq!(
                s.own_prefix("cache/", "v1", "linux-x64"),
                "cache/vp2/v1/local/local/linux-x64/"
            );
        }
    }
}
