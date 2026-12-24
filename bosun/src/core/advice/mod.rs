//! Agent advice (`docs/superpowers/specs/2026-12-24-agent-advice-design.md`): the rule model,
//! use case selection, validation and the generated documents. The files are read by
//! `cli::advice`.

pub mod check;
mod render;
pub mod sources;
#[cfg(test)]
mod tests;
mod validate;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::glob::{self, Glob};

pub use render::{render_index_md, render_json, render_show, render_topic_md};
pub use validate::validate;

/// A situation that rules apply to (`advice/usecases.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UseCase {
    pub id: String,
    pub when: String,
    #[serde(default)]
    pub pieces: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub always: bool,
}

/// An entry of `advice/<topic>/sources.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub feed: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub checked: String,
    #[serde(default)]
    pub hash: String,
    /// The folder it was read from.
    #[serde(default)]
    pub topic: String,
}

/// An entry of `advice/<topic>/rules/*.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub applies: Vec<String>,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub reviewed: String,
    #[serde(default)]
    pub stacks: Vec<String>,
    #[serde(default = "active")]
    pub status: String,
    pub check: Check,
    /// The folder it was read from.
    #[serde(default)]
    pub topic: String,
}

fn active() -> String {
    "active".into()
}

impl Rule {
    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
}

/// How a rule is verified. Missing fields parse as empty so `validate` can name them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Check {
    Review,
    Lint {
        #[serde(default)]
        tool: String,
        #[serde(default)]
        name: String,
    },
    Config {
        #[serde(default)]
        file: String,
        /// Matched files that also match one of these are dropped.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        equals: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<serde_json::Number>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exists: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        absent: Option<String>,
        #[serde(default)]
        required: bool,
    },
    Budget {
        #[serde(default)]
        metric: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<serde_json::Number>,
        #[serde(default)]
        unit: String,
    },
    Evidence {
        #[serde(default)]
        what: String,
    },
}

impl Check {
    pub fn kind(&self) -> &'static str {
        match self {
            Check::Review => "review",
            Check::Lint { .. } => "lint",
            Check::Config { .. } => "config",
            Check::Budget { .. } => "budget",
            Check::Evidence { .. } => "evidence",
        }
    }
}

/// Everything `dist/advice.json` holds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Index {
    /// Empty only while the hash over the rest is computed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Topic order is the precedence order.
    pub topics: Vec<String>,
    pub usecases: Vec<UseCase>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// `short.md` of each topic that has a folder; only `build` needs it.
    #[serde(skip)]
    pub short: BTreeMap<String, String>,
}

/// The texts of one topic folder.
#[derive(Debug, Clone, Default)]
pub struct TopicFiles {
    pub topic: String,
    pub sources: String,
    /// `(file name, text)` of every `rules/*.toml`.
    pub rules: Vec<(String, String)>,
    pub short: String,
}

fn parse<T: serde::de::DeserializeOwned>(file: &str, text: &str) -> Result<T, String> {
    toml::from_str(text).map_err(|e| format!("{file}: {e}"))
}

impl Index {
    /// An index with the topics and use cases of `usecases.toml`.
    pub fn new(usecases_toml: &str) -> Result<Index, String> {
        #[derive(Deserialize)]
        struct Shared {
            #[serde(default)]
            topics: Vec<String>,
            #[serde(default)]
            usecase: Vec<UseCase>,
        }
        let shared: Shared = parse("usecases.toml", usecases_toml)?;
        Ok(Index {
            topics: shared.topics,
            usecases: shared.usecase,
            ..Index::default()
        })
    }

    /// Add one topic folder; call in the order of `topics`.
    pub fn add_topic(&mut self, mut files: TopicFiles) -> Result<(), String> {
        #[derive(Deserialize)]
        struct Sources {
            #[serde(default)]
            source: Vec<Source>,
        }
        #[derive(Deserialize)]
        struct Rules {
            #[serde(default)]
            rule: Vec<Rule>,
        }
        let topic = files.topic;
        let sources: Sources = parse(&format!("{topic}/sources.toml"), &files.sources)?;
        self.sources
            .extend(sources.source.into_iter().map(|s| Source {
                topic: topic.clone(),
                ..s
            }));
        files.rules.sort();
        for (name, text) in files.rules {
            let file = format!("{topic}/rules/{name}");
            let rules: Rules = parse(&file, &text)?;
            stray_exclude(&file, &parse(&file, &text)?)?;
            self.rules.extend(rules.rule.into_iter().map(|r| Rule {
                topic: topic.clone(),
                ..r
            }));
        }
        self.short.insert(topic, files.short);
        Ok(())
    }

    /// Set `version`: newest `reviewed` date of the active rules, then 8 hex of the content hash.
    pub fn stamp(&mut self) {
        self.version.clear();
        let json = render_json(self);
        let digest = ring::digest::digest(&ring::digest::SHA256, json.as_bytes());
        let hash: String = digest.as_ref()[..4]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let date = self
            .rules
            .iter()
            .filter(|r| r.is_active())
            .map(|r| r.reviewed.as_str())
            .max()
            .unwrap_or("0000-00-00");
        self.version = format!("{date}.{hash}");
    }

    /// Use cases with the `always` ones first, else in file order.
    fn ordered_usecases(&self) -> impl Iterator<Item = &UseCase> {
        let always = self.usecases.iter().filter(|u| u.always);
        always.chain(self.usecases.iter().filter(|u| !u.always))
    }
}

/// The other check kinds would drop an `exclude` silently.
fn stray_exclude(file: &str, raw: &toml::Value) -> Result<(), String> {
    for r in raw
        .get("rule")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
    {
        let Some(check) = r.get("check") else {
            continue;
        };
        if check.get("exclude").is_some()
            && check.get("kind").and_then(|k| k.as_str()) != Some("config")
        {
            let id = r.get("id").and_then(|i| i.as_str()).unwrap_or("?");
            return Err(format!(
                "{file}: rule {id}: exclude is only for a config check"
            ));
        }
    }
    Ok(())
}

/// The index compiled into this binary.
pub fn embedded() -> Result<Index, String> {
    serde_json::from_str(include_str!("../advice.json")).map_err(|e| e.to_string())
}

/// `.bosun/advice.toml` of a repo.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepoConfig {
    /// Use case id -> globs, added to the use case's default paths.
    #[serde(rename = "use")]
    pub uses: BTreeMap<String, Vec<String>>,
    /// Metric -> max.
    pub budget: BTreeMap<String, serde_json::Number>,
    #[serde(rename = "waiver")]
    pub waivers: Vec<Waiver>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Waiver {
    pub rule: String,
    pub reason: String,
    pub expires: String,
    pub paths: Vec<String>,
}

/// Parse `.bosun/advice.toml`; a bad `[use]` glob is an error.
pub fn parse_repo_config(text: &str) -> Result<RepoConfig, String> {
    let cfg: RepoConfig = toml::from_str(text).map_err(|e| e.to_string())?;
    for globs in cfg.uses.values() {
        glob::parse_all(globs)?;
    }
    Ok(cfg)
}

fn any_match(globs: &[String], paths: &[String]) -> bool {
    globs
        .iter()
        .filter_map(|g| Glob::parse(g).ok())
        .any(|g| paths.iter().any(|p| g.matches(p)))
}

/// The use cases a repo has: `always`, a `[use]` entry, or a tracked file on a default path.
pub fn active_usecases(
    index: &Index,
    repo_cfg: &RepoConfig,
    tracked_files: &[String],
) -> Vec<String> {
    index
        .ordered_usecases()
        .filter(|u| {
            u.always || repo_cfg.uses.contains_key(&u.id) || any_match(&u.paths, tracked_files)
        })
        .map(|u| u.id.clone())
        .collect()
}

/// The use cases of these paths: `always`, or a path on its `[use]` or default globs.
pub fn selected_usecases(index: &Index, repo_cfg: &RepoConfig, paths: &[String]) -> Vec<String> {
    index
        .ordered_usecases()
        .filter(|u| {
            u.always
                || any_match(&u.paths, paths)
                || repo_cfg
                    .uses
                    .get(&u.id)
                    .is_some_and(|g| any_match(g, paths))
        })
        .map(|u| u.id.clone())
        .collect()
}

/// Active rules of these use cases, once each: by topic, then use case, then id.
pub fn rules_for<'a>(
    index: &'a Index,
    usecase_ids: &[String],
    topic: Option<&str>,
    must_only: bool,
) -> Vec<&'a Rule> {
    let order: Vec<&str> = index
        .ordered_usecases()
        .map(|u| u.id.as_str())
        .filter(|id| usecase_ids.iter().any(|w| w == id))
        .collect();
    let mut found: Vec<(usize, usize, &Rule)> = index
        .rules
        .iter()
        .filter(|r| r.is_active())
        .filter(|r| topic.is_none_or(|t| r.topic == t))
        .filter(|r| !must_only || r.level == "must")
        .filter_map(|r| {
            let t = index.topics.iter().position(|t| *t == r.topic)?;
            let u = order
                .iter()
                .position(|id| r.applies.iter().any(|a| a == id))?;
            Some((t, u, r))
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1, &a.2.id).cmp(&(b.0, b.1, &b.2.id)));
    found.into_iter().map(|(_, _, r)| r).collect()
}
