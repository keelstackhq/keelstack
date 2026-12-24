//! `bosun advice` (check and sources have their own modules): reads `advice/` and `.bosun/advice.toml`; the logic is in
//! `core::advice`.

use std::path::Path;

use serde_json::json;

use super::{AdviceBuildArgs, AdviceCmd, AdviceShowArgs, AdviceSourcesCmd};
use super::{advice_check, advice_sources};
use crate::cli::gate::repo_root;
use crate::core::advice::{self, Index, RepoConfig, TopicFiles};
use crate::output::{BosunError, CmdResult, Outcome};

const DIR: &str = "advice";
const DIST: &str = "advice/dist";
const EMBEDDED: &str = "bosun/src/core/advice.json";
const CONFIG: &str = ".bosun/advice.toml";

/// `--json` is the global flag.
pub fn run(dir: Option<&Path>, cmd: &AdviceCmd, json: bool) -> CmdResult {
    let root = repo_root(dir.unwrap_or(Path::new(".")))?;
    match cmd {
        AdviceCmd::Build(a) => build(&root, a),
        AdviceCmd::Show(a) => show(&root, a, json),
        AdviceCmd::Check(a) => advice_check::run(dir.unwrap_or(Path::new(".")), &root, a),
        AdviceCmd::Sources(AdviceSourcesCmd::Check(a)) => {
            advice_sources::check(&root, a, &advice_sources::http)
        }
        AdviceCmd::Sources(AdviceSourcesCmd::Add(a)) => {
            advice_sources::add(&root, a, &advice_sources::http)
        }
    }
}

fn invalid(message: String) -> BosunError {
    BosunError::error(message, "fix the named file, then rerun")
}

/// A missing file reads as empty.
fn read(path: &Path) -> Result<String, BosunError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(invalid(format!("cannot read {}: {e}", path.display()))),
    }
}

fn rule_files(dir: &Path) -> Result<Vec<(String, String)>, BosunError> {
    let fail = |e: std::io::Error| invalid(format!("cannot read {}: {e}", dir.display()));
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(fail(e)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(fail)?.path();
        if path.extension().is_some_and(|x| x == "toml") {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            files.push((name.into_owned(), read(&path)?));
        }
    }
    Ok(files)
}

/// The index of an `advice/` directory. A topic without a folder is skipped.
pub fn load_dir(advice_dir: &Path) -> Result<Index, BosunError> {
    let shared = std::fs::read_to_string(advice_dir.join("usecases.toml"))
        .map_err(|e| invalid(format!("cannot read usecases.toml: {e}")))?;
    let mut index = Index::new(&shared).map_err(invalid)?;
    for topic in index.topics.clone() {
        let dir = advice_dir.join(&topic);
        if !dir.is_dir() {
            continue;
        }
        let files = TopicFiles {
            sources: read(&dir.join("sources.toml"))?,
            rules: rule_files(&dir.join("rules"))?,
            short: read(&dir.join("short.md"))?,
            topic,
        };
        index.add_topic(files).map_err(invalid)?;
    }
    index.stamp();
    Ok(index)
}

/// The index to act on: the repo's `advice/dist/advice.json`, else the one in this binary.
pub fn load_runtime(repo_root: &Path) -> Result<Index, BosunError> {
    let path = repo_root.join(DIST).join("advice.json");
    let text = read(&path)?;
    if text.is_empty() {
        return advice::embedded().map_err(|e| invalid(format!("embedded advice.json: {e}")));
    }
    serde_json::from_str(&text).map_err(|e| {
        BosunError::error(
            format!("{DIST}/advice.json: {e}"),
            "run `bosun advice build`, or update bosun",
        )
    })
}

/// `.bosun/advice.toml`; a missing file is the default.
pub fn load_config(repo_root: &Path) -> Result<RepoConfig, BosunError> {
    advice::parse_repo_config(&read(&repo_root.join(CONFIG))?)
        .map_err(|e| invalid(format!("{CONFIG}: {e}")))
}

/// The tracked files of the repo.
pub fn tracked(root: &Path) -> Result<Vec<String>, BosunError> {
    Ok(crate::gates::git(root, &["ls-files", "-z"])?
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}

fn build(root: &Path, args: &AdviceBuildArgs) -> CmdResult {
    let dir = root.join(DIR);
    if !dir.join("usecases.toml").is_file() {
        return Err(BosunError::error(
            "advice build runs only in the keelstack monorepo",
            "use `bosun advice show` in other repos",
        ));
    }
    let index = load_dir(&dir)?;
    let problems = advice::validate(&index);
    if !problems.is_empty() {
        for p in &problems {
            eprintln!("{p}");
        }
        return Err(invalid(format!("{} advice problems", problems.len()))
            .with_data(json!({"problems": problems})));
    }
    let mut files = vec![(format!("{DIST}/advice.md"), advice::render_index_md(&index))];
    for topic in index.short.keys() {
        let text = advice::render_topic_md(&index, topic);
        files.push((format!("{DIST}/{topic}.md"), text));
    }
    let json = advice::render_json(&index);
    files.push((format!("{DIST}/advice.json"), json.clone()));
    files.push((EMBEDDED.to_string(), json));
    if args.check {
        let stale: Vec<&str> = files
            .iter()
            .filter(|(path, text)| {
                std::fs::read(root.join(path)).map_or(true, |old| old != text.as_bytes())
            })
            .map(|(path, _)| path.as_str())
            .collect();
        if !stale.is_empty() {
            return Err(BosunError::error(
                format!("stale or missing: {}", stale.join(", ")),
                "run `bosun advice build` and commit the result",
            )
            .with_data(json!({"stale": stale})));
        }
        return Ok(Outcome::data(
            json!({"version": index.version, "written": []}),
        ));
    }
    for (path, text) in &files {
        let to = root.join(path);
        std::fs::create_dir_all(to.parent().expect("has parent"))
            .and_then(|()| std::fs::write(&to, text))
            .map_err(|e| invalid(format!("cannot write {path}: {e}")))?;
    }
    let written: Vec<&String> = files.iter().map(|(path, _)| path).collect();
    Ok(Outcome::data(
        json!({"version": index.version, "written": written}),
    ))
}

fn show(root: &Path, args: &AdviceShowArgs, as_json: bool) -> CmdResult {
    let index = load_runtime(root)?;
    let cfg = load_config(root)?;
    let known: Vec<&str> = index.usecases.iter().map(|u| u.id.as_str()).collect();
    if let Some(id) = args.usecases.iter().find(|u| !known.contains(&u.as_str())) {
        return Err(BosunError::error(
            format!("unknown use case {id}"),
            format!("use one of: {}", known.join(", ")),
        ));
    }
    if let Some(t) = args.topic.as_ref().filter(|t| !index.topics.contains(t)) {
        return Err(BosunError::error(
            format!("unknown topic {t}"),
            format!("use one of: {}", index.topics.join(", ")),
        ));
    }
    let mut ids = if args.paths.is_empty() && args.usecases.is_empty() {
        let tracked = tracked(root)?;
        advice::active_usecases(&index, &cfg, &tracked)
    } else {
        let paths: Vec<String> = args
            .paths
            .iter()
            .map(|p| {
                let p = Path::new(p);
                p.strip_prefix(root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        advice::selected_usecases(&index, &cfg, &paths)
    };
    ids.extend(args.usecases.iter().cloned());
    let rules = advice::rules_for(&index, &ids, args.topic.as_deref(), args.must);
    if as_json {
        return Ok(Outcome::data(json!({"rules": rules})));
    }
    let mut markdown = advice::render_show(&index, &ids, &rules);
    if markdown.is_empty() {
        markdown = "No advice rules match.\n".into();
    }
    Ok(Outcome::data(json!({"markdown": markdown})))
}
