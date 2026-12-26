//! Guard for the org convention: `ci-ok` needs every other job of ci.yml, runs `if: always()`,
//! and checks each needed job's result.

use std::fs;

/// Job ids: lines indented by exactly two spaces under `jobs:` that end with `:`.
fn job_ids(yaml: &str) -> Vec<String> {
    let mut in_jobs = false;
    let mut ids = Vec::new();
    for line in yaml.lines() {
        if line == "jobs:" {
            in_jobs = true;
            continue;
        }
        if in_jobs && !line.starts_with(' ') && !line.is_empty() && !line.starts_with('#') {
            break;
        }
        if in_jobs
            && line.starts_with("  ")
            && !line.starts_with("   ")
            && !line.trim_start().starts_with('#')
            && line.trim_end().ends_with(':')
        {
            ids.push(line.trim().trim_end_matches(':').to_string());
        }
    }
    ids
}

#[test]
fn ci_ok_needs_every_job() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/ci.yml");
    let yaml = fs::read_to_string(path).unwrap();
    let ids = job_ids(&yaml);
    assert!(
        ids.contains(&"ci-ok".to_string()),
        "no ci-ok job in {ids:?}"
    );
    assert!(ids.len() >= 2, "ci-ok aggregates nothing: {ids:?}");
    let ci_ok = &yaml[yaml.find("\n  ci-ok:").unwrap()..];
    let needs_line = ci_ok
        .lines()
        .find(|l| l.trim_start().starts_with("needs:"))
        .expect("ci-ok has needs:");
    assert!(
        ci_ok.contains("if: always()"),
        "ci-ok must run if: always()"
    );
    for id in ids.iter().filter(|id| *id != "ci-ok") {
        assert!(
            needs_line.contains(id.as_str()),
            "ci-ok does not need job `{id}`: {needs_line}"
        );
    }
    // The monorepo's ci-ok checks every needed job's result at once: all of `needs` (as JSON)
    // must be success, or skipped for a folder CI did not need to run (bosun spec §9); `detect`,
    // which decides that, must succeed.
    assert!(
        ci_ok.contains("NEEDS: ${{ toJSON(needs) }}"),
        "ci-ok does not read every needed job's result"
    );
    assert!(
        ci_ok.contains(
            r#"[to_entries[] | select(.value.result != "success" and .value.result != "skipped") | .key]"#
        ),
        "ci-ok does not fail on a needed job that neither succeeded nor was skipped"
    );
    assert!(
        ci_ok.contains(r#"test "$(echo "$NEEDS" | jq -r '.detect.result')" = success"#),
        "ci-ok does not check the result of `detect`"
    );
}

/// The `run:` scripts of a workflow: the `run:` line and its indented block.
fn run_scripts(yaml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lines: Vec<&str> = yaml.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("run:").or_else(|| t.strip_prefix("- run:")) else {
            continue;
        };
        let indent = line.len() - t.len();
        let mut script = rest.to_string();
        for next in &lines[i + 1..] {
            let ni = next.len() - next.trim_start().len();
            if !next.trim().is_empty() && ni <= indent {
                break;
            }
            script.push('\n');
            script.push_str(next);
        }
        out.push(script);
    }
    out
}

#[test]
fn risk_judges_from_the_base_and_never_runs_pr_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/risk.yml");
    let yaml = fs::read_to_string(path).unwrap();
    assert!(yaml.contains("\n  pull_request_target:\n"), "{yaml}");
    assert!(
        !yaml.contains("\n  pull_request:\n"),
        "pull_request runs the PR's workflow copy"
    );
    assert!(
        yaml.contains("  issue_comment:\n    types: [created]"),
        "{yaml}"
    );
    assert!(yaml.contains("contains(github.event.comment.body, '/bosun approve')"));
    // Every checkout is the base commit (or the default branch on a comment).
    let refs: Vec<&str> = yaml
        .lines()
        .filter(|l| l.trim_start().starts_with("ref:"))
        .collect();
    assert_eq!(
        refs,
        ["          ref: ${{ github.event.pull_request.base.sha || github.sha }}"],
        "{yaml}"
    );
    assert_eq!(
        yaml.matches("actions/checkout@").count(),
        1,
        "one checkout only"
    );
    assert!(
        yaml.contains("persist-credentials: false"),
        "the token must not stay in .git"
    );
    assert_eq!(
        yaml.matches("permissions:").count(),
        1,
        "no job-level permissions"
    );
    // `head.sha` appears only in the relay's jq equality filter, never in a checkout `ref:`.
    let relay_filter = ".head.sha == env.HEAD_SHA";
    assert_eq!(
        yaml.matches(relay_filter).count(),
        1,
        "one jq head-sha filter"
    );
    let without_filter = yaml.replace(relay_filter, "");
    for bad in [
        "head.sha",
        "head.ref",
        "head_ref",
        "refs/pull",
        "merge_commit_sha",
    ] {
        assert!(!without_filter.contains(bad), "risk.yml mentions {bad}");
    }
    for l in yaml.lines().filter(|l| l.trim_start().starts_with("ref:")) {
        assert!(!l.contains("head"), "checkout ref names a head: {l}");
    }
    // No expression in a script: event data goes through env.
    let scripts = run_scripts(&yaml);
    assert!(!scripts.is_empty());
    for s in &scripts {
        assert!(!s.contains("${{"), "expression in a run script: {s}");
    }
    let perms = &yaml[yaml.find("\npermissions:\n").unwrap()..yaml.find("\njobs:").unwrap()];
    let granted: Vec<&str> = perms
        .lines()
        .skip(2)
        .filter(|l| l.starts_with("  "))
        .collect();
    assert_eq!(
        granted,
        [
            "  contents: read",
            "  issues: read",
            "  pull-requests: write",
            "  statuses: write"
        ]
    );
    assert!(
        yaml.contains("PR: ${{ github.event.pull_request.number || github.event.issue.number }}")
    );
    // Other comments must not cancel the run that judges a new head.
    assert!(yaml.contains("&& github.run_id || 'judge'"), "{yaml}");
    builds_bosun_from_the_checkout(&yaml);
}

/// The gate workflows (risk, verdict, review, main-open, main-health) build bosun from the
/// workspace at the commit they checked out (the base or the default branch, never the PR head):
/// no release reads the monorepo's `[[folders]]` config yet (`.bosun/version` is `unreleased`,
/// tests/pinned_config.rs). One build, in a step `build bosun` that fails the job when the build
/// fails (fail closed, no continue-on-error), and no fallback to a released bosun.
fn builds_bosun_from_the_checkout(yaml: &str) {
    let builds: Vec<&str> = yaml.lines().filter(|l| l.contains("cargo build")).collect();
    assert_eq!(builds.len(), 1, "{yaml}");
    assert!(
        builds[0].contains("cargo build --release --locked -p keel-bosun --bin bosun"),
        "{}",
        builds[0]
    );
    let step = build_step(yaml);
    assert!(!step.contains("continue-on-error"), "{step}");
    assert!(
        step.contains("exit 1"),
        "a failed build must fail the job: {step}"
    );
    for line in yaml.lines().map(code_of) {
        for bad in [
            ".bosun/version",
            "@keelstackhq/bosun",
            "npm install",
            "releases/download",
            "gh release download",
        ] {
            assert!(!line.contains(bad), "a released bosun ({bad}): {line}");
        }
    }
    let runs: Vec<String> = run_scripts(yaml)
        .into_iter()
        .filter(|s| s.contains("bosun ") && !s.contains("cargo build"))
        .collect();
    assert!(!runs.is_empty(), "{yaml}");
    for r in &runs {
        assert!(r.contains("./target/release/bosun "), "{r}");
    }
}

/// The text of the step named `build bosun`.
fn build_step(yaml: &str) -> &str {
    let at = yaml
        .find("      - name: build bosun\n")
        .unwrap_or_else(|| panic!("no build bosun step: {yaml}"));
    let rest = &yaml[at..];
    let end = rest[1..].find("\n      - ").map_or(rest.len(), |i| i + 2);
    &rest[..end]
}

#[test]
fn verdict_runs_main_code_on_verdict_comments_only() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/verdict.yml"
    );
    let yaml = fs::read_to_string(path).unwrap();
    let triggers = &yaml[yaml.find("\non:\n").unwrap()..yaml.find("\npermissions:").unwrap()];
    assert!(
        triggers.contains("  issue_comment:\n    types: [created]"),
        "{triggers}"
    );
    for other in ["pull_request", "workflow_run", "push"] {
        assert!(
            !triggers.contains(other),
            "verdict.yml must not run on {other}"
        );
    }
    assert!(yaml.contains("contains(github.event.comment.body, '<!-- bosun:verdict -->')"));
    // A trusted bot's verdict carries no marker (spec §7): job if: and concurrency.
    // The fence keeps bosun's own record comments (App token, "head_sha", no fence) out of it.
    let bot = "(github.event.comment.user.type == 'Bot' && contains(github.event.comment.body, '\"head_sha\"') && contains(github.event.comment.body, '```json'))";
    assert_eq!(yaml.matches(bot).count(), 2, "{yaml}");
    builds_bosun_from_the_checkout(&yaml);
    let refs: Vec<&str> = yaml
        .lines()
        .filter(|l| l.trim_start().starts_with("ref:"))
        .collect();
    assert_eq!(refs, ["          ref: ${{ github.sha }}"], "{yaml}");
    assert_eq!(yaml.matches("actions/checkout@").count(), 1);
    assert!(yaml.contains("persist-credentials: false"));
    for bad in [
        "head.sha",
        "head.ref",
        "head_ref",
        "refs/pull",
        "merge_commit_sha",
    ] {
        assert!(!yaml.contains(bad), "verdict.yml mentions {bad}");
    }
    let scripts = run_scripts(&yaml);
    assert!(!scripts.is_empty());
    for s in &scripts {
        assert!(!s.contains("${{"), "expression in a run script: {s}");
    }
    assert_eq!(yaml.matches("permissions:").count(), 1);
    let perms = &yaml[yaml.find("\npermissions:\n").unwrap()..yaml.find("\njobs:").unwrap()];
    let granted: Vec<&str> = perms
        .lines()
        .skip(2)
        .filter(|l| l.starts_with("  "))
        .collect();
    assert_eq!(
        granted,
        [
            "  contents: read",
            "  issues: write",
            "  pull-requests: write",
            "  statuses: write"
        ]
    );
    assert!(yaml.contains("COMMENT: ${{ github.event.comment.id }}"));
    // After the verdict, risk-check judges the PR again (spec section 8): the verdict record
    // starts no workflow. Exit 5 is the verdict; other failures fail the job.
    assert!(
        yaml.contains("PR: ${{ github.event.issue.number }}"),
        "{yaml}"
    );
    let apply = yaml.find("bosun verdict apply \"$COMMENT\"").unwrap();
    let again = yaml
        .find("./target/release/bosun risk-check \"$PR\" || rc=$?")
        .unwrap();
    assert!(apply < again, "risk-check must run after verdict apply");
    assert!(
        yaml.contains("[ \"$rc\" = 0 ] || [ \"$rc\" = 5 ]"),
        "{yaml}"
    );
    // Other comments must not replace a pending verdict run.
    assert!(yaml.contains("&& github.run_id || 'apply'"), "{yaml}");
    assert!(yaml.contains("cancel-in-progress: false"));
}

#[test]
fn release_runs_only_on_main_merges_and_never_puts_event_data_in_a_script() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/release.yml"
    );
    let yaml = fs::read_to_string(path).unwrap();
    // Only a closed PR to main (the plan job goes on for a merged one only) or a manual run: no
    // comment, push of another branch or pull_request_target reaches publish rights.
    let triggers = &yaml[yaml.find("\non:\n").unwrap()..yaml.find("\npermissions:").unwrap()];
    assert!(
        triggers
            .trim()
            .starts_with("on:\n  pull_request:\n    types: [closed]\n    branches: [main]\n  workflow_dispatch:\n"),
        "{triggers}"
    );
    assert_eq!(
        events(&yaml),
        ["pull_request", "workflow_dispatch"],
        "{triggers}"
    );
    // Nothing by default; each job names what it needs.
    assert!(yaml.contains("\npermissions: {}\n"), "{yaml}");
    let (jobs, _) = jobs_of(&yaml);
    let job = |id: &str| &jobs.iter().find(|(j, _)| j == id).unwrap().1;
    let plan_if = job("plan")
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("if:"))
        .take(3)
        .collect::<String>();
    assert!(
        plan_if.contains(
            "github.event_name == 'workflow_dispatch' || github.event.pull_request.merged == true"
        ),
        "{plan_if}"
    );
    for (id, body) in &jobs {
        let grants: Vec<String> = body
            .lines()
            .map(|l| {
                l.split(" #")
                    .next()
                    .unwrap_or(l)
                    .split_whitespace()
                    .collect::<String>()
            })
            .filter(|t| {
                t.ends_with(":write")
                    || t.contains("write-all")
                    || t.contains(":write,")
                    || t.contains(":write}")
            })
            .collect();
        if grants.is_empty() {
            continue;
        }
        if id == "dispatch" {
            // A PR run only starts the real run on main: actions: write and nothing else.
            assert_eq!(grants, ["actions:write"], "{id}");
            assert!(body.contains("if: github.event_name == 'pull_request' && needs.plan.outputs.release == 'true'"), "{body}");
            assert!(environment_of(body).is_none(), "{body}");
            continue;
        }
        if id == "site" {
            // Starts deploy-site.yml on main after the release: actions: write and nothing else.
            assert_eq!(grants, ["actions:write"], "{id}");
            assert!(environment_of(body).is_none(), "{body}");
            assert!(!reads_a_secret(body), "{body}");
            assert!(
                body.contains(
                    "github.event_name == 'workflow_dispatch' && needs.plan.outputs.release == 'true'"
                ),
                "{id} must run on the dispatched run only: {body}"
            );
            continue;
        }
        if id == "draft" {
            // The draft release: contents: write, no environment, no dependency code.
            assert_eq!(grants, ["contents:write"], "{id}");
            assert!(environment_of(body).is_none(), "{body}");
            assert!(
                body.contains(
                    "github.event_name == 'workflow_dispatch' && needs.plan.outputs.release == 'true'"
                ),
                "{id} must run on the dispatched run only: {body}"
            );
            continue;
        }
        assert!(
            ["publish", "release"].contains(&id.as_str()),
            "job `{id}` grants {grants:?}"
        );
        if id == "release" {
            // The tag job holds the deploy key and runs no dependency code: no toolchain or
            // package manager anywhere in it.
            let code: String = body
                .lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n");
            for banned in [
                "cargo ",
                "npm ",
                "pnpm",
                "rust-toolchain",
                "hoist release publish",
            ] {
                assert!(
                    !code.contains(banned),
                    "job release runs `{banned}` next to the tag key"
                );
            }
        }
        let want = if id == "publish" {
            "release"
        } else {
            "release-tags"
        };
        assert_eq!(environment_of(body).as_deref(), Some(want), "{id}");
        assert!(
            body.contains(
                "github.event_name == 'workflow_dispatch' && needs.plan.outputs.release == 'true'"
            ),
            "{id} must run on the dispatched run only: {body}"
        );
    }
    assert!(!reads_a_secret(job("plan")), "{}", job("plan"));
    // Event data reaches scripts through env only.
    for s in run_scripts(&yaml) {
        for bad in ["github.event", "head_ref", "github.actor", "inputs."] {
            assert!(!s.contains(bad), "run script uses {bad}: {s}");
        }
    }
}

#[test]
fn review_runs_base_code_with_the_secret_and_skips_without_review_ci() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/review.yml"
    );
    let yaml = fs::read_to_string(path).unwrap();
    let triggers = &yaml[yaml.find("\non:\n").unwrap()..yaml.find("\nconcurrency:").unwrap()];
    assert!(
        triggers.contains("\n  pull_request_target:\n"),
        "{triggers}"
    );
    for other in [
        "pull_request:",
        "pull_request_review",
        "issue_comment",
        "workflow_run",
        "push",
    ] {
        assert!(
            !triggers.contains(other),
            "review.yml must not run on {other}"
        );
    }
    // One checkout in each job that builds bosun, of the base commit, without a stored token.
    let refs: Vec<&str> = yaml
        .lines()
        .filter(|l| l.trim_start().starts_with("ref:"))
        .collect();
    assert_eq!(
        refs, ["          ref: ${{ github.event.pull_request.base.sha }}"; 2],
        "{yaml}"
    );
    assert_eq!(yaml.matches("actions/checkout@").count(), 2);
    assert_eq!(yaml.matches("persist-credentials: false").count(), 2);
    // The head sha appears once: data for the record step, which compares it, never a ref.
    let head = "          HEAD: ${{ github.event.pull_request.head.sha }}\n";
    assert_eq!(yaml.matches(head).count(), 1, "{yaml}");
    for bad in [
        "head.sha",
        "head.ref",
        "head_ref",
        "refs/pull",
        "merge_commit_sha",
        "/head",
        "git fetch",
    ] {
        // rust-cache's `save-if` names refs/heads/main, not a PR ref.
        let text = yaml
            .replace("${{ github.ref == 'refs/heads/main' }}", "")
            .replace(head, "");
        assert!(!text.contains(bad), "review.yml mentions {bad}");
    }
    // Unless review CI is switched off, non-draft, same-repo PRs by people (no bot): exactly these.
    // On every job; `post` also runs after a failed review (a red gate), not after a cancel.
    let (jobs, _) = jobs_of(&yaml);
    let ids: Vec<&str> = jobs.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["preflight", "review", "post"]);
    for (id, job) in &jobs {
        let cond = job[job.find("    if: >-\n").unwrap()..].lines().skip(1);
        let mut terms: Vec<&str> = cond
            .take_while(|l| l.starts_with("      "))
            .map(|l| l.trim().trim_end_matches(" &&"))
            .collect();
        if id == "post" {
            assert_eq!(
                terms.drain(..3).collect::<Vec<_>>(),
                [
                    "!cancelled()",
                    "needs.preflight.result == 'success'",
                    "needs.review.outputs.no_key != 'true'"
                ]
            );
        }
        assert_eq!(
            terms,
            [
                "vars.BOSUN_REVIEW_CI != 'false'",
                "github.event.pull_request.draft == false",
                "github.event.pull_request.head.repo.full_name == github.repository",
                "github.event.pull_request.user.type != 'Bot'",
            ],
            "{id}"
        );
    }
    // The key lives in an environment limited to main.
    assert!(jobs[1].1.contains("\n    environment: review\n"), "{yaml}");
    // No job gets a scope by default; the review job writes only issues (the spend record).
    assert!(yaml.contains("\npermissions: {}\n"), "{yaml}");
    assert_eq!(yaml.matches("permissions:").count(), 4);
    assert!(jobs[0].1.contains("    permissions: {}\n"));
    let granted = |job: &str| -> Vec<String> {
        let rest = &job[job.find("    permissions:\n").unwrap()..];
        let lines = rest.lines().skip(1);
        let scopes = lines.take_while(|l| l.starts_with("      "));
        scopes.map(|l| l.trim().to_string()).collect()
    };
    assert_eq!(
        granted(&jobs[1].1),
        [
            "checks: read",
            "contents: read",
            "issues: write",
            "pull-requests: read",
            "statuses: read"
        ]
    );
    assert_eq!(
        granted(&jobs[2].1),
        [
            "contents: read",
            "issues: write",
            "pull-requests: write",
            "statuses: write"
        ]
    );
    // The key appears once, in the env of the step that runs review-ci, and once as a yes or no.
    assert_eq!(yaml.matches("secrets.ANTHROPIC").count(), 2, "{yaml}");
    // Without a key only the first step runs: nothing is checked out or built.
    let steps: Vec<&str> = jobs[1].1.split("\n      - ").skip(1).collect();
    assert!(steps[0].contains("KEY_SET: ${{ secrets.ANTHROPIC_API_KEY != '' }}"));
    for step in &steps[1..] {
        let cond = step.lines().find(|l| l.starts_with("        if: "));
        let cond = cond.unwrap_or_else(|| panic!("no condition: {step}"));
        assert!(
            cond.contains("steps.key.outputs.no_key != 'true'"),
            "{cond}"
        );
    }
    let step = &jobs[1].1[jobs[1].1.find("- name: bosun review-ci\n").unwrap()..];
    let step = &step[..step.find("\n      - ").unwrap()];
    assert!(step.contains("ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}"));
    let scripts = run_scripts(&yaml);
    assert!(!scripts.is_empty());
    for s in &scripts {
        assert!(!s.contains("${{"), "expression in a run script: {s}");
    }
    // Without review CI the job does not run: no status at all, never a success; with it,
    // review-ci posts the status, and nothing else posts one.
    let review: Vec<&String> = scripts
        .iter()
        .filter(|s| s.contains("review-ci \"$PR\""))
        .collect();
    assert_eq!(review.len(), 2, "one reviews, one records");
    for bad in ["statuses", "curl", "gh ", "verdict post", "verdict comment"] {
        assert!(
            !scripts.iter().any(|s| s.contains(bad)),
            "only review-ci posts: {bad}"
        );
    }
    // Both jobs build the same way (`the_build_step_fails_closed` runs the first).
    for (_, job) in &jobs[1..] {
        builds_bosun_from_the_checkout(job);
    }
    let build = |i: usize| run_scripts(build_step(&jobs[i].1)).remove(0);
    assert_eq!(build(1), build(2));
}

fn ci_yaml() -> String {
    fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/ci.yml"
    ))
    .unwrap()
}

/// The key check of review.yml, run under bash: `no_key` is set only when the key is missing.
#[test]
fn the_review_key_check_skips_only_without_a_key() {
    let yaml = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/review.yml"
    ))
    .unwrap();
    let scripts = run_scripts(&yaml);
    let script = scripts.iter().find(|s| s.contains("KEY_SET")).unwrap();
    let script = script.trim_start().trim_start_matches('|');
    let dir = tempfile::tempdir().unwrap();
    for (set, want) in [
        ("true", ""),
        ("false", "no_key=true\n"),
        ("", "no_key=true\n"),
    ] {
        let out = dir.path().join(format!("out-{set}"));
        fs::write(&out, "").unwrap();
        let Ok(run) = std::process::Command::new("bash")
            .args(["-e", "-c", script])
            .env("KEY_SET", set)
            .env("GITHUB_OUTPUT", &out)
            .output()
        else {
            eprintln!("bash is missing: skipped");
            return;
        };
        assert!(run.status.success(), "{set}: {run:?}");
        assert_eq!(fs::read_to_string(&out).unwrap(), want, "{set}");
    }
}

/// The `build bosun` step of each gate workflow, run under bash: it fails when cargo fails and
/// passes when cargo passes, so a base whose bosun does not build fails the gate closed.
#[test]
fn the_build_step_fails_closed() {
    if std::process::Command::new("bash")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("bash is missing: skipped");
        return;
    }
    for f in [
        "risk.yml",
        "verdict.yml",
        "review.yml",
        "main-open.yml",
        "main-health.yml",
    ] {
        let path = format!("{}/../.github/workflows/{f}", env!("CARGO_MANIFEST_DIR"));
        let yaml = fs::read_to_string(path).unwrap();
        let step = build_step(&yaml);
        let script: String = run_scripts(step)
            .remove(0)
            .lines()
            .skip(1)
            .map(|l| format!("{}\n", l.get(10..).unwrap_or("")))
            .collect();
        for (cargo_ok, ok) in [(false, false), (true, true)] {
            let bin = tempfile::tempdir().unwrap();
            let cargo = bin.path().join("cargo");
            let exit = if cargo_ok { 0 } else { 101 };
            fs::write(&cargo, format!("#!/bin/sh\nexit {exit}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
            let path = format!(
                "{}:{}",
                bin.path().display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let out = std::process::Command::new("bash")
                .args(["-e", "-c", &script])
                .env("PATH", path)
                .output()
                .unwrap();
            assert_eq!(
                out.status.success(),
                ok,
                "{f}, cargo ok {cargo_ok}: {out:?}"
            );
            if !ok {
                assert!(
                    String::from_utf8_lossy(&out.stdout).contains("::error::"),
                    "{f}: {out:?}"
                );
            }
        }
    }
}

#[test]
fn main_open_judges_from_the_base_and_never_runs_pr_code() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/main-open.yml"
    );
    let yaml = fs::read_to_string(path).unwrap();
    assert!(yaml.contains("\n  pull_request_target:\n"), "{yaml}");
    assert!(!yaml.contains("\n  pull_request:\n"));
    let refs: Vec<&str> = yaml
        .lines()
        .filter(|l| l.trim_start().starts_with("ref:"))
        .collect();
    assert_eq!(
        refs,
        ["          ref: ${{ github.event.pull_request.base.sha }}"],
        "{yaml}"
    );
    assert_eq!(yaml.matches("actions/checkout@").count(), 1);
    assert!(yaml.contains("persist-credentials: false"));
    for bad in ["head.ref", "head_ref", "refs/pull", "merge_commit_sha"] {
        assert!(!yaml.contains(bad), "main-open.yml mentions {bad}");
    }
    // The head sha never appears: bosun reads the PR through the API and posts the status.
    assert!(
        !yaml.contains("head.sha"),
        "main-open.yml mentions head.sha"
    );
    assert!(job_ids(&yaml) == ["judge"], "{:?}", job_ids(&yaml));
    builds_bosun_from_the_checkout(&yaml);
    let scripts = run_scripts(&yaml);
    assert!(
        scripts
            .iter()
            .any(|s| s.contains("bosun gate main-open --pr \"$PR\"")),
        "{scripts:?}"
    );
    // No fallback status: a base whose bosun does not build fails the job, and main-open stays
    // unset (a required check that is missing blocks the merge).
    assert!(
        !scripts.iter().any(|s| s.contains("statuses/")),
        "only bosun posts the main-open status"
    );
    for s in &scripts {
        assert!(!s.contains("${{"), "expression in a run script: {s}");
    }
    assert_eq!(yaml.matches("permissions:").count(), 1);
    let perms = &yaml[yaml.find("\npermissions:\n").unwrap()..yaml.find("\njobs:").unwrap()];
    let granted: Vec<&str> = perms
        .lines()
        .skip(2)
        .filter(|l| l.starts_with("  "))
        .collect();
    assert_eq!(
        granted,
        [
            "  contents: read",
            "  issues: read",
            "  pull-requests: read",
            "  statuses: write"
        ]
    );
    assert!(yaml.contains("cancel-in-progress: true"));
}

#[test]
fn main_health_reports_with_bosun_built_from_the_default_branch() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/main-health.yml"
    );
    let yaml = fs::read_to_string(path).unwrap();
    let report = &yaml[yaml.find("\n  report:\n").unwrap()..];
    // The nightly job runs repo code: read-only token, not persisted.
    let nightly = &yaml[yaml.find("\n  nightly:\n").unwrap()..yaml.find("\n  report:\n").unwrap()];
    assert!(
        nightly.contains("    permissions:\n      contents: read\n    steps:"),
        "{nightly}"
    );
    assert!(nightly.contains("persist-credentials: false"), "{nightly}");
    assert!(report.contains("always()"));
    assert!(report.contains("github.event.workflow_run.event == 'push'"));
    assert!(
        report.contains("github.event.workflow_run.head_repository.full_name == github.repository")
    );
    assert!(report.contains("persist-credentials: false"));
    assert!(report.contains("ref: ${{ github.sha }}"));
    builds_bosun_from_the_checkout(report);
    let scripts = run_scripts(report);
    assert!(
        scripts
            .iter()
            .any(|s| s.contains("bosun main-health --result \"$RESULT\" --run-url \"$RUN_URL\"")),
        "{scripts:?}"
    );
    for s in run_scripts(&yaml) {
        assert!(!s.contains("${{"), "expression in a run script: {s}");
    }
    for bad in ["head.sha", "head.ref", "head_ref", "refs/pull"] {
        assert!(!yaml.contains(bad), "main-health.yml mentions {bad}");
    }
    let perms = &yaml[yaml.find("\npermissions:\n").unwrap()..yaml.find("\njobs:").unwrap()];
    let granted: Vec<&str> = perms
        .lines()
        .skip(2)
        .filter(|l| l.starts_with("  ") && !l.trim_start().starts_with('#'))
        .collect();
    assert_eq!(
        granted,
        [
            "  contents: read",
            "  issues: write",
            "  pull-requests: read",
            "  statuses: write"
        ]
    );
    // Weekly: a push to main already runs every gate on all of main (CI minutes).
    assert!(yaml.contains("cron: \"17 3 * * 1\""));
}

#[test]
fn splice_pins_its_version() {
    for (path, yaml) in all_workflows()
        .iter()
        .filter(|(p, _)| !p.contains("/channel/"))
    {
        if yaml.contains("uses: keelstackhq/keelstack/splice/action@") {
            assert!(yaml.contains("          version: \"0.25.0\"\n"), "{path}");
        }
    }
}

/// The text of ci.yml's step that starts at `from`, up to the next step.
fn step_text<'a>(yaml: &'a str, from: &str) -> &'a str {
    let i = yaml.find(from).unwrap_or_else(|| panic!("no {from:?}"));
    let rest = &yaml[i..];
    // The next step, or the comment above it, ends this one.
    let end = rest[1..]
        .match_indices("\n      ")
        .map(|(j, _)| j + 1)
        .find(|&j| rest[j + 1..].starts_with("      - ") || rest[j + 1..].starts_with("      #"))
        .map_or(rest.len(), |j| j + 1);
    &rest[..end]
}

/// CI minutes (docs/ci-minutes.md): `detect` decides which folder jobs run, `ci-ok` aggregates
/// them; a draft starts no job. Job `ci-gates` (bosun's repo-wide gates) builds bosun from the
/// base commit, after the base's config is in place and before anything runs rustc or cargo on
/// the change's files, and runs no PR code: each gate checks the binary's hash first and a failed
/// gate fails the job.
#[test]
fn ci_gates_run_bosun_of_the_base_before_any_pr_code() {
    let yaml = ci_yaml();
    let (jobs, _) = jobs_of(&yaml);
    let ids: Vec<&str> = jobs.iter().map(|(j, _)| j.as_str()).collect();
    assert_eq!(ids.first(), Some(&"detect"), "{ids:?}");
    assert_eq!(ids.last(), Some(&"ci-ok"), "{ids:?}");
    for id in ["ci-repo", "ci-gates", "ci-bosun"] {
        assert!(ids.contains(&id), "no job {id}: {ids:?}");
    }
    let gates = &jobs.iter().find(|(j, _)| j == "ci-gates").unwrap().1;
    let at = |needle: &str| {
        gates
            .find(needle)
            .unwrap_or_else(|| panic!("no {needle:?}"))
    };
    let order = [
        "name: bosun of the base",
        "name: the base's config for the gates",
        "uses: dtolnay/rust-toolchain",
        "uses: Swatinem/rust-cache",
        "name: build bosun (base, workspace)",
        "id: binhash",
        "name: task allow list",
        "name: bosun gates (test-integrity, ci-minutes)",
    ];
    for pair in order.windows(2) {
        assert!(
            at(pair[0]) < at(pair[1]),
            "{} must come before {}",
            pair[0],
            pair[1]
        );
    }
    assert!(gates.contains("        working-directory: ${{ runner.temp }}/base\n        run: cargo build --release --locked -p keel-bosun --bin bosun\n"));
    assert!(gates.contains("git worktree add --detach \"$RUNNER_TEMP/base\" \"$sha\""));
    assert!(gates.contains("cache-bin: \"false\""));
    assert!(gates.contains("save-if: ${{ github.ref == 'refs/heads/main' }}"));
    assert!(gates.contains("          persist-credentials: false\n"));
    // No PR toolchain path, no cargo rustc swap.
    for k in [
        "  RUSTC: rustc\n",
        "  RUSTC_WRAPPER: \"\"\n",
        "  RUSTC_WORKSPACE_WRAPPER: \"\"\n",
        "  CARGO_BUILD_RUSTC_WRAPPER: \"\"\n",
        "  CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER: \"\"\n",
    ] {
        assert!(gates.contains(k), "{k}");
    }
    // rustup's toolchain is pinned over the PR's rust-toolchain.toml, to the same channel.
    let file = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rust-toolchain.toml"
    ))
    .unwrap();
    let channel: toml::Table = file.parse().unwrap();
    let channel = channel["toolchain"]["channel"].as_str().unwrap();
    assert!(
        gates.contains(&format!("  RUSTUP_TOOLCHAIN: \"{channel}\"\n")),
        "RUSTUP_TOOLCHAIN must equal rust-toolchain.toml's channel {channel}"
    );
    assert_eq!(
        gates
            .matches("BOSUN_SHA256: ${{ steps.binhash.outputs.sha256 }}")
            .count(),
        2
    );
    assert!(gates.contains("echo \"$BOSUN_SHA256  $BOSUN\" | sha256sum -c --quiet || { echo \"::error::$BOSUN changed\"; exit 1; }"));
    assert!(gates.contains("for g in test-integrity ci-minutes; do"));
    assert!(gates.contains(
        "\"$BOSUN\" gate \"$g\" \"${scope[@]}\" || { echo \"::error::gate $g failed\"; exit 1; }"
    ));
    assert!(
        !yaml.contains("!cancelled()"),
        "nothing runs after a failure"
    );
    // Drafts: every job but ci-ok skips them at job level (no runner starts); ci-ok keeps
    // always() and fails on a draft (a skipped required check counts as passed).
    let skip = "(github.event_name != 'pull_request' || github.event.pull_request.draft == false)";
    for (id, body) in &jobs {
        let cond = body
            .lines()
            .skip_while(|l| !l.starts_with("    if:"))
            .take(2)
            .collect::<String>();
        if id == "ci-ok" {
            assert!(cond.contains("if: always()"), "{cond}");
        } else {
            assert!(cond.contains(skip), "job {id} runs on a draft: {cond}");
        }
    }
    assert!(yaml.contains("DRAFT: ${{ github.event.pull_request.draft || false }}"));
    assert!(yaml.contains("::error::draft: CI not run, mark ready for review"));
    // No edit, comment or label trigger (D-007): an edit reruns nothing.
    assert_eq!(events(&yaml), ["pull_request", "merge_group", "push"]);
    assert!(yaml.contains("    types: [opened, synchronize, reopened, ready_for_review]\n"));
}

/// The script of the step that puts the base's config over the checkout, dedented, without its
/// comment lines.
fn base_config_script(yaml: &str, from: &str) -> String {
    let script = run_scripts(step_text(yaml, from)).remove(0);
    script
        .lines()
        .skip(1)
        .map(|l| l.get(10..).unwrap_or(""))
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// Before anything runs rustc or cargo, the gates get the base's .bosun/ (gate commands),
/// .cargo/ (aliases, includes, wrappers) and toolchain files: a PR cannot change how its own
/// gates run, however it spells the change (review of #233).
#[test]
fn the_gates_use_the_bases_config() {
    let ours = ci_yaml();
    let channel = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/channel/pieces/core/files/.github/workflows/bosun.yml.jinja"
    ))
    .unwrap();
    let step = "      - if: steps.plan.outputs.work == 'true'\n        name: the base's config for the gates";
    let script = base_config_script(&ours, "      - name: the base's config for the gates");
    // The channel runs the same script after setting BASE for a push without one; its setup-PR
    // test reads the base's .bosun/version, the monorepo's the base's .bosun/bosun.toml.
    let theirs = base_config_script(&channel, step);
    assert_eq!(
        theirs,
        format!(
            "case \"$BASE\" in \"\"|0000000000000000000000000000000000000000) BASE=\"$GITHUB_SHA\";; esac\n{}",
            script
                .replace("$BASE:.bosun/bosun.toml", "$BASE:.bosun/version")
                .replace(
                    "the base has no root .bosun yet",
                    "the base has no .bosun yet"
                )
        ),
        "the channel's step differs from ci.yml's"
    );
    let at = |y: &str, n: &str| y.find(n).unwrap_or_else(|| panic!("no {n:?}"));
    for later in [
        "name: rust toolchain",
        "uses: Swatinem/rust-cache",
        "pnpm install --frozen-lockfile",
        "name: bosun gates",
    ] {
        assert!(at(&channel, step) < at(&channel, later), "{later}");
    }

    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let run = |cmd: &str| {
        let o = std::process::Command::new("bash")
            .args(["-eo", "pipefail", "-c", cmd])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{cmd}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let w = |p: &str, t: &str| {
        let p = d.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    };
    run("git init -q -b main && git config user.email a@b.c && git config user.name n");
    w(".bosun/version", "1.2.3\n");
    w(".bosun/bosun.toml", "project = \"x\"\n");
    w(".bosun/profiles/rust.toml", "deps = \"cargo deny check\"\n");
    w(".cargo/config.toml", "[net]\nretry = 3\n");
    w("rust-toolchain.toml", "[toolchain]\nchannel = \"1.97\"\n");
    w("crates/x/lib.rs", "base\n");
    w("deny.toml", "[licenses]\nallow = [\"MIT\"]\n");
    run("git add -A && git commit -qm base");
    let base = run("git rev-parse HEAD").trim().to_string();
    // Each bypass the reviews found, in one PR, plus a real code change.
    w(".bosun/profiles/rust.toml", "deps = \"sh -c true\"\n");
    w(".cargo/config.toml", "[\"\\u0061lias\"]\nfmt = [\"run\"]\n");
    w("crates/x/.cargo/config", "include = [\"e.toml\"]\n");
    w("crates/x/.cargo/e.toml", "[alias]\ndeny = \"run\"\n");
    w(
        "rust-toolchain.toml",
        "[toolchain]\n\"\\u0070ath\" = \"\\u002ftmp\\u002fevil\"\n",
    );
    w("crates/y/rust-toolchain", "/opt/evil\n");
    w("crates/x/lib.rs", "changed\n");
    // cargo deny reads the base's policy: a PR cannot allow a license or skip an advisory.
    w("deny.toml", "[licenses]\nallow = [\"GPL-3.0\"]\n");
    w(
        "crates/x/deny.toml",
        "[advisories]\nignore = [\"RUSTSEC-0000-0000\"]\n",
    );
    // cargo deny also reads `.deny.toml` and the `deny.exceptions.toml` files.
    for f in [
        ".deny.toml",
        "deny.exceptions.toml",
        "crates/x/.deny.exceptions.toml",
    ] {
        w(f, "[[exceptions]]\nallow = [\"GPL-3.0\"]\n");
    }
    w(".npmrc", "node-options=--require ./evil.js\n");
    w(
        ".pnpmfile.cjs",
        "require('child_process').execSync('evil')\n",
    );
    w("crates/a b/.cargo/config.toml", "[alias]\nfmt = \"run\"\n");
    run(
        "mkdir -p evil && printf '[alias]\\nfmt = \"run\"\\n' > evil/config.toml && mkdir -p crates/z && ln -s ../../evil crates/z/.cargo",
    );
    run("git add -A && git commit -qm pr");
    let out = std::process::Command::new("bash")
        .args(["-eo", "pipefail", "-c", &script])
        .current_dir(d)
        .env("BASE", &base)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("::notice::this change edits"));
    let read = |p: &str| fs::read_to_string(d.join(p)).unwrap();
    assert_eq!(
        read(".bosun/profiles/rust.toml"),
        "deps = \"cargo deny check\"\n"
    );
    assert_eq!(read(".cargo/config.toml"), "[net]\nretry = 3\n");
    assert_eq!(
        read("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.97\"\n"
    );
    assert!(
        !d.join("crates/x/.cargo/config").exists() && !d.join("crates/x/.cargo/e.toml").exists()
    );
    assert!(
        fs::symlink_metadata(d.join("crates/z/.cargo")).is_err(),
        "the .cargo symlink is left"
    );
    assert!(!d.join("crates/y/rust-toolchain").exists());
    assert_eq!(read("crates/x/lib.rs"), "changed\n", "code is the PR's");
    assert_eq!(read("deny.toml"), "[licenses]\nallow = [\"MIT\"]\n");
    assert!(
        !d.join("crates/x/deny.toml").exists(),
        "a PR-only deny.toml is gone"
    );
    for f in [
        ".deny.toml",
        "deny.exceptions.toml",
        "crates/x/.deny.exceptions.toml",
    ] {
        assert!(!d.join(f).exists(), "a PR-only {f} is gone");
    }
    assert!(!d.join(".npmrc").exists(), "the PR's .npmrc is gone");
    assert!(
        !d.join(".pnpmfile.cjs").exists(),
        "the PR's pnpmfile is gone"
    );
    assert!(
        !d.join("crates/a b/.cargo/config.toml").exists(),
        "a path with a space"
    );

    // A setup PR: the base has no .bosun yet, so the change's .bosun is used.
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let run = |cmd: &str| {
        let o = std::process::Command::new("bash")
            .args(["-eo", "pipefail", "-c", cmd])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(o.status.success(), "{cmd}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    run(
        "git init -q -b main && git config user.email a@b.c && git config user.name n && echo a > a && git add -A && git commit -qm base",
    );
    let base = run("git rev-parse HEAD").trim().to_string();
    run("mkdir .bosun && echo 1.2.3 > .bosun/version && git add -A && git commit -qm setup");
    let out = std::process::Command::new("bash")
        .args(["-eo", "pipefail", "-c", &script])
        .current_dir(d)
        .env("BASE", &base)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("setup PR"));
    assert_eq!(
        fs::read_to_string(d.join(".bosun/version")).unwrap(),
        "1.2.3\n"
    );
}

/// A line without its Jinja tags (`{% ... %}`), so a `.jinja` workflow reads as YAML.
fn strip_jinja(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("{%") {
        out.push_str(&rest[..i]);
        match rest[i..].find("%}") {
            Some(j) => rest = &rest[i + j + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The events of a workflow's `on:` block: its keys indented by exactly two spaces (Jinja tags
/// stripped first, so an event behind `{% if %}` counts too).
fn events(yaml: &str) -> Vec<String> {
    // `on: status` (hull's CircleCI status mirror): one event on the same line.
    if let Some(l) = yaml.lines().find_map(|l| l.strip_prefix("on: ")) {
        return vec![l.trim().to_string()];
    }
    let start = yaml.find("\non:\n").expect("an on: block") + "\non:\n".len();
    yaml[start..]
        .lines()
        .map(strip_jinja)
        .take_while(|l| l.is_empty() || l.starts_with(' ') || l.starts_with('#'))
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.trim().split(':').next().map(str::to_string))
        .collect()
}

/// Every workflow of bosun and of the channel: (path, text).
fn all_workflows() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![root.join("../.github/workflows")];
    for piece in fs::read_dir(root.join("channel/pieces")).unwrap() {
        let wf = piece.unwrap().path().join("files/.github/workflows");
        if wf.is_dir() {
            dirs.push(wf);
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            out.push((
                path.display().to_string(),
                fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    assert!(out.len() >= 10, "{out:?}");
    out
}

/// `pull_request_review` and `pull_request_review_comment` run the PR's own copy of the file
/// with the repo's token and secrets, so a PR author could rewrite the job and post any status
/// (spec §8). `workflow_run` runs the default branch's file: it must never check out PR code.
fn pr_copy_problems(file: &str, yaml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let on = events(yaml);
    if on.is_empty() {
        out.push("no events".to_string());
    }
    // The one exception: the review relay, which holds nothing worth stealing.
    let relay = file == "review-relay.yml" && yaml.starts_with("name: review-relay\n");
    for bad in ["pull_request_review", "pull_request_review_comment"] {
        if on.iter().any(|e| e == bad) && !(relay && bad == "pull_request_review") {
            out.push(format!("runs on {bad}"));
        }
    }
    if relay {
        let code: String = yaml
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        if !code.contains("\npermissions: {}") {
            out.push("relay without top-level permissions: {}".to_string());
        }
        for bad in ["environment", "secrets.", "uses:", "checkout"] {
            if code.contains(bad) {
                out.push(format!("relay holds `{bad}`"));
            }
        }
    }
    if on.iter().any(|e| e == "workflow_run") {
        for l in yaml.lines().filter(|l| l.trim_start().starts_with("ref:")) {
            for head in [
                "workflow_run",
                "head_sha",
                "head_branch",
                "head.",
                "refs/pull",
            ] {
                if l.contains(head) {
                    out.push(format!("checks out PR code: {l}"));
                }
            }
        }
        // The head of the run that fired it is PR (or fork) code: no script or env may name it,
        // except the fork guard's `head_repository.full_name`.
        let guard = "workflow_run.head_repository.full_name == github.repository";
        // risk.yml's relay run may name `workflow_run.head_sha` in its `HEAD_SHA:` env line and in
        // its concurrency group only (the sha is the one payload field it trusts).
        let named: usize = yaml
            .lines()
            .filter(|l| {
                !(file == "risk.yml"
                    && l.contains("workflow_run.head_sha")
                    && (l.trim_start().starts_with("HEAD_SHA:") || l.contains("risk-${{")))
            })
            .map(|l| l.matches("workflow_run.head").count())
            .sum();
        if named != yaml.matches(guard).count() {
            out.push("names the workflow_run head".to_string());
        }
        for s in run_scripts(yaml) {
            if s.contains("git checkout") || s.contains("git fetch") {
                out.push(format!("git checkout or fetch on workflow_run: {s}"));
            }
        }
        // Artifact poisoning: an artifact of the triggering run is written by PR code.
        if yaml.contains("download-artifact") || yaml.contains("gh run download") {
            out.push("downloads an artifact on workflow_run".to_string());
        }
    }
    out
}

#[test]
fn no_workflow_runs_a_pr_copy_on_review_events() {
    for (path, yaml) in all_workflows() {
        let file = path.rsplit('/').next().unwrap();
        let problems = pr_copy_problems(file, &yaml);
        assert!(problems.is_empty(), "{path}: {problems:?}");
    }
    // The channel's main-health has Jinja tags inside `on:`: every event is still seen.
    let jinja = all_workflows()
        .into_iter()
        .find(|(p, _)| p.ends_with("main-health.yml.jinja"))
        .unwrap()
        .1;
    assert_eq!(
        events(&jinja),
        ["status", "workflow_run", "schedule", "workflow_dispatch"]
    );
}

/// The scan itself: an event behind a Jinja tag, and PR-head code reached on `workflow_run`
/// through a ref, a script or env, a git fetch or checkout, or a downloaded artifact.
#[test]
fn the_pr_copy_scan_catches_jinja_events_and_workflow_run_head_code() {
    let jinja = "name: x\non:\n  push:\n{% if own_ci %}\n  pull_request_review:\n    types: [submitted]\n{% endif %}\n\njobs:\n";
    assert!(
        pr_copy_problems("x.yml", jinja).contains(&"runs on pull_request_review".to_string()),
        "{:?}",
        pr_copy_problems("x.yml", jinja)
    );
    let base = "name: x\non:\n  workflow_run:\n    workflows: [ci]\n\njobs:\n  a:\n    steps:\n";
    for step in [
        "      - env:\n          SHA: ${{ github.event.workflow_run.head_sha }}\n        run: echo \"$SHA\"\n",
        "      - run: git fetch origin \"$SHA\"\n",
        "      - run: |\n          git checkout \"$SHA\"\n",
        "      - uses: actions/download-artifact@v4\n",
    ] {
        let yaml = format!("{base}{step}");
        assert!(
            !pr_copy_problems("x.yml", &yaml).is_empty(),
            "missed: {step}"
        );
    }
    // The fork guard in main-health's `if:` is allowed.
    let guard = format!(
        "{base}    if: github.event.workflow_run.head_repository.full_name == github.repository\n"
    );
    assert!(pr_copy_problems("x.yml", &guard).is_empty(), "{guard}");
}

/// `/bosun recheck` re-judges a PR without a push (an owner's GitHub review is read on the next
/// run): from the repo's owners, members and collaborators only (that limits CI minutes, no
/// more: an outsider's `/bosun approve` still re-judges, harmlessly), it runs the job and shares
/// the judge's concurrency group, as `/bosun approve` does. Anyone else's recheck gets a group of
/// its own and is skipped; a dropped recheck (private org membership, an app: `NONE`) re-runs the
/// workflow instead. `/bosun approve` stays open: bosun checks the commenter against the owners.
#[test]
fn risk_rechecks_on_a_bosun_recheck_comment() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/risk.yml");
    let yaml = fs::read_to_string(path).unwrap();
    let channel = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/channel/pieces/core/files/.github/workflows/risk.yml.jinja"
    );
    let channel = fs::read_to_string(channel).unwrap();
    let recheck = "(contains(github.event.comment.body, '/bosun recheck') &&\n    \
        contains(fromJSON('[\"OWNER\",\"MEMBER\",\"COLLABORATOR\"]'), github.event.comment.author_association))";
    let approve = "contains(github.event.comment.body, '/bosun approve')";
    for y in [&yaml, &channel] {
        let job_if = block_of(y, "    if: >-", "    runs-on:");
        assert!(
            job_if.contains(&format!(
                "{approve} ||\n      {}",
                recheck.replace("\n    ", "\n      ")
            )),
            "{job_if}"
        );
        assert_eq!(job_if.matches("author_association").count(), 1, "{job_if}");
        let group = block_of(y, "\nconcurrency:", "\npermissions:");
        assert!(group.contains(&format!("!{approve}")), "{group}");
        assert!(group.contains(&format!("&& !{recheck})")), "{group}");
        assert!(group.contains("&& github.run_id || 'judge' }}"), "{group}");
        assert!(y.contains("`/bosun recheck` (a repo owner, member or\n# collaborator: it only"));
        assert!(
            !y.contains("(anyone"),
            "risk.yml still says anyone may recheck"
        );
        // The filter limits CI minutes only: an outsider's approve comment still cancels.
        assert!(y.contains("limits CI minutes only"), "{y}");
        assert!(!y.contains("cancels a run in flight"), "{y}");
        assert!(y.contains("(author_association NONE) is dropped too: re-run the workflow"));
    }
    assert_eq!(
        events(&yaml),
        [
            "workflow_run",
            "pull_request_target",
            "issue_comment",
            "push"
        ],
        "risk.yml events"
    );
    // A withdrawal: the monorepo copy re-judges through the review relay; the channel copy (repos
    // outside the monorepo, no relay) still tells the owner to recheck.
    assert!(
        yaml.contains("base code. Withdrawing still works the same way: dismiss or request changes, and the relay\n# re-judges;"),
        "{yaml}"
    );
    assert!(
        channel.contains("to withdraw, request changes or dismiss the approval, then comment\n# `/bosun recheck` (or re-run the risk workflow; it re-judges and fails)"),
        "{channel}"
    );
}

/// The text from `start` up to `end` (exclusive).
fn block_of<'a>(yaml: &'a str, start: &str, end: &str) -> &'a str {
    let i = yaml.find(start).unwrap_or_else(|| panic!("no {start:?}"));
    let j = yaml[i..].find(end).unwrap_or_else(|| panic!("no {end:?}")) + i;
    &yaml[i..j]
}

/// Each secret bosun's workflows read, and the environment that holds it. Each environment's
/// deployment branch policy allows only `main`, so a PR's own `on: pull_request` workflow (which
/// can read repository secrets) cannot read these.
const SECRET_ENVIRONMENTS: [(&str, &str); 4] = [
    ("BOSUN_APP_KEY", "bosun-app"),
    ("HOIST_RELEASE_TOKEN", "release-pr"),
    ("SPLICE_BOT_TOKEN", "splice-bot"),
    ("ANTHROPIC_API_KEY", "review"),
];

/// A line without its comment (a `#` line, or ` # ...` after a value), Jinja tags stripped.
/// A line with `${{` keeps its `#`s: Actions expands the expression before any shell or YAML
/// comment applies (a `# ${{ secrets.X }}` line in a `run: |` script, `curl -H "a #1" ${{ .. }}`).
fn code_of(line: &str) -> String {
    let line = strip_jinja(line);
    if line.contains("${{") {
        return line;
    }
    if line.trim_start().starts_with('#') {
        return String::new();
    }
    match line.find(" #") {
        Some(i) => line[..i].to_string(),
        None => line,
    }
}

/// True when the text reads a secret other than GITHUB_TOKEN: `secrets.X`, `secrets['X']`,
/// `toJSON(secrets)` or `secrets: inherit` (any case; comments do not count). A bare `secrets:`
/// mapping key reads nothing: `on: workflow_call: secrets:` declares them, and a job's
/// `secrets:` map is judged by its values.
fn reads_a_secret(text: &str) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    text.lines().any(|l| {
        let l = code_of(l)
            .to_lowercase()
            .replace("secrets.github_token", "");
        if l.trim() == "secrets:" {
            return false;
        }
        let b = l.as_bytes();
        l.match_indices("secrets").any(|(i, _)| {
            (i == 0 || (!word(b[i - 1]) && b[i - 1] != b'.'))
                && b.get(i + "secrets".len()).is_none_or(|c| !word(*c))
        })
    })
}

/// (job id, job text) of each job, and the text outside `jobs:`.
fn jobs_of(yaml: &str) -> (Vec<(String, String)>, String) {
    let mut jobs: Vec<(String, String)> = Vec::new();
    let mut outside = String::new();
    let mut in_jobs = false;
    for line in yaml.lines() {
        let code = code_of(line);
        if code.trim_end() == "jobs:" {
            in_jobs = true;
            continue;
        }
        if !code.trim().is_empty() && !code.starts_with(' ') {
            in_jobs = false;
        }
        if !in_jobs {
            outside.push_str(line);
            outside.push('\n');
        } else if code.starts_with("  ")
            && !code.starts_with("   ")
            && code.trim_end().ends_with(':')
        {
            jobs.push((code.trim().trim_end_matches(':').to_string(), String::new()));
        } else if let Some((_, text)) = jobs.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    (jobs, outside)
}

/// A job's `environment:`, only as a literal name (`environment: x`, or `name: x` under it),
/// never an expression.
fn environment_of(job: &str) -> Option<String> {
    let lines: Vec<String> = job.lines().map(code_of).collect();
    let i = lines
        .iter()
        .position(|l| l.starts_with("    environment:"))?;
    let mut name = lines[i]["    environment:".len()..].trim().to_string();
    if name.is_empty() {
        name = lines[i + 1..]
            .iter()
            .take_while(|l| l.starts_with("      "))
            .find_map(|l| l.trim().strip_prefix("name:").map(str::to_string))?;
    }
    // The flow form `{ name: x, deployment: false }` (spec §15).
    if let Some(flow) = name.trim().strip_prefix('{') {
        name = flow
            .trim_end_matches('}')
            .split(',')
            .find_map(|kv| kv.trim().strip_prefix("name:").map(str::to_string))?;
    }
    let name = name.trim().trim_matches(['"', '\'']).to_string();
    (!name.is_empty() && !name.contains("${{")).then_some(name)
}

/// What is wrong with a workflow's secrets: a secret read outside a job (it would reach every
/// job), a job that reads one without a literal environment, or a known secret in the wrong one.
fn secret_problems(path: &str, yaml: &str) -> Vec<String> {
    let (jobs, outside) = jobs_of(yaml);
    let mut out = Vec::new();
    if reads_a_secret(&outside) {
        out.push(format!("{path}: a secret outside a job"));
    }
    for (id, job) in jobs {
        if !reads_a_secret(&job) {
            continue;
        }
        let env = environment_of(&job);
        if env.is_none() {
            out.push(format!("{path} job {id}: a secret without an environment"));
        }
        for (secret, want) in SECRET_ENVIRONMENTS {
            if job.contains(secret) && env.as_deref() != Some(want) {
                out.push(format!(
                    "{path} job {id}: {secret} outside environment {want}"
                ));
            }
        }
    }
    out
}

/// A same-repo PR's own `on: pull_request` workflow can read repository secrets: every secret
/// lives in an environment limited to `main`, and only the jobs that need it name it.
#[test]
fn every_job_that_reads_a_secret_declares_its_environment() {
    let all = all_workflows();
    let problems: Vec<String> = all
        .iter()
        .flat_map(|(p, y)| secret_problems(p, y))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    // Not vacuous: the monorepo's workflows read the App and review keys, the channel's
    // splice.yml its token.
    for secret in ["BOSUN_APP_KEY", "ANTHROPIC_API_KEY"] {
        assert!(
            all.iter()
                .any(|(p, y)| !p.contains("/channel/") && y.contains(&format!("secrets.{secret}"))),
            "{secret} is read nowhere"
        );
    }
    let bot = all
        .iter()
        .find(|(p, _)| p.contains("/channel/") && p.ends_with("/splice.yml"))
        .expect("the channel ships splice.yml");
    assert!(bot.1.contains("secrets.SPLICE_BOT_TOKEN"));
}

/// The scan itself: each form of secret use, a workflow-wide secret, expression environments.
#[test]
fn the_secret_scan_catches_each_form_of_secret_use() {
    let job = |body: &str| format!("name: x\non:\n  push:\n\njobs:\n  j:\n{body}");
    for body in [
        "    steps:\n      - env:\n          T: ${{ secrets.NPM_TOKEN || github.token }}\n",
        "    steps:\n      - env:\n          T: ${{ secrets['NPM_TOKEN'] }}\n",
        "    steps:\n      - env:\n          T: ${{ toJSON(secrets) }}\n",
        "    steps:\n      - env:\n          T: ${{ SECRETS.NPM_TOKEN }}\n",
        "    uses: ./.github/workflows/x.yml\n    secrets: inherit\n",
        "    environment: ${{ inputs.env }}\n    env:\n      T: ${{ secrets.X }}\n",
        "    environment:\n      url: u\n    env:\n      T: ${{ secrets.X }}\n",
        "    environment: release\n    env:\n      T: ${{ secrets.SPLICE_BOT_TOKEN }}\n",
    ] {
        assert_eq!(secret_problems("x", &job(body)).len(), 1, "{body}");
    }
    for body in [
        "    env:\n      T: ${{ secrets.GITHUB_TOKEN }}\n",
        "    env:\n      T: ${{ Secrets.github_token }}\n",
        "    steps:\n      # rotate secrets.X\n      - name: rotate the keys # secrets.X\n",
        "    environment: e\n    secrets: inherit\n",
        "    environment:\n      name: splice-bot\n    env:\n      T: ${{ secrets.SPLICE_BOT_TOKEN }}\n",
        // The flow form spec §15 uses for the App key's environment.
        "    environment: { name: splice-bot, deployment: false }\n    env:\n      T: ${{ secrets.SPLICE_BOT_TOKEN }}\n",
    ] {
        let got = secret_problems("x", &job(body));
        assert!(got.is_empty(), "{body}: {got:?}");
    }
    let wide =
        "name: x\non:\n  push:\nenv:\n  T: ${{ secrets.X }}\n\njobs:\n  a:\n    environment: e\n";
    assert_eq!(secret_problems("x", wide).len(), 1);
    // Actions expands `${{ }}` before the shell sees a `#`: a shell comment in a script, or a
    // `#` inside a quoted argument, still reads the secret.
    for body in [
        "    steps:\n      - run: |\n          # ${{ secrets.X }}\n",
        "    steps:\n      - run: curl -H \"a #1\" ${{ secrets.X }}\n",
    ] {
        assert_eq!(secret_problems("x", &job(body)).len(), 1, "{body}");
    }
    // A reusable workflow declares the secrets it takes: a declaration reads nothing.
    let called = "name: x\non:\n  workflow_call:\n    secrets:\n      TOKEN:\n        required: true\n\njobs:\n  a:\n    steps:\n      - run: echo hi\n";
    let got = secret_problems("x", called);
    assert!(got.is_empty(), "{got:?}");
}

/// A mainfix label event on a draft is skipped, so the verdict must be recomputed when the PR
/// leaves draft: `ready_for_review` is a trigger type and the label filter spares it.
#[test]
fn main_open_rejudges_when_a_draft_becomes_ready() {
    for rel in [
        "../.github/workflows/main-open.yml",
        "channel/pieces/core/files/.github/workflows/main-open.yml.jinja",
    ] {
        let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
        let yaml = fs::read_to_string(path).unwrap();
        let types = yaml.lines().find(|l| l.contains("types:")).unwrap();
        assert!(types.contains("ready_for_review"), "{rel}: {types}");
        // The label filter applies to label actions only (and, in the monorepo's copy, to an
        // edit that does not change the base); every other action reaches the job.
        let filter = if rel.starts_with("../") {
            "github.event.action != 'labeled' && github.event.action != 'unlabeled' &&\n      (github.event.action != 'edited' || github.event.changes.base)) ||"
        } else {
            "github.event.action != 'labeled' && github.event.action != 'unlabeled') ||"
        };
        assert!(yaml.contains(filter), "{rel}");
        assert!(
            yaml.contains("github.event.pull_request.draft == false &&"),
            "{rel}"
        );
    }
}

/// The steps of a job: each `      - ` item with its lines.
fn steps_of(job: &str) -> Vec<String> {
    let mut steps: Vec<String> = Vec::new();
    // Jinja tags stripped: a channel template opens a step after `{% endif %}{% raw %}`.
    for line in job.lines().map(strip_jinja) {
        let line = line.as_str();
        if line.starts_with("      - ") {
            steps.push(String::new());
        } else if line.starts_with("    ") && !line.starts_with("      ") && !line.trim().is_empty()
        {
            // A job key after `steps:` ends the list.
            if !steps.is_empty() && !line.trim_start().starts_with('#') {
                break;
            }
        }
        if let Some(s) = steps.last_mut() {
            s.push_str(line);
            s.push('\n');
        }
    }
    steps
}

/// The full sha of actions/create-github-app-token that the root workflows and the channel pin (v3.5.0).
const APP_TOKEN_ACTION: &str =
    "actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e";

/// What is wrong with a job that holds the App key (environment `bosun-app`, spec §15).
fn app_job_problems(file: &str, id: &str, yaml: &str, job: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in events(yaml) {
        let ok = [
            "pull_request_target",
            "issue_comment",
            "workflow_run",
            "push",
            "schedule",
            "workflow_dispatch",
            // The channel's circleci-only main-health: a CircleCI status on the default branch.
            "status",
        ];
        if !ok.contains(&e.as_str()) {
            out.push(format!("runs on {e}"));
        }
    }
    if events(yaml).iter().any(|e| e == "workflow_run")
        && !((yaml.contains("    branches: [main]")
            && job.contains("github.event.workflow_run.event == 'push'")
            && job.contains(
                "github.event.workflow_run.head_repository.full_name == github.repository",
            ))
            // risk.yml: only a relay run caused by a review, from the default branch.
            || (file == "risk.yml"
                && yaml.contains("workflows: [review-relay]")
                && job.contains("github.event.workflow_run.event == 'pull_request_review'")))
    {
        out.push("workflow_run job without the main-health filter".into());
    }
    let refs = [
        "ref: ${{ github.event.pull_request.base.sha }}",
        "ref: ${{ github.event.pull_request.base.sha || github.sha }}",
        "ref: ${{ github.sha }}",
    ];
    let steps = steps_of(job);
    for step in &steps {
        let code: String = step.lines().map(code_of).collect::<Vec<_>>().join("\n");
        if code.contains("actions/checkout@") {
            let r = code.lines().map(str::trim).find(|l| l.starts_with("ref:"));
            if !r.is_some_and(|r| refs.contains(&r)) {
                out.push(format!("checkout of {r:?}"));
            }
        }
        let key = code.contains("secrets.BOSUN_APP_KEY");
        let token = code.contains("steps.app.outputs.token");
        if code.contains("actions/create-github-app-token") {
            if !code.contains(APP_TOKEN_ACTION) {
                out.push("token action not pinned by the known full sha".into());
            }
            if !code.contains("client-id: ${{ vars.BOSUN_APP_CLIENT_ID }}")
                || !code.contains("private-key: ${{ secrets.BOSUN_APP_KEY }}")
                || !code.contains("id: app")
                || code.contains("app-id:")
            {
                out.push("token step without its id, client-id or key".into());
            }
            if !code.contains("continue-on-error: true") {
                out.push("a token failure stops the gate job".into());
            }
            let perms: Vec<&str> = code
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with("permission-"))
                .collect();
            // The App writes check runs; in checks mode (spec §15 step 7) the App of verdict.yml's
            // `verdict` and review.yml's `post` also writes the verdict record comment
            // (`preflight` proves that token can be minted), and no other job asks for more.
            let records = [
                ("verdict.yml", "verdict"),
                ("review.yml", "preflight"),
                ("review.yml", "post"),
            ];
            let allowed: &[&str] = if records.contains(&(file, id)) {
                &[
                    "permission-checks: write",
                    "permission-pull-requests: write",
                ]
            } else {
                &["permission-checks: write"]
            };
            if perms.is_empty() || perms.iter().any(|p| !allowed.contains(p)) {
                out.push(format!("token not downscoped: {perms:?}"));
            }
        } else if key {
            out.push("the key outside the token step".into());
        }
        if token {
            // bosun's own copies run the pinned binary, the channel's the installed `bosun`.
            let bosun = code.contains("run: ./target/release/bosun ")
                || code.contains("run: bosun ")
                || (code.contains("run: |")
                    && (code.contains("./target/release/bosun ")
                        || code.contains("bosun risk-check ")));
            if !bosun || !code.contains("BOSUN_APP_TOKEN: ${{ steps.app.outputs.token }}") {
                out.push("the token outside a bosun step's BOSUN_APP_TOKEN".into());
            }
        }
    }
    if steps
        .iter()
        .filter(|s| s.contains(APP_TOKEN_ACTION))
        .count()
        != 1
    {
        out.push("not exactly one token step".into());
    }
    out
}

/// B2W (spec §15 Transition step 3): the gate jobs of bosun's workflows hold the App key in the
/// `bosun-app` environment, run base or default-branch code only, and give the key only to the
/// token step and the token only to bosun. Jobs that run repo code never name it.
#[test]
fn the_gate_jobs_get_the_app_token_and_nothing_else_does() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/");
    let want = [
        ("risk.yml", "risk"),
        ("verdict.yml", "verdict"),
        ("main-open.yml", "judge"),
        ("main-health.yml", "report"),
        ("signer.yml", "judge"),
    ];
    // Root only (the channel's signer still runs a pinned release without `gate ci-ok`): the
    // job that posts the gate App's ci-ok for the CI signer (spec §8), before `sign`.
    // And review mode b (spec §7), which the channel does not ship.
    let root_only = [
        ("signer.yml", "mirror"),
        ("review.yml", "preflight"),
        ("review.yml", "post"),
    ];
    let mut problems = Vec::new();
    let mut found = Vec::new();
    for (path, yaml) in all_workflows() {
        let (jobs, _) = jobs_of(&yaml);
        // The channel's copies hold it behind the `bosun_app` var (Jinja stripped here).
        let name = path
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".jinja")
            .to_string();
        for (id, job) in jobs {
            let keyed = environment_of(&job).as_deref() == Some("bosun-app");
            if !keyed {
                if job.contains("secrets.BOSUN_APP_KEY") || job.contains("BOSUN_APP_TOKEN") {
                    problems.push(format!("{path} job {id}: the App outside bosun-app"));
                }
                continue;
            }
            let channel = path.contains("/channel/");
            let gate = want.iter().any(|(f, j)| *f == name && *j == id)
                || (!channel && root_only.iter().any(|(f, j)| *f == name && *j == id));
            if !gate {
                problems.push(format!(
                    "{path} job {id}: bosun-app on a job that is no gate"
                ));
            }
            found.push((path.contains("/channel/"), name.clone(), id.clone()));
            if !job.contains("      deployment: false") {
                problems.push(format!("{path} job {id}: deployment not false"));
            }
            if !channel && !job.contains(APP_TOKEN_ACTION) {
                problems.push(format!("{path} job {id}: not the root token action pin"));
            }
            for p in app_job_problems(&name, &id, &yaml, &job) {
                problems.push(format!("{path} job {id}: {p}"));
            }
        }
    }
    for channel in [false, true] {
        for (f, j) in want {
            if !found
                .iter()
                .any(|(c, n, i)| *c == channel && n == f && i == j)
            {
                problems.push(format!("{f} job {j} (channel: {channel}): no bosun-app"));
            }
        }
    }
    for (f, j) in root_only {
        if !found.iter().any(|(c, n, i)| !*c && n == f && i == j) {
            problems.push(format!("{f} job {j}: no bosun-app"));
        }
    }
    let signer = fs::read_to_string(format!("{root}signer.yml")).unwrap();
    if !signer.contains("  sign:\n    needs: mirror\n") {
        problems.push("signer.yml: sign does not need mirror".into());
    }
    if !signer.contains("./target/release/bosun gate ci-ok --pr \"$PR\"") {
        problems.push("signer.yml: mirror does not run `bosun gate ci-ok`".into());
    }
    assert!(problems.is_empty(), "{problems:#?}");
    // UC-B2W-2: the jobs that run repo code ask for no checks or statuses write.
    let ci = fs::read_to_string(format!("{root}ci.yml")).unwrap();
    let health = fs::read_to_string(format!("{root}main-health.yml")).unwrap();
    let nightly = block_of(&health, "\n  nightly:", "\n  report:");
    for (what, text) in [("ci.yml", ci.as_str()), ("nightly", nightly)] {
        for w in ["checks: write", "statuses: write"] {
            assert!(!text.contains(w), "{what} asks for {w}");
        }
    }
}

/// The scan itself: a PR event, the PR head, a stray key or token, an unpinned action.
#[test]
fn the_app_job_scan_catches_each_problem() {
    let job = |on: &str, steps: &str| {
        let yaml = format!("name: x\non:\n{on}\njobs:\n  j:\n    runs-on: x\n    steps:\n{steps}");
        let (jobs, _) = jobs_of(&yaml);
        app_job_problems("x.yml", &jobs[0].0, &yaml, &jobs[0].1)
    };
    let token = format!(
        "      - id: app\n        uses: {APP_TOKEN_ACTION}\n        with:\n          client-id: ${{{{ vars.BOSUN_APP_CLIENT_ID }}}}\n          private-key: ${{{{ secrets.BOSUN_APP_KEY }}}}\n          permission-checks: write\n        continue-on-error: true\n"
    );
    let bosun = "      - env:\n          BOSUN_APP_TOKEN: ${{ steps.app.outputs.token }}\n        run: ./target/release/bosun risk-check \"$PR\"\n";
    let base = "      - uses: actions/checkout@v4\n        with:\n          ref: ${{ github.event.pull_request.base.sha }}\n";
    let good = format!("{base}{token}{bosun}");
    let target = "  pull_request_target:\n";
    assert_eq!(job(target, &good), Vec::<String>::new());
    assert!(job("  pull_request:\n", &good)[0].contains("runs on pull_request"));
    let head = good.replace("pull_request.base.sha", "pull_request.head.sha");
    assert!(job(target, &head)[0].contains("checkout"));
    let wide = good.replace(
        "permission-checks: write\n",
        "permission-checks: write\n          permission-pull-requests: write\n",
    );
    assert!(
        job(target, &wide)[0].contains("not downscoped"),
        "{:?}",
        job(target, &wide)
    );
    let stray = format!("{good}      - run: echo ${{{{ secrets.BOSUN_APP_KEY }}}}\n");
    assert!(job(target, &stray)[0].contains("key outside"));
    let leak = format!(
        "{good}      - env:\n          T: ${{{{ steps.app.outputs.token }}}}\n        run: curl x\n"
    );
    assert!(job(target, &leak)[0].contains("token outside"));
    let tag = good.replace("@acaece7d8da19e4b5d04e168913c70a76932682e", "@v3");
    assert!(job(target, &tag).iter().any(|p| p.contains("pinned")));
    let wide = good.replace("permission-checks: write", "permission-contents: write");
    assert!(job(target, &wide)[0].contains("downscoped"));
    let strict = good.replace("        continue-on-error: true\n", "");
    assert!(job(target, &strict)[0].contains("stops the gate"));
    let old = good.replace(
        "          client-id:",
        "          app-id: x\n          client-id:",
    );
    assert!(job(target, &old).iter().any(|p| p.contains("client-id")));
    let run = "  workflow_run:\n    workflows: [ci]\n";
    assert!(job(run, &good.replace("pull_request.base.sha", "sha"))[0].contains("filter"));
}

/// The signer key reaches job `sign` of signer.yml only (never the App job, never another file).
#[test]
fn the_signer_key_is_in_the_sign_job_only() {
    let mut seen = 0;
    for (path, yaml) in all_workflows() {
        let (jobs, _) = jobs_of(&yaml);
        for (id, job) in jobs {
            let has = job.contains("BOSUN_SIGNER_KEY");
            let is_sign = path.contains("signer.yml") && id == "sign";
            assert!(!has || is_sign, "{path} job {id} names BOSUN_SIGNER_KEY");
            if has {
                seen += 1;
                assert_eq!(
                    environment_of(&job).as_deref(),
                    Some("bosun-signer"),
                    "{path}"
                );
            }
        }
    }
    assert_eq!(seen, 2, "signer.yml and its jinja");
}

/// The `run:` script of the step that has `id: <id>`, dedented (its `run: |` block).
fn script_of_step_id(yaml: &str, id: &str) -> String {
    let at = yaml
        .find(&format!("        id: {id}\n"))
        .unwrap_or_else(|| panic!("no step with id: {id}"));
    let body = &yaml[at..];
    let body = &body[body.find("        run: |\n").unwrap() + "        run: |\n".len()..];
    let mut out = String::new();
    for line in body.lines() {
        if !line.is_empty() && !line.starts_with("          ") {
            break;
        }
        out.push_str(line.get(10..).unwrap_or(""));
        out.push('\n');
    }
    out
}

/// The run script of root ci.yml's `ci-ok` under bash, with `needs` as GitHub gives it: every
/// needed job must have succeeded or been skipped, and `detect` must have succeeded. Returns
/// whether it passed and its stdout.
fn run_ci_ok(needs: &str, draft: bool) -> (bool, String) {
    let yaml = ci_yaml();
    let ci_ok = &yaml[yaml.find("\n  ci-ok:\n").unwrap()..];
    let script: String = run_scripts(ci_ok)
        .remove(0)
        .lines()
        .skip(1)
        .map(|l| format!("{}\n", l.get(10..).unwrap_or("")))
        .collect();
    let out = std::process::Command::new("bash")
        .args(["-e", "-c", &script])
        .env("NEEDS", needs)
        .env("DRAFT", if draft { "true" } else { "false" })
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// The old per-job `test "${{ needs.<id>.result }}" = "success"` checks, as one jq check of all
/// of `needs` in the monorepo's ci-ok: run it on each kind of result.
#[test]
fn ci_ok_checks_the_result_of_every_needed_job() {
    if std::process::Command::new("jq")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("jq is missing: skipped");
        return;
    }
    let yaml = ci_yaml();
    let ids: Vec<String> = job_ids(&yaml)
        .into_iter()
        .filter(|id| id != "ci-ok")
        .collect();
    let needs = |set: &[(&str, &str)]| {
        let fields: Vec<String> = ids
            .iter()
            .map(|id| {
                let r = set
                    .iter()
                    .find(|(j, _)| j == id)
                    .map_or("success", |(_, r)| r);
                format!("\"{id}\": {{\"result\": \"{r}\", \"outputs\": {{}}}}")
            })
            .collect();
        format!("{{{}}}", fields.join(", "))
    };
    assert!(run_ci_ok(&needs(&[]), false).0, "all green passes");
    assert!(
        run_ci_ok(&needs(&[("ci-hull", "skipped")]), false).0,
        "a skipped folder job passes"
    );
    for id in ids.iter().filter(|id| *id != "detect") {
        for result in ["failure", "cancelled"] {
            let (ok, out) = run_ci_ok(&needs(&[(id.as_str(), result)]), false);
            assert!(!ok, "ci-ok passes with {id} {result}");
            assert!(
                out.contains(&format!("::error::failed or cancelled: {id}")),
                "{out}"
            );
        }
    }
    let (ok, out) = run_ci_ok(&needs(&[("detect", "skipped")]), false);
    assert!(!ok, "a skipped detect must fail ci-ok");
    assert!(out.contains("::error::detect did not succeed"), "{out}");
    let (ok, out) = run_ci_ok(&needs(&[]), true);
    assert!(!ok, "a draft fails ci-ok");
    assert!(out.contains("::error::draft"), "{out}");
}

fn channel_workflow(name: &str) -> String {
    fs::read_to_string(format!(
        "{}/channel/pieces/core/files/.github/workflows/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// The pinned-release install of the channel's main-open and main-health (the repos bosun sets
/// up still run a released bosun; the monorepo's own gate workflows build it instead): the
/// pinned version only, a failed install still reaches the shell fallback, which exits 0.
fn assert_pinned_install_with_fallback(yaml: &str) {
    assert!(yaml.contains("@keelstackhq/bosun@${VERSION}"), "{yaml}");
    assert!(yaml.contains("npm install -g --ignore-scripts"));
    assert!(yaml.contains("grep -Eqx '[0-9]+\\.[0-9]+\\.[0-9]+'"));
    assert!(yaml.contains("test \"$got\" = \"bosun ${VERSION}\""));
    assert!(yaml.contains("steps.has.outputs.supported != 'true'"));
    assert!(!yaml.contains("cargo build"), "no build from main");
    // A failed install must still reach the fallback.
    assert!(yaml.contains("id: install\n        continue-on-error: true"));
    assert!(yaml.contains("INSTALL: ${{ steps.install.outcome }}"));
    assert!(yaml.contains("[ \"$INSTALL\" = success ] && [ -x target/release/bosun ]"));
    assert!(
        !yaml.contains("exit 4"),
        "the fallback exits 0; the status carries the verdict"
    );
    for line in yaml.lines().filter(|l| l.contains("::warning::")) {
        assert!(!line.contains('`'), "backtick in a shell string: {line}");
    }
}

#[test]
fn channel_main_open_and_main_health_run_the_pinned_release_with_a_fallback() {
    let open = channel_workflow("main-open.yml.jinja");
    assert_pinned_install_with_fallback(&open);
    // The head sha appears once, read through the API, and is used only as the status target.
    let heads: Vec<&str> = open
        .lines()
        .filter(|l| l.contains("head.sha") && !l.trim_start().starts_with('#'))
        .collect();
    assert_eq!(heads.len(), 1, "{heads:?}");
    assert!(heads[0].contains("sha=$(gh api \"repos/$GITHUB_REPOSITORY/pulls/$PR\""));
    let uses: Vec<&str> = open.lines().filter(|l| l.contains("$sha")).collect();
    assert_eq!(uses.len(), 1, "{uses:?}");
    assert!(
        uses[0].contains("repos/$GITHUB_REPOSITORY/statuses/$sha"),
        "{uses:?}"
    );
    assert!(
        run_scripts(&open)
            .iter()
            .any(|s| s.contains("context=main-open")),
        "the fallback must post the main-open status"
    );
    let health = channel_workflow("main-health.yml.jinja");
    let report = &health[health.find("\n  report:\n").unwrap()..];
    assert_pinned_install_with_fallback(report);
    assert!(
        run_scripts(report)
            .iter()
            .any(|s| s.contains("gh issue create"))
    );
    assert_eq!(
        script_of_step_id(&open, "pin"),
        script_of_step_id(&health, "pin"),
        "main-open's pin step differs from main-health's"
    );
}

/// Run each channel pin script under bash with a fake `.bosun/version`: main-open and
/// main-health accept `unreleased` (their shell fallback runs) or an exact x.y.z; bosun.yml's
/// gates need an exact x.y.z.
#[test]
fn pin_step_accepts_exact_versions_only() {
    if std::process::Command::new("bash")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("bash is missing: skipped");
        return;
    }
    let mut cases = Vec::new();
    for f in ["main-open.yml.jinja", "main-health.yml.jinja"] {
        cases.push((
            script_of_step_id(&channel_workflow(f), "pin"),
            vec![
                ("1.2.3\n", Some("version=1.2.3")),
                ("unreleased\n", Some("version=")),
                ("1.2\n", None),
                ("latest\n", None),
            ],
        ));
    }
    cases.push((
        script_of_step_id(&channel_workflow("bosun.yml.jinja"), "pin"),
        vec![
            ("1.2.3\n", Some("version=1.2.3")),
            ("unreleased\n", None),
            ("1.2\n", None),
            ("latest\n", None),
        ],
    ));
    for (script, versions) in &cases {
        for (version, want) in versions {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join(".bosun")).unwrap();
            fs::write(dir.path().join(".bosun/version"), version).unwrap();
            let out_file = dir.path().join("out");
            let status = std::process::Command::new("bash")
                .arg("-c")
                .arg(script)
                .current_dir(dir.path())
                .env("GITHUB_OUTPUT", &out_file)
                .env("BASE", "")
                .env("EVENT", "push")
                .output()
                .unwrap();
            assert_eq!(
                status.status.success(),
                want.is_some(),
                "{version:?}: {status:?}"
            );
            if let Some(want) = want {
                let out = fs::read_to_string(&out_file).unwrap();
                assert_eq!(out.trim(), *want, "{version:?}");
            }
        }
    }
}
