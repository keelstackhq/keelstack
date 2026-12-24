//! `bosun advice sources`: what changed or went stale, and the line edits of `sources.toml`.
//! Pure: the command fetches and writes.

use serde::Serialize;

use super::check::day;
use super::{Index, Source};

pub const KINDS: [&str; 4] = ["standard", "vendor", "tool", "incident"];

/// The URL whose body is hashed.
pub fn watched(source: &Source) -> &str {
    if source.feed.is_empty() {
        &source.url
    } else {
        &source.feed
    }
}

pub fn hash(body: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, body)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Seen {
    pub id: String,
    pub topic: String,
    pub url: String,
    /// Active rules that cite the source.
    pub rules: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Failed {
    pub id: String,
    pub topic: String,
    pub url: String,
    pub status: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Stale {
    pub id: String,
    pub date: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub attention: bool,
    pub changed: Vec<Seen>,
    pub new: Vec<Seen>,
    pub failed: Vec<Failed>,
    pub stale_rules: Vec<Stale>,
    pub stale_sources: Vec<Stale>,
}

/// Fetch every source; the second value is `(topic, id, hash)` of each body that arrived.
pub fn report(
    index: &Index,
    fetch: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    today: i64,
    max_age: i64,
) -> (Report, Vec<(String, String, String)>) {
    let mut out = Report::default();
    let mut hashes = Vec::new();
    // A date that does not parse counts as stale.
    let stale = |date: &str| day(date).is_none_or(|d| today - d > max_age);
    for s in &index.sources {
        if stale(&s.checked) {
            out.stale_sources.push(Stale {
                id: s.id.clone(),
                date: s.checked.clone(),
            });
        }
        let url = watched(s).to_string();
        let body = match fetch(&url) {
            Ok(body) => body,
            Err(status) => {
                out.failed.push(Failed {
                    id: s.id.clone(),
                    topic: s.topic.clone(),
                    url,
                    status,
                });
                continue;
            }
        };
        let new = hash(&body);
        if s.hash != new {
            let rules = index
                .rules
                .iter()
                .filter(|r| r.is_active() && r.topic == s.topic)
                .filter(|r| r.sources.iter().any(|c| c.split('#').next() == Some(&s.id)))
                .map(|r| r.id.clone())
                .collect();
            let seen = Seen {
                id: s.id.clone(),
                topic: s.topic.clone(),
                url,
                rules,
            };
            if s.hash.is_empty() {
                out.new.push(seen);
            } else {
                out.changed.push(seen);
            }
        }
        hashes.push((s.topic.clone(), s.id.clone(), new));
    }
    out.stale_rules = index
        .rules
        .iter()
        .filter(|r| r.is_active() && stale(&r.reviewed))
        .map(|r| Stale {
            id: r.id.clone(),
            date: r.reviewed.clone(),
        })
        .collect();
    out.attention = !(out.changed.is_empty()
        && out.new.is_empty()
        && out.failed.is_empty()
        && out.stale_rules.is_empty()
        && out.stale_sources.is_empty());
    (out, hashes)
}

/// The value of a `key = "value"` line and the byte range of its quoted text.
fn string_value<'a>(line: &'a str, key: &str) -> Option<(&'a str, std::ops::Range<usize>)> {
    let rest = line
        .trim_start()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let start = line.len() - rest.len();
    let end = rest[1..].find(quote)? + 2;
    Some((&rest[1..end - 1], start..start + end))
}

/// Set the `hash` line of the `[[source]]` block with this `id`; every other byte stays.
pub fn set_hash(text: &str, id: &str, hash: &str) -> String {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|i| lines[*i].trim_start().starts_with('['))
        .collect();
    for (n, &from) in starts.iter().enumerate() {
        if !lines[from].trim_start().starts_with("[[source]]") {
            continue;
        }
        let to = starts.get(n + 1).copied().unwrap_or(lines.len());
        let id_line =
            (from..to).find(|i| string_value(&lines[*i], "id").is_some_and(|(v, _)| v == id));
        let Some(id_line) = id_line else {
            continue;
        };
        let new = format!("\"{hash}\"");
        match (from..to).find(|i| string_value(&lines[*i], "hash").is_some()) {
            Some(i) => {
                if let Some((_, range)) = string_value(&lines[i], "hash") {
                    lines[i].replace_range(range, &new);
                }
            }
            None => {
                if !lines[id_line].ends_with('\n') {
                    lines[id_line].push('\n');
                }
                lines.insert(id_line + 1, format!("hash = {new}\n"));
            }
        }
        break;
    }
    lines.concat()
}

/// Whether `url` is an https URL with a host and no spaces.
pub fn https(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|rest| {
        !rest.is_empty() && !rest.starts_with('/') && !url.contains(char::is_whitespace)
    })
}

/// The text of `sources.toml` with `source` appended.
pub fn append(text: &str, source: &Source) -> String {
    let quote = |s: &str| toml::Value::String(s.into()).to_string();
    let mut out = text.to_string();
    if !out.is_empty() {
        while !out.ends_with("\n\n") {
            out.push('\n');
        }
    }
    out.push_str("[[source]]\n");
    for (key, value) in [
        ("id", &source.id),
        ("title", &source.title),
        ("url", &source.url),
        ("feed", &source.feed),
        ("kind", &source.kind),
        ("checked", &source.checked),
        ("hash", &source.hash),
    ] {
        out.push_str(&format!("{key} = {}\n", quote(value)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# keep\n[[source]]\nid = \"a\" # me\nurl = \"https://a.example\"\nhash = \"\" # h\nchecked = \"2026-01-01\"\n\n[[source]]\nid = \"b\"\nurl = \"https://b.example\"\nfeed = \"https://b.example/feed\"\nchecked = \"2026-12-01\"\n";

    fn index() -> Index {
        let mut index = Index::new("topics = [\"security\"]").unwrap();
        index
            .add_topic(super::super::TopicFiles {
                topic: "security".into(),
                sources: TEXT.into(),
                rules: vec![(
                    "a.toml".into(),
                    "[[rule]]\nid = \"SEC-A-001\"\nsources = [\"b#x\"]\nreviewed = \"2026-01-01\"\ncheck = { kind = \"review\" }\n".into(),
                )],
                short: String::new(),
            })
            .unwrap();
        index.sources[1].hash = "old".into();
        index
    }

    #[test]
    fn report_names_new_changed_failed_and_stale() {
        let today = day("2026-12-24").unwrap();
        let fetch = |url: &str| match url {
            "https://a.example" => Err("404".to_string()),
            "https://b.example/feed" => Ok(b"body".to_vec()),
            other => panic!("{other}"),
        };
        let (r, hashes) = report(&index(), &fetch, today, 180);
        assert_eq!(r.failed[0].status, "404");
        assert_eq!(r.changed[0].rules, ["SEC-A-001"]);
        assert!(r.new.is_empty() && r.attention);
        assert_eq!(r.stale_rules[0].id, "SEC-A-001");
        assert_eq!(r.stale_sources[0].id, "a");
        assert_eq!(hashes, [("security".into(), "b".into(), hash(b"body"))]);
    }

    #[test]
    fn a_new_source_needs_attention() {
        let mut index = index();
        index.rules.clear();
        index.sources.truncate(1);
        index.sources[0].checked = "2026-12-24".into();
        let today = day("2026-12-24").unwrap();
        let (r, _) = report(&index, &|_| Ok(vec![]), today, 180);
        assert_eq!(r.new.len(), 1);
        assert!(r.attention);
    }

    #[test]
    fn set_hash_edits_one_line() {
        let out = set_hash(TEXT, "a", "abc");
        assert_eq!(out, TEXT.replace("hash = \"\" # h", "hash = \"abc\" # h"));
        let out = set_hash(TEXT, "b", "abc");
        assert_eq!(
            out,
            TEXT.replace("id = \"b\"\n", "id = \"b\"\nhash = \"abc\"\n")
        );
        assert_eq!(set_hash(TEXT, "zz", "abc"), TEXT);
    }

    #[test]
    fn append_keeps_the_file_and_parses() {
        let source = Source {
            id: "c".into(),
            title: "A \"quoted\" title".into(),
            url: "https://c.example".into(),
            feed: String::new(),
            kind: "vendor".into(),
            checked: "2026-12-24".into(),
            hash: "ff".into(),
            topic: String::new(),
        };
        let out = append(TEXT, &source);
        assert!(out.starts_with(TEXT));
        let v: toml::Value = toml::from_str(&out).unwrap();
        assert_eq!(v["source"][2]["title"].as_str(), Some("A \"quoted\" title"));
        assert!(https("https://x/y") && !https("http://x") && !https("https:///x"));
    }
}
