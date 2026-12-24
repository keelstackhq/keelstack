//! `bosun advice sources check|add`: the network and the files; the logic is in
//! `core::advice::sources`.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::advice::load_dir;
use super::{AdviceSourcesAddArgs, AdviceSourcesCheckArgs};
use crate::core::advice::{Source, sources};
use crate::output::{BosunError, CmdResult, Outcome};

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BYTES: u64 = 5 * 1024 * 1024;

type Fetch<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

/// The body of an https URL, or the HTTP status or error as text.
pub fn http(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(true)
        .user_agent("keel-bosun")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| e.to_string())?;
    capped(response.into_body().into_reader(), MAX_BYTES)
}

/// The whole decoded body, at most `max` bytes (ureq's own limit counts before decompression).
fn capped(body: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    body.take(max + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() as u64 > max {
        return Err(format!("body is over {max} bytes (decoded)"));
    }
    Ok(out)
}

fn today() -> i64 {
    crate::time::Timestamp::now().0.div_euclid(86_400)
}

fn advice_dir(root: &Path) -> Result<std::path::PathBuf, BosunError> {
    let dir = root.join("advice");
    if !dir.join("usecases.toml").is_file() {
        return Err(BosunError::error(
            "advice sources runs only in the keelstack monorepo",
            "run it where `advice/usecases.toml` is",
        ));
    }
    Ok(dir)
}

fn file_error(path: &Path, e: std::io::Error) -> BosunError {
    BosunError::error(
        format!("{}: {e}", path.display()),
        "check that the topic folder and its sources.toml can be read and written",
    )
}

pub fn check(root: &Path, args: &AdviceSourcesCheckArgs, fetch: Fetch) -> CmdResult {
    let dir = advice_dir(root)?;
    let index = load_dir(&dir)?;
    let only = args.update.as_deref().unwrap_or_default();
    if let Some(id) = only
        .iter()
        .find(|i| !index.sources.iter().any(|s| s.id == **i))
    {
        return Err(BosunError::error(
            format!("unknown source {id}"),
            "use an id of advice/<topic>/sources.toml",
        ));
    }
    let (report, hashes) = sources::report(&index, fetch, today(), i64::from(args.max_age));
    if args.update.is_some() {
        for topic in &index.topics {
            let path = dir.join(topic).join("sources.toml");
            let mine = hashes
                .iter()
                .filter(|h| h.0 == *topic && (only.is_empty() || only.contains(&h.1)));
            if !path.is_file() {
                continue;
            }
            let old = std::fs::read_to_string(&path).map_err(|e| file_error(&path, e))?;
            let new = mine.fold(old.clone(), |text, (_, id, hash)| {
                sources::set_hash(&text, id, hash)
            });
            if new != old {
                std::fs::write(&path, new).map_err(|e| file_error(&path, e))?;
            }
        }
    }
    Ok(Outcome::data(json!(report)))
}

pub fn add(root: &Path, args: &AdviceSourcesAddArgs, fetch: Fetch) -> CmdResult {
    let refuse = |message: String, fix: &str| Err(BosunError::error(message, fix));
    let dir = advice_dir(root)?;
    let index = load_dir(&dir)?;
    let topic_dir = dir.join(&args.topic);
    if !index.topics.contains(&args.topic) || !topic_dir.is_dir() {
        return refuse(
            format!("unknown topic {}", args.topic),
            "use a topic of advice/usecases.toml that has a folder",
        );
    }
    let id = &args.id;
    let kebab = id.split('-').all(|p| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    if !kebab {
        return refuse(format!("id {id} is not kebab-case"), "use a-z, 0-9 and -");
    }
    if index
        .sources
        .iter()
        .any(|s| s.topic == args.topic && s.id == *id)
    {
        return refuse(format!("source {id} exists already"), "pick another --id");
    }
    let feed = args.feed.clone().unwrap_or_default();
    for url in [&args.url, &feed].into_iter().filter(|u| !u.is_empty()) {
        if !sources::https(url) {
            return refuse(format!("{url} is not an https URL"), "give an https URL");
        }
    }
    let kind = args.kind.clone().unwrap_or_else(|| "vendor".into());
    if !sources::KINDS.contains(&kind.as_str()) {
        return refuse(
            format!("unknown kind {kind}"),
            "use standard, vendor, tool or incident",
        );
    }
    let title = args.title.clone().unwrap_or_else(|| {
        let rest = args.url.trim_start_matches("https://");
        rest.split(['?', '#'])
            .next()
            .unwrap_or(rest)
            .trim_end_matches('/')
            .to_string()
    });
    let mut source = Source {
        id: id.clone(),
        title,
        url: args.url.clone(),
        feed,
        kind,
        checked: crate::time::Timestamp::now().to_string()[..10].to_string(),
        hash: String::new(),
        topic: args.topic.clone(),
    };
    let body = fetch(sources::watched(&source)).map_err(|e| {
        BosunError::error(
            format!("cannot fetch {}: {e}", sources::watched(&source)),
            "check the URL and the network, then rerun",
        )
    })?;
    source.hash = sources::hash(&body);
    let path = topic_dir.join("sources.toml");
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(file_error(&path, e)),
    };
    std::fs::write(&path, sources::append(&old, &source)).map_err(|e| file_error(&path, e))?;
    Ok(Outcome::data(json!({"source": source})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let advice = dir.path().join("advice");
        std::fs::create_dir_all(advice.join("security")).unwrap();
        std::fs::write(advice.join("usecases.toml"), "topics = [\"security\"]\n").unwrap();
        std::fs::write(advice.join("security/sources.toml"), "# keep\n").unwrap();
        dir
    }

    #[test]
    fn a_body_over_the_cap_fails() {
        assert_eq!(capped(&[0u8; 4][..], 4).unwrap().len(), 4);
        let e = capped(&[0u8; 5][..], 4).unwrap_err();
        assert!(e.contains("over 4 bytes"), "{e}");
    }

    #[test]
    fn update_with_ids_rewrites_only_those() {
        let dir = repo();
        let file = dir.path().join("advice/security/sources.toml");
        let block = |id: &str| {
            format!("[[source]]\nid = \"{id}\"\nurl = \"https://{id}.example\"\nhash = \"\"\n")
        };
        std::fs::write(&file, block("a") + &block("b")).unwrap();
        let args = |ids: &[&str]| AdviceSourcesCheckArgs {
            update: Some(ids.iter().map(|s| s.to_string()).collect()),
            max_age: 180,
        };
        let fetch = |_: &str| Ok(b"x".to_vec());
        check(dir.path(), &args(&["b"]), &fetch).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let hashed = block("b").replace(
            "hash = \"\"",
            &format!("hash = \"{}\"", sources::hash(b"x")),
        );
        assert_eq!(text, block("a") + &hashed);
        assert!(check(dir.path(), &args(&["zz"]), &fetch).is_err());
    }

    #[test]
    fn add_then_update_writes_the_hash() {
        let dir = repo();
        let file = dir.path().join("advice/security/sources.toml");
        let mut args = AdviceSourcesAddArgs {
            url: "https://example.com/a/b/?q=1".into(),
            topic: "security".into(),
            id: "ex".into(),
            title: None,
            feed: None,
            kind: None,
        };
        add(dir.path(), &args, &|_| Ok(b"one".to_vec())).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# keep\n"), "{text}");
        assert!(text.contains("title = \"example.com/a/b\""), "{text}");
        assert!(text.contains(&sources::hash(b"one")), "{text}");
        assert!(add(dir.path(), &args, &|_| Ok(vec![])).is_err());
        args.id = "other".into();
        assert!(add(dir.path(), &args, &|_| Err("404".into())).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        let check_args = AdviceSourcesCheckArgs {
            update: Some(Vec::new()),
            max_age: 180,
        };
        check(dir.path(), &check_args, &|_| Ok(b"two".to_vec())).unwrap();
        let new = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            new,
            text.replace(&sources::hash(b"one"), &sources::hash(b"two"))
        );
    }
}
