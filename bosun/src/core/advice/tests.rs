use super::*;

const USECASES: &str = r#"
topics = ["security", "performance"]
[[usecase]]
id = "any"
when = "You change anything."
always = true
[[usecase]]
id = "rust"
when = "You write Rust."
paths = ["**/*.rs"]
[[usecase]]
id = "public-http"
when = "You serve HTTP routes."
"#;

const SOURCES: &str = r#"
[[source]]
id = "owasp"
title = "OWASP"
url = "https://example.org/a"
checked = "2026-12-01"
"#;

fn rule(id: &str, applies: &str) -> String {
    format!(
        "[[rule]]\nid = \"{id}\"\nlevel = \"must\"\napplies = [{applies}]\nrule = \"Do {id}.\"\nwhy = \"Because.\"\nsources = [\"owasp#A01\"]\nreviewed = \"2026-12-02\"\ncheck = {{ kind = \"review\" }}\n"
    )
}

fn index_of(security: &str, performance: &str) -> Index {
    let mut ix = Index::new(USECASES).unwrap();
    for (topic, rules, sources) in [
        ("security", security, SOURCES),
        ("performance", performance, ""),
    ] {
        ix.add_topic(TopicFiles {
            topic: topic.into(),
            sources: sources.into(),
            rules: vec![("a.toml".into(), rules.into())],
            short: "Short line.\n".into(),
        })
        .unwrap();
    }
    ix.stamp();
    ix
}

fn sample() -> Index {
    let sec = [
        rule("SEC-HTTP-002", "\"public-http\", \"rust\""),
        rule("SEC-HTTP-001", "\"rust\""),
        rule("SEC-ANY-001", "\"any\""),
    ]
    .concat();
    let perf = rule("PERF-ANY-001", "\"any\"").replace("sources = [\"owasp#A01\"]\n", "");
    index_of(&sec, &perf)
}

fn ids(rules: &[&Rule]) -> Vec<String> {
    rules.iter().map(|r| r.id.clone()).collect()
}

fn strings(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[test]
fn loads_rules_with_topic_and_defaults() {
    let ix = sample();
    assert_eq!(ix.topics, ["security", "performance"]);
    assert_eq!(ix.rules.len(), 4);
    assert_eq!(ix.rules[0].topic, "security");
    assert_eq!(ix.rules[0].status, "active");
    assert!(ix.rules[0].stacks.is_empty());
    assert_eq!(ix.sources[0].topic, "security");
    assert_eq!(validate(&ix), Vec::<String>::new());
}

#[test]
fn version_is_newest_reviewed_and_hash() {
    let ix = sample();
    let (date, hash) = ix.version.split_once('.').unwrap();
    assert_eq!(date, "2026-12-02");
    assert_eq!(hash.len(), 8);
    assert_eq!(ix.version, sample().version);
}

#[test]
fn each_validation_failure_is_reported() {
    let good = rule("SEC-ANY-001", "\"any\"");
    let with = |from: &str, to: &str| {
        assert!(good.contains(from), "{from}");
        good.replace(from, to)
    };
    let check = "check = { kind = \"review\" }";
    let many: String = (1..=13)
        .map(|i| rule(&format!("SEC-ANY-{i:03}"), "\"any\""))
        .collect();
    let cases: Vec<(String, &str)> = vec![
        (with("SEC-ANY-001", "SEC-any-1"), "id format"),
        (with("SEC-ANY-001", "PERF-ANY-001"), "id format"),
        (good.repeat(2), "duplicate rule id"),
        (with("[\"any\"]", "[]"), "applies is empty"),
        (with("[\"any\"]", "[\"nope\"]"), "unknown use case"),
        (with("owasp#A01", "nope#A01"), "unknown source"),
        (with("2026-12-02", "2026-13-02"), "reviewed"),
        (with("Do SEC-ANY-001.", &"x".repeat(221)), "rule is longer"),
        (with("Because.", &"x".repeat(161)), "why is longer"),
        (with("\"must\"", "\"may\""), "level"),
        (
            with(check, &format!("{check}\nstatus = \"gone\"")),
            "status",
        ),
        (
            with(check, "check = { kind = \"lint\", tool = \"clippy\" }"),
            "lint check needs",
        ),
        (
            with(check, "check = { kind = \"budget\", metric = \"a\" }"),
            "budget check needs",
        ),
        (
            with(check, "check = { kind = \"evidence\" }"),
            "evidence check needs",
        ),
        (
            with(check, "check = { kind = \"config\", pattern = \"a\" }"),
            "config check needs",
        ),
        (
            with(check, "check = { kind = \"config\", file = \"a\" }"),
            "exactly one of",
        ),
        (
            with(
                check,
                "check = { kind = \"config\", file = \"a\", pattern = \"a\", absent = \"b\" }",
            ),
            "exactly one of",
        ),
        (
            with(
                check,
                "check = { kind = \"config\", file = \"a\", key = \"k\" }",
            ),
            "one of equals, min, exists",
        ),
        (many, "active must rules"),
    ];
    for (rules, want) in cases {
        let got = validate(&index_of(&rules, ""));
        assert!(
            got.iter().any(|p| p.contains(want)),
            "want `{want}` in {got:?}"
        );
    }
}

#[test]
fn use_case_source_short_and_size_failures() {
    let mut ix = sample();
    ix.usecases[1].when = "Write Rust.".into();
    ix.usecases.push(ix.usecases[0].clone());
    ix.usecases[2].when = format!("You {}", "x".repeat(120));
    ix.sources.push(ix.sources[0].clone());
    ix.sources[0].checked = "yesterday".into();
    ix.short.insert("security".into(), "a\n".repeat(26));
    let mut big = ix.rules[0].clone();
    big.status = "active".into();
    big.level = "should".into();
    for i in 100..400 {
        big.id = format!("SEC-BIG-{i}");
        big.rule = "x".repeat(200);
        ix.rules.push(big.clone());
    }
    let got = validate(&ix).join("\n");
    for want in [
        "start with \"You\"",
        "duplicate use case",
        "when is longer",
        "duplicate source",
        "checked",
        "short.md",
        "48 KiB",
    ] {
        assert!(got.contains(want), "want `{want}` in {got}");
    }
}

#[test]
fn selection() {
    let ix = sample();
    let none = RepoConfig::default();
    assert_eq!(selected_usecases(&ix, &none, &[]), ["any"]);
    assert_eq!(
        selected_usecases(&ix, &none, &strings(&["src/a.rs"])),
        ["any", "rust"]
    );
    assert_eq!(active_usecases(&ix, &none, &[]), ["any"]);
    assert_eq!(
        active_usecases(&ix, &none, &strings(&["a.rs"])),
        ["any", "rust"]
    );
    let cfg = parse_repo_config("[use]\npublic-http = [\"hoard/**\"]\n").unwrap();
    assert_eq!(active_usecases(&ix, &cfg, &[]), ["any", "public-http"]);
    assert_eq!(
        selected_usecases(&ix, &cfg, &strings(&["hoard/x"])),
        ["any", "public-http"]
    );
    assert_eq!(selected_usecases(&ix, &cfg, &strings(&["x"])), ["any"]);
}

#[test]
fn repo_config_parses_and_refuses_bad_globs() {
    let cfg = parse_repo_config(
        "[budget]\njs = 9\n[[waiver]]\nrule = \"SEC-A-001\"\nreason = \"upstream\"\nexpires = \"2027-01-01\"\n",
    )
    .unwrap();
    assert_eq!(cfg.budget["js"].as_u64(), Some(9));
    assert_eq!(cfg.waivers[0].rule, "SEC-A-001");
    assert!(cfg.waivers[0].paths.is_empty());
    assert!(parse_repo_config("[use]\nrust = [\"../x\"]\n").is_err());
}

#[test]
fn rules_are_ordered_and_deduped() {
    let ix = sample();
    let all = strings(&["public-http", "rust", "any"]);
    assert_eq!(
        ids(&rules_for(&ix, &all, None, false)),
        [
            "SEC-ANY-001",
            "SEC-HTTP-001",
            "SEC-HTTP-002",
            "PERF-ANY-001"
        ]
    );
    assert_eq!(
        ids(&rules_for(&ix, &all, Some("performance"), true)),
        ["PERF-ANY-001"]
    );
    let mut ix = ix;
    ix.rules[0].status = "retired".into();
    ix.rules[1].level = "should".into();
    assert_eq!(
        ids(&rules_for(&ix, &all, Some("security"), true)),
        ["SEC-ANY-001"]
    );
}

#[test]
fn render_is_deterministic_and_golden() {
    let ix = sample();
    let md = render_topic_md(&ix, "security");
    assert_eq!(md, render_topic_md(&sample(), "security"));
    assert_eq!(render_json(&ix), render_json(&sample()));
    assert!(md.starts_with(&format!(
        "<!-- Generated by `bosun advice build` from advice/security. Do not edit.\n     Canonical: https://keelstack.dev/security.md  Version: {} -->\n# Security rules for agents\n",
        ix.version
    )));
    assert!(md.contains(
        "\n- **SEC-ANY-001** MUST. Do SEC-ANY-001. Why: Because. Check: review. Source: owasp#A01\n"
    ));
    assert_eq!(md.matches("**SEC-HTTP-002**").count(), 2);
    let at = |s: &str| md.find(s).unwrap_or_else(|| panic!("{s}"));
    assert!(at("## How to use this file") < at("## Use cases"));
    assert!(at("## any:") < at("## rust:"));
    assert!(at("## rust:") < at("## public-http:"));
    assert!(at("## public-http:") < at("## Short version"));
    assert!(at("Short line.") < at("## Sources"));
    let perf = render_topic_md(&ix, "performance");
    assert!(perf.contains("Check: review.\n"));
    assert!(!perf.contains("## rust:"));
    let index = render_index_md(&ix);
    assert!(index.contains("https://keelstack.dev/security.md"));
    assert!(index.contains("| public-http | You serve HTTP routes. |"));
    let json = render_json(&ix);
    assert!(json.ends_with("}\n"));
    let back: Index = serde_json::from_str(&json).unwrap();
    assert_eq!(render_json(&back), json);
}

#[test]
fn embedded_copy_parses() {
    assert!(!embedded().unwrap().usecases.is_empty());
}

#[test]
fn exclude_is_a_config_field_only() {
    let good = rule("SEC-ANY-001", "\"any\"");
    let review = "check = { kind = \"review\" }";
    let add = |check: &str| {
        let mut ix = Index::new(USECASES).unwrap();
        ix.add_topic(TopicFiles {
            topic: "security".into(),
            sources: SOURCES.into(),
            rules: vec![("a.toml".into(), good.replace(review, check))],
            short: String::new(),
        })
        .map(|()| ix)
    };
    let e = add("check = { kind = \"review\", exclude = [\"a\"] }").unwrap_err();
    assert!(e.contains("SEC-ANY-001") && e.contains("exclude"), "{e}");
    let config =
        "check = { kind = \"config\", file = \"a\", absent = \"b\", exclude = [\"x/**\"] }";
    let ix = add(config).unwrap();
    assert_eq!(validate(&ix), Vec::<String>::new());
    assert!(render_json(&ix).contains("\"exclude\""));
    let ix = add(&config.replace("x/**", "a**b[")).unwrap();
    assert_eq!(validate(&ix).len(), 1, "{:?}", validate(&ix));
}

#[test]
fn repo_config_rejects_unknown_fields() {
    for bad in [
        "[uses]\nany = []\n",
        "waivers = []\n",
        "[[waiver]]\nrule = \"R\"\nexpire = \"2027-01-01\"\n",
    ] {
        let e = parse_repo_config(bad).unwrap_err();
        assert!(e.contains("unknown field"), "{bad}: {e}");
    }
}
