//! `bosun advice check`: config, budget and evidence rules against a repo, with waivers. Pure:
//! the command reads git and the files.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::Serialize;
use serde_json::{Number, Value};

use super::{
    Check, Index, RepoConfig, Rule, Waiver, active_usecases, rules_for, selected_usecases,
};
use crate::core::glob::Glob;
use crate::time::parse_rfc3339;

const MAX_WAIVER_DAYS: i64 = 180;
const MIN_REASON: usize = 10;

/// What the command read from the repo.
pub struct Input<'a> {
    pub index: &'a Index,
    pub config: &'a RepoConfig,
    pub tracked: &'a [String],
    /// The text of a tracked file; `None` when it cannot be read (the file is then ignored).
    pub read: &'a dyn Fn(&str) -> Option<String>,
    pub metrics: Option<&'a BTreeMap<String, f64>>,
    pub pr_body: Option<&'a str>,
    /// The paths the PR changes.
    pub changed: Option<&'a [String]>,
    /// Days since 1970-01-01.
    pub today: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub rule: String,
    pub text: String,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Items {
    pub count: usize,
    pub items: Vec<Item>,
}

impl Items {
    fn push(&mut self, rule: &str, text: &str, detail: String) {
        self.items.push(Item {
            rule: rule.into(),
            text: text.into(),
            detail,
        });
        self.count = self.items.len();
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Count {
    pub count: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub failed: Items,
    pub waived: Items,
    pub skipped: Items,
    pub passed: Count,
}

/// One violation; `files` is where it is (empty: nowhere in particular).
struct Hit {
    files: Vec<String>,
    detail: String,
}

enum Outcome {
    Pass,
    Skip(String),
    Fail(Vec<Hit>),
}

fn fail(files: &[&str], detail: String) -> Outcome {
    Outcome::Fail(vec![Hit {
        files: files.iter().map(|f| (*f).to_string()).collect(),
        detail,
    }])
}

/// Days since the epoch of a `YYYY-MM-DD` date.
pub fn day(date: &str) -> Option<i64> {
    (date.len() == 10)
        .then(|| parse_rfc3339(&format!("{date}T00:00:00Z")))
        .flatten()
        .map(|t| t.0.div_euclid(86_400))
}

pub fn check(input: &Input) -> Report {
    let mut report = Report::default();
    let index = input.index;
    let active = active_usecases(index, input.config, input.tracked);
    let selected = input
        .changed
        .map(|paths| selected_usecases(index, input.config, paths));

    unknown_keys(input, &mut report);
    let waivers = valid_waivers(input, &mut report);

    let mut rules: Vec<&Rule> = rules_for(index, &active, None, false)
        .into_iter()
        .filter(|r| matches!(r.check, Check::Config { .. } | Check::Budget { .. }))
        .collect();
    let evidence_ids = selected.as_deref().unwrap_or(&active);
    rules.extend(
        rules_for(index, evidence_ids, None, false)
            .into_iter()
            .filter(|r| matches!(r.check, Check::Evidence { .. })),
    );
    let lines = input.pr_body.map(advice_lines).unwrap_or_default();

    for rule in rules {
        let outcome = match &rule.check {
            Check::Config { .. } => config_rule(input, &rule.check),
            Check::Budget {
                metric, max, unit, ..
            } => budget_rule(input, metric, max.as_ref(), unit),
            Check::Evidence { what } => match (input.pr_body, &selected) {
                (Some(_), Some(_)) => evidence_rule(&lines, &rule.id, what),
                _ => Outcome::Skip("no --pr-body".into()),
            },
            Check::Review | Check::Lint { .. } => continue,
        };
        match outcome {
            Outcome::Pass => report.passed.count += 1,
            Outcome::Skip(why) => report.skipped.push(&rule.id, &rule.rule, why),
            Outcome::Fail(hits) => {
                let mine: Vec<&Waiver> = waivers
                    .iter()
                    .copied()
                    .filter(|w| w.rule == rule.id)
                    .collect();
                let is_config = matches!(rule.check, Check::Config { .. });
                let (mut left, mut waived) = (Vec::new(), Vec::new());
                for hit in hits {
                    match mine.iter().find(|w| covers(w, &hit, is_config)) {
                        Some(w) => waived.push(format!(
                            "{} (waived until {}: {})",
                            hit.detail, w.expires, w.reason
                        )),
                        None => left.push(hit.detail),
                    }
                }
                if !left.is_empty() {
                    report.failed.push(&rule.id, &rule.rule, left.join("; "));
                } else {
                    report.waived.push(&rule.id, &rule.rule, waived.join("; "));
                }
            }
        }
    }
    report
}

/// A `[use]` or `[budget]` key that nothing reads is a typo, and a failure.
fn unknown_keys(input: &Input, report: &mut Report) {
    let index = input.index;
    let text = ".bosun/advice.toml";
    for id in input.config.uses.keys() {
        if !index.usecases.iter().any(|u| u.id == *id) {
            let detail = format!("[use] {id}: no use case has this id");
            report.failed.push(&format!("use.{id}"), text, detail);
        }
    }
    for key in input.config.budget.keys() {
        let known = index.rules.iter().any(|r| {
            r.is_active() && matches!(&r.check, Check::Budget { metric, .. } if metric == key)
        });
        if !known {
            let detail = format!("[budget] {key}: no active budget rule has this metric");
            report.failed.push(&format!("budget.{key}"), text, detail);
        }
    }
}

/// A waiver without `paths` covers every hit; with them only a `config` hit wholly inside.
fn covers(w: &Waiver, hit: &Hit, is_config: bool) -> bool {
    if w.paths.is_empty() {
        return true;
    }
    let globs: Vec<Glob> = w.paths.iter().filter_map(|p| Glob::parse(p).ok()).collect();
    is_config
        && !hit.files.is_empty()
        && hit.files.iter().all(|f| globs.iter().any(|g| g.matches(f)))
}

/// The usable waivers; every other one is a failure of its own.
fn valid_waivers<'a>(input: &Input<'a>, report: &mut Report) -> Vec<&'a Waiver> {
    let known: BTreeSet<&str> = input
        .index
        .rules
        .iter()
        .filter(|r| r.is_active())
        .map(|r| r.id.as_str())
        .collect();
    let mut good = Vec::new();
    for w in &input.config.waivers {
        let problem = if !known.contains(w.rule.as_str()) {
            Some("no active rule has this id".to_string())
        } else if w.reason.trim().chars().count() < MIN_REASON {
            Some(format!("reason needs at least {MIN_REASON} characters"))
        } else if let Err(e) = crate::core::glob::parse_all(&w.paths) {
            Some(e)
        } else {
            match day(&w.expires) {
                None => Some("expires must be a YYYY-MM-DD date".into()),
                Some(d) if d < input.today => Some(format!("expired on {}", w.expires)),
                Some(d) if d > input.today + MAX_WAIVER_DAYS => Some(format!(
                    "expires {} is more than {MAX_WAIVER_DAYS} days ahead",
                    w.expires
                )),
                Some(_) => None,
            }
        };
        match problem {
            None => good.push(w),
            Some(p) => report
                .failed
                .push(&w.rule, "waiver in .bosun/advice.toml", p),
        }
    }
    good
}

fn budget_rule(input: &Input, metric: &str, max: Option<&Number>, unit: &str) -> Outcome {
    let Some(metrics) = input.metrics else {
        return Outcome::Skip("no --metrics".into());
    };
    let Some(value) = metrics.get(metric) else {
        return Outcome::Skip(format!("metric {metric} is not in the metrics file"));
    };
    let limit = input.config.budget.get(metric).or(max);
    match limit.and_then(Number::as_f64) {
        Some(limit) if *value > limit => fail(
            &[],
            format!("{metric} is {value} {unit}, the budget is {limit}"),
        ),
        Some(_) => Outcome::Pass,
        None => Outcome::Skip(format!("no budget for {metric}")),
    }
}

/// The `- <ID>: <text>` lines under every `Advice:` line of a PR body.
fn advice_lines(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in body.lines() {
        if line.starts_with("Advice:") {
            inside = true;
        } else if inside && !line.trim().is_empty() {
            if let Some(item) = line.trim_start().strip_prefix("- ") {
                if let Some((id, text)) = item.split_once(':') {
                    out.push((id.trim().to_string(), text.trim().to_string()));
                }
            } else if !line.starts_with([' ', '\t']) {
                inside = false;
            }
        }
    }
    out
}

fn evidence_rule(lines: &[(String, String)], id: &str, what: &str) -> Outcome {
    let good = |text: &str| {
        let rest = match text.get(..3) {
            Some(na) if na.eq_ignore_ascii_case("n/a") => &text[3..],
            _ => text,
        };
        rest.chars().any(char::is_alphanumeric)
    };
    if lines.iter().any(|(i, t)| i == id && good(t)) {
        return Outcome::Pass;
    }
    fail(
        &[],
        format!("the PR body needs `- {id}: <{what}>` (or `n/a, <reason>`) under `Advice:`"),
    )
}

fn config_rule(input: &Input, check: &Check) -> Outcome {
    let Check::Config {
        file,
        exclude,
        key,
        equals,
        min,
        exists,
        pattern,
        absent,
        required,
    } = check
    else {
        return Outcome::Pass;
    };
    let glob = match Glob::parse(file) {
        Ok(g) => g,
        Err(e) => return fail(&[], e),
    };
    let exclude = match crate::core::glob::parse_all(exclude) {
        Ok(g) => g,
        Err(e) => return fail(&[], e),
    };
    let files: Vec<(&str, String)> = input
        .tracked
        .iter()
        .filter(|p| glob.matches(p) && !exclude.iter().any(|g| g.matches(p)))
        .filter_map(|p| Some((p.as_str(), (input.read)(p)?)))
        .collect();
    if files.is_empty() {
        return if *required {
            fail(&[], format!("no tracked file matches {file}"))
        } else {
            Outcome::Pass
        };
    }
    let mut hits = Vec::new();
    let mut hit = |files: &[&str], detail: String| {
        hits.push(Hit {
            files: files.iter().map(|f| (*f).to_string()).collect(),
            detail,
        });
    };
    if let Some(key) = key {
        for (path, text) in &files {
            let found = match lookup(path, text, key) {
                Ok(v) => v,
                Err(e) => {
                    hit(&[path], format!("{path}: {e}"));
                    continue;
                }
            };
            if let Some(why) = compare(found.as_ref(), equals.as_ref(), min.as_ref(), *exists) {
                hit(&[path], format!("{path}: {key} {why}"));
            }
        }
    } else if let Some(source) = pattern.as_ref().or(absent.as_ref()) {
        let re = match Regex::new(source) {
            Ok(re) => re,
            Err(e) => return fail(&[], format!("bad regex: {e}")),
        };
        if pattern.is_some() {
            if !files.iter().any(|(_, t)| re.is_match(t)) {
                let names: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
                hit(&names, format!("no file matching {file} has `{source}`"));
            }
        } else {
            for (path, text) in &files {
                for m in re.find_iter(text) {
                    let line = text[..m.start()].matches('\n').count() + 1;
                    hit(&[path], format!("{path}:{line} matches `{source}`"));
                }
            }
        }
    }
    if hits.is_empty() {
        Outcome::Pass
    } else {
        Outcome::Fail(hits)
    }
}

/// Why `found` breaks the operator, if it does.
fn compare(
    found: Option<&Value>,
    equals: Option<&Value>,
    min: Option<&Number>,
    exists: Option<bool>,
) -> Option<String> {
    if let Some(want) = exists {
        // For `exists = true` a null or an empty string is no value.
        let there = found.is_some_and(|v| !want || !(v.is_null() || v == ""));
        return (there != want).then(|| {
            if want {
                "is missing".into()
            } else {
                "must be absent".into()
            }
        });
    }
    let Some(found) = found else {
        return Some("is missing".into());
    };
    if let Some(want) = equals {
        let same = match (found.as_f64(), want.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => found == want,
        };
        return (!same).then(|| format!("is {found}, must be {want}"));
    }
    let want = min.and_then(Number::as_f64)?;
    (!found.as_f64().is_some_and(|f| f >= want))
        .then(|| format!("is {found}, must be at least {want}"))
}

/// The value at a dotted `key` of a TOML, JSON(C) or YAML file.
fn lookup(path: &str, text: &str, key: &str) -> Result<Option<Value>, String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let root: Value = match ext.as_str() {
        "toml" => toml::from_str::<Value>(text).map_err(|e| format!("not TOML: {e}"))?,
        "json" => serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?,
        "jsonc" => {
            serde_json::from_str(&plain_json(text)).map_err(|e| format!("not JSONC: {e}"))?
        }
        "yaml" | "yml" => return yaml_scalar(text, key),
        _ => return Err("a key check reads TOML, JSON or YAML only".into()),
    };
    // `tsconfig.json` and friends carry comments.
    Ok(key
        .split('.')
        .try_fold(&root, |v, part| v.get(part))
        .cloned())
}

/// JSONC without comments and trailing commas; strings are left alone.
fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => while chars.next_if(|n| *n != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for n in chars.by_ref() {
                    if last == '*' && n == '/' {
                        break;
                    }
                    last = n;
                }
                out.push(' ');
            }
            ('}' | ']', _) => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.remove(end - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Top-level `key: scalar` lines only: a YAML parser would be a new entry in Cargo.lock.
fn yaml_scalar(text: &str, key: &str) -> Result<Option<Value>, String> {
    if key.contains('.') {
        return Err("only top-level scalar keys are read from YAML".into());
    }
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line
            .strip_prefix(key)
            .and_then(|r| r.trim_start().strip_prefix(':'))
        else {
            continue;
        };
        let rest = rest.trim();
        let quoted = ['"', '\''].iter().find_map(|q| {
            let inner = rest.strip_prefix(*q)?;
            inner.split_once(*q).map(|(v, _)| v)
        });
        if let Some(v) = quoted {
            return Ok(Some(Value::String(v.into())));
        }
        let bare = rest.split(" #").next().unwrap_or("").trim();
        if bare.starts_with('#') || bare.is_empty() {
            // A block is a value without a scalar; else the value is empty.
            let next = lines.find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
            let block = next.is_some_and(|l| l.starts_with([' ', '\t']) || l.starts_with("- "));
            return Ok(Some(if block {
                Value::Object(Default::default())
            } else {
                Value::Null
            }));
        }
        if bare == "~" {
            return Ok(Some(Value::Null));
        }
        return Ok(Some(
            serde_json::from_str::<Value>(bare).unwrap_or_else(|_| Value::String(bare.into())),
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: [(&str, &str); 6] = [
        ("Cargo.toml", "[profile.release]\ncodegen-units = 1\n"),
        (
            "x/w.jsonc",
            "{ // c\n \"a\": {\"b\": 5, /* d */ \"u\": \"//x\",},\n}",
        ),
        ("p.yaml", "age: 1440 # minutes\nflag: true\n"),
        ("src/a.txt", "ok\nbad word\n"),
        ("n.json", "{\"nul\": null, \"empty\": \"\", \"set\": \"x\"}"),
        (
            "q.yaml",
            "empty:\nnul: null\ntilde: ~ # none\nquoted: \"\"\nblock:\n  # c\n  a: 1\nlist:\n- a\n",
        ),
    ];

    fn run(check: &str, waiver: &str) -> Report {
        let mut index = Index::new(
            "topics = [\"security\"]\n[[usecase]]\nid = \"any\"\nalways = true\nwhen = \"You\"",
        )
        .unwrap();
        index
            .add_topic(super::super::TopicFiles {
                topic: "security".into(),
                rules: vec![(
                    "a.toml".into(),
                    format!("[[rule]]\nid = \"R\"\napplies = [\"any\"]\ncheck = {check}\n"),
                )],
                ..Default::default()
            })
            .unwrap();
        let config = super::super::parse_repo_config(waiver).unwrap();
        let tracked: Vec<String> = FILES.iter().map(|f| f.0.to_string()).collect();
        let read = |p: &str| FILES.iter().find(|f| f.0 == p).map(|f| f.1.to_string());
        super::check(&Input {
            index: &index,
            config: &config,
            tracked: &tracked,
            read: &read,
            metrics: None,
            pr_body: None,
            changed: None,
            today: day("2026-12-24").unwrap(),
        })
    }

    fn failed(check: &str) -> usize {
        run(check, "").failed.count
    }

    fn config(rest: &str) -> String {
        format!("{{ kind = \"config\", {rest} }}")
    }

    #[test]
    fn config_operators_per_file_type() {
        for (ok, rest) in [
            (
                true,
                "file = \"Cargo.toml\", key = \"profile.release.codegen-units\", equals = 1",
            ),
            (
                false,
                "file = \"Cargo.toml\", key = \"profile.release.lto\", exists = true",
            ),
            (true, "file = \"x/*.jsonc\", key = \"a.b\", min = 5"),
            (false, "file = \"x/*.jsonc\", key = \"a.b\", min = 6"),
            (
                true,
                "file = \"x/*.jsonc\", key = \"a.u\", equals = \"//x\"",
            ),
            (true, "file = \"p.yaml\", key = \"age\", min = 1440"),
            (true, "file = \"p.yaml\", key = \"flag\", equals = true"),
            (true, "file = \"p.yaml\", key = \"gone\", exists = false"),
            (true, "file = \"src/*\", pattern = \"(?m)^ok$\""),
            (false, "file = \"src/*\", pattern = \"nothing\""),
            (false, "file = \"src/*\", absent = \"bad\""),
            (true, "file = \"none/*\", absent = \"bad\""),
            (
                false,
                "file = \"none/*\", absent = \"bad\", required = true",
            ),
        ] {
            assert_eq!(failed(&config(rest)) == 0, ok, "{rest}");
        }
        let r = run(&config("file = \"src/*\", absent = \"bad\""), "");
        assert!(r.failed.items[0].detail.starts_with("src/a.txt:2 "));
    }

    #[test]
    fn exists_counts_null_and_empty_as_missing() {
        for (ok, file, key) in [
            (false, "n.json", "nul"),
            (false, "n.json", "empty"),
            (true, "n.json", "set"),
            (false, "q.yaml", "empty"),
            (false, "q.yaml", "nul"),
            (false, "q.yaml", "tilde"),
            (false, "q.yaml", "quoted"),
            (true, "q.yaml", "block"),
            (true, "q.yaml", "list"),
        ] {
            let rest = format!("file = \"{file}\", key = \"{key}\", exists = true");
            assert_eq!(failed(&config(&rest)) == 0, ok, "{rest}");
        }
    }

    #[test]
    fn exclude_drops_matched_files() {
        let rest = "file = \"**\", absent = \"bad\"";
        assert_eq!(failed(&config(rest)), 1);
        let rest = format!("{rest}, exclude = [\"none/**\", \"src/**\"]");
        assert_eq!(failed(&config(&rest)), 0);
        let rest = "file = \"src/*\", exclude = [\"src/**\"], absent = \"bad\", required = true";
        assert_eq!(failed(&config(rest)), 1);
    }

    #[test]
    fn unknown_use_case_and_budget_keys_fail() {
        let r = run(
            &config("file = \"none\", absent = \"x\""),
            "[use]\nany = []\nnope = []\n[budget]\nsizes = 1\n",
        );
        let found: Vec<&str> = r.failed.items.iter().map(|i| i.rule.as_str()).collect();
        assert_eq!(found, ["use.nope", "budget.sizes"]);
    }

    #[test]
    fn waivers_are_checked_and_scoped() {
        let check = config("file = \"src/*\", absent = \"bad\"");
        let waiver = |expires: &str, reason: &str, paths: &str| {
            format!(
                "[[waiver]]\nrule = \"R\"\nreason = \"{reason}\"\nexpires = \"{expires}\"\n{paths}"
            )
        };
        let good = "a long enough reason";
        let r = run(&check, &waiver("2026-12-24", good, "paths = [\"src/**\"]"));
        assert_eq!((r.failed.count, r.waived.count), (0, 1));
        let r = run(&check, &waiver("2027-01-01", good, "paths = [\"x/**\"]"));
        assert_eq!((r.failed.count, r.waived.count), (1, 0));
        // Expired, too far ahead, short reason: the waiver fails and waives nothing.
        for w in [
            waiver("2026-12-23", good, ""),
            waiver("2027-07-01", good, ""),
            waiver("2027-01-01", "short", ""),
        ] {
            assert_eq!(run(&check, &w).failed.count, 2, "{w}");
        }
    }

    #[test]
    fn evidence_lines() {
        let lines = advice_lines(
            "Advice:\n\n- A: done\n  more\n- B: n/a\n- C: n/a, docs only\ntext\n- D: no\n",
        );
        let ok = |id| matches!(evidence_rule(&lines, id, "w"), Outcome::Pass);
        assert!(ok("A") && !ok("B") && ok("C") && !ok("D"));
    }
}
