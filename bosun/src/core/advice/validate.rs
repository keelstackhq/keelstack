//! Every check of the spec section "Validation". Returns all problems, not the first.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;

use super::{Check, Index, Rule, UseCase, render_topic_md};
use crate::core::glob::Glob;
use crate::time::parse_rfc3339;

const MAX_MUST: usize = 12;
const MAX_SHORT_LINES: usize = 25;
const MAX_TOPIC_BYTES: usize = 48 * 1024;
/// Id prefix per topic; any other topic uses its first 4 letters.
const PREFIXES: [(&str, &str); 2] = [("security", "SEC"), ("performance", "PERF")];

fn prefix(topic: &str) -> String {
    PREFIXES.iter().find(|(t, _)| *t == topic).map_or_else(
        || topic.chars().take(4).collect::<String>().to_uppercase(),
        |(_, p)| (*p).to_string(),
    )
}

fn is_date(s: &str) -> bool {
    s.len() == 10 && parse_rfc3339(&format!("{s}T00:00:00Z")).is_some()
}

fn is_kebab(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn too_long(out: &mut Vec<String>, at: &str, field: &str, text: &str, max: usize) {
    let n = text.chars().count();
    if n > max {
        out.push(format!(
            "{at}: {field} is longer than {max} characters ({n})"
        ));
    }
}

fn usecases(list: &[UseCase], out: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for u in list {
        let at = format!("use case {}", u.id);
        if !is_kebab(&u.id) {
            out.push(format!("{at}: id is not kebab-case"));
        }
        if !seen.insert(&u.id) {
            out.push(format!("duplicate use case id {}", u.id));
        }
        if !u.when.starts_with("You") {
            out.push(format!("{at}: when must start with \"You\""));
        }
        too_long(out, &at, "when", &u.when, 120);
        out.extend(
            u.paths
                .iter()
                .filter_map(|p| Glob::parse(p).err())
                .map(|e| format!("{at}: {e}")),
        );
    }
}

fn check(at: &str, check: &Check, out: &mut Vec<String>) {
    let mut bad = |msg: String| out.push(format!("{at}: {msg}"));
    match check {
        Check::Review => {}
        Check::Lint { tool, name } => {
            if tool.is_empty() || name.is_empty() {
                bad("lint check needs tool and name".into());
            }
        }
        Check::Budget { metric, max, unit } => {
            if metric.is_empty() || max.is_none() || unit.is_empty() {
                bad("budget check needs metric, max and unit".into());
            }
        }
        Check::Evidence { what } => {
            if what.is_empty() {
                bad("evidence check needs what".into());
            }
        }
        Check::Config {
            file,
            exclude,
            key,
            equals,
            min,
            exists,
            pattern,
            absent,
            ..
        } => {
            if file.is_empty() {
                bad("config check needs file".into());
            } else if let Err(e) = Glob::parse(file) {
                bad(e);
            }
            for e in exclude.iter().filter_map(|g| Glob::parse(g).err()) {
                bad(e);
            }
            let kinds = [key.is_some(), pattern.is_some(), absent.is_some()];
            if kinds.iter().filter(|k| **k).count() != 1 {
                bad("config check needs exactly one of key, pattern, absent".into());
            }
            let tests = [equals.is_some(), min.is_some(), exists.is_some()];
            let n = tests.iter().filter(|t| **t).count();
            if key.is_some() && n != 1 {
                bad("config check with key needs one of equals, min, exists".into());
            }
            if key.is_none() && n != 0 {
                bad("config check: equals, min and exists need key".into());
            }
            for re in [pattern, absent].into_iter().flatten() {
                if let Err(e) = Regex::new(re) {
                    bad(format!("bad regex: {e}"));
                }
            }
        }
    }
}

fn rule(index: &Index, r: &Rule, id: &Regex, out: &mut Vec<String>) {
    let at = format!("{} rule {}", r.topic, r.id);
    if !id.is_match(&r.id) {
        out.push(format!(
            "{at}: id format must be {}-<AREA>-<NNN>",
            prefix(&r.topic)
        ));
    }
    if r.applies.is_empty() {
        out.push(format!("{at}: applies is empty"));
    }
    for a in &r.applies {
        if !index.usecases.iter().any(|u| u.id == *a) {
            out.push(format!("{at}: unknown use case {a}"));
        }
    }
    for s in &r.sources {
        let name = s.split('#').next().unwrap_or(s);
        if !index
            .sources
            .iter()
            .any(|x| x.topic == r.topic && x.id == name)
        {
            out.push(format!("{at}: unknown source {s}"));
        }
    }
    if !is_date(&r.reviewed) {
        out.push(format!("{at}: reviewed is not a YYYY-MM-DD date"));
    }
    if r.rule.is_empty() || r.why.is_empty() {
        out.push(format!("{at}: rule and why must not be empty"));
    }
    too_long(out, &at, "rule", &r.rule, 220);
    too_long(out, &at, "why", &r.why, 160);
    if !["must", "should"].contains(&r.level.as_str()) {
        out.push(format!("{at}: level must be must or should"));
    }
    if !["active", "retired"].contains(&r.status.as_str()) {
        out.push(format!("{at}: status must be active or retired"));
    }
    check(&at, &r.check, out);
}

/// All problems of an index; empty when it is valid.
pub fn validate(index: &Index) -> Vec<String> {
    let mut out = Vec::new();
    usecases(&index.usecases, &mut out);
    let mut sources = BTreeSet::new();
    for s in &index.sources {
        let at = format!("{} source {}", s.topic, s.id);
        if !is_kebab(&s.id) {
            out.push(format!("{at}: id is not kebab-case"));
        }
        if !sources.insert((&s.topic, &s.id)) {
            out.push(format!("duplicate source id {} in {}", s.id, s.topic));
        }
        if !is_date(&s.checked) {
            out.push(format!("{at}: checked is not a YYYY-MM-DD date"));
        }
    }
    let mut ids = BTreeSet::new();
    let mut musts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for topic in &index.topics {
        let id = Regex::new(&format!(
            "^{}-[A-Z0-9]+-[0-9]{{3}}$",
            regex::escape(&prefix(topic))
        ))
        .expect("the id pattern compiles");
        for r in index.rules.iter().filter(|r| r.topic == *topic) {
            rule(index, r, &id, &mut out);
            if !ids.insert(&r.id) {
                out.push(format!("duplicate rule id {}", r.id));
            }
            if r.is_active() && r.level == "must" {
                for a in r.applies.iter().collect::<BTreeSet<_>>() {
                    *musts.entry((a, topic)).or_default() += 1;
                }
            }
        }
    }
    for ((usecase, topic), n) in musts {
        if n > MAX_MUST {
            out.push(format!(
                "use case {usecase}, topic {topic}: {n} active must rules, at most {MAX_MUST}"
            ));
        }
    }
    for (topic, short) in &index.short {
        if short.lines().count() > MAX_SHORT_LINES {
            out.push(format!(
                "{topic}/short.md has more than {MAX_SHORT_LINES} lines"
            ));
        }
        let size = render_topic_md(index, topic).len();
        if size > MAX_TOPIC_BYTES {
            out.push(format!(
                "dist/{topic}.md would be {size} bytes, more than 48 KiB"
            ));
        }
    }
    out
}
