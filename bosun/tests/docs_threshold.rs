//! One review threshold, one loop text and one owner page (plan I3).

use std::collections::BTreeSet;
use std::fs;

fn read(rel: &str) -> String {
    let p = format!("{}/../{rel}", env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

#[test]
fn every_review_text_that_names_a_confidence_names_0_9_with_verdicts_needed() {
    for f in [
        "REVIEW.md",
        "bosun/REVIEW.md",
        "bosun/AGENTS.md",
        ".claude/loop.md",
        "bosun/channel/pieces/core/files/sections/review.md",
        "docs/owner.md",
        "docs/releasing.md",
    ] {
        let t = read(f);
        if t.contains("confidence") {
            assert!(
                t.contains("0.9") && t.contains("verdicts_needed = 1"),
                "{f} names a confidence but not 0.9 with `verdicts_needed = 1`"
            );
        }
    }
}

fn step6(t: &str) -> String {
    let from = t.find("\n6. ").expect("step 6");
    let rest = &t[from + 1..];
    let to = rest.find("\n7. ").unwrap_or(rest.len());
    rest[..to].to_string()
}

#[test]
fn step_6_says_the_orchestrator_keeps_the_verdict_copy_in_both_loop_texts() {
    let agents = step6(&read("bosun/AGENTS.md"));
    let short = read(".claude/loop.md");
    let short = short.replace('\n', " ");
    let agents = agents.replace("\n   ", " ");
    for (name, t) in [
        ("bosun/AGENTS.md step 6", &agents),
        (".claude/loop.md", &short),
    ] {
        assert!(!t.contains("scratchpad"), "{name} mentions a scratchpad");
        for want in [
            "final message is only the verdict JSON",
            "writes no file",
            "orchestrator keeps",
            "bosun verdict comment --from -",
        ] {
            assert!(t.contains(want), "{name} lacks `{want}`");
        }
    }
}

fn ids(section: &str) -> BTreeSet<String> {
    section
        .lines()
        .filter_map(|l| l.strip_prefix("- `"))
        .filter_map(|l| l.split('`').next())
        .map(str::to_string)
        .collect()
}

fn section<'a>(t: &'a str, head: &str) -> &'a str {
    let from = t.find(head).unwrap_or_else(|| panic!("no section {head}"));
    let rest = &t[from + head.len()..];
    &rest[..rest.find("\n##").unwrap_or(rest.len())]
}

#[test]
fn owner_page_splits_the_rules_by_who_approves() {
    let owner = read("docs/owner.md");
    assert!(!owner.contains("until it lands"), "stale parenthesis");
    let risk: toml::Value = toml::from_str(&read(".bosun/risk.toml")).unwrap();
    let mut needs = BTreeSet::from(["R-unseen".to_string()]);
    let mut without = BTreeSet::new();
    for r in risk["rule"].as_array().unwrap() {
        let id = r["id"].as_str().unwrap().to_string();
        match r
            .get("approval")
            .and_then(|a| a.as_str())
            .unwrap_or("owner")
        {
            "owner" => needs.insert(id),
            _ => without.insert(id),
        };
    }
    assert_eq!(ids(section(&owner, "## Per PR that needs you")), needs);
    assert_eq!(
        ids(section(&owner, "## Per PR handled without you")),
        without
    );
}
