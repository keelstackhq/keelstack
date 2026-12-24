//! This repo's switch to `[checks] mode = "checks"` (spec §15, steps 6 and 7) and the CI signer
//! (spec §8): the config, hoist.toml's pinned required checks and the workflows agree.

use std::fs;

fn root(path: &str) -> String {
    fs::read_to_string(format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn config() -> toml::Value {
    toml::from_str(&root(".bosun/bosun.toml")).unwrap()
}

#[test]
fn the_signer_is_on_with_checks_mode_and_the_gate_app() {
    let c = config();
    // This repo runs the CI signer (spec §8); turning it off edits this test.
    assert_eq!(
        c["approvals"].get("signer").and_then(|v| v.as_bool()),
        Some(true),
        "[approvals] signer"
    );
    assert_eq!(
        c["checks"]["mode"].as_str(),
        Some("checks"),
        "the CI signer needs checks mode"
    );
    assert!(c["checks"]["app_id"].as_integer().is_some_and(|i| i > 0));
    let signer = root(".github/workflows/signer.yml");
    assert!(signer.contains("bosun gate ci-ok"));
    // The mirror's check run has its own name, never the required `ci-ok`, and signer.yml says so.
    assert_eq!(bosun::gates::ci_ok::CONTEXT, "bosun-ci-ok");
    assert!(signer.contains(bosun::gates::ci_ok::CONTEXT));
    let keys = root(".bosun/approvers.toml");
    assert!(keys.contains("role = \"signer\""), "no signer key enrolled");
}

#[test]
fn checks_mode_has_the_ruleset_pins_and_the_verdict_record_permission() {
    let c = config();
    // This repo runs in checks mode (spec §15 step 7); a move back to `dual` edits this test.
    assert_eq!(c["checks"]["mode"].as_str(), Some("checks"));
    let slug = c["checks"]["app_slug"].as_str().unwrap().to_string();
    let hoist: toml::Value = toml::from_str(&root("hoist.toml")).unwrap();
    let checks = hoist["github"]["required_checks"].as_array().unwrap();
    let pin = |ctx: &str| {
        checks
            .iter()
            .find(|e| e.get("context").and_then(|v| v.as_str()) == Some(ctx))
            .cloned()
            .unwrap_or_else(|| panic!("{ctx} is not pinned in hoist.toml"))
    };
    for ctx in ["risk-check", "review-verdict", "main-open"] {
        assert_eq!(pin(ctx)["app"].as_str(), Some(slug.as_str()), "{ctx}");
    }
    // ci-ok stays GitHub Actions' (ci.yml's job); the gate App's mirror (`bosun-ci-ok`) is the
    // signer's input only and never named `ci-ok`.
    assert_eq!(pin("ci-ok")["integration_id"].as_integer(), Some(15368));
    assert!(
        root(".github/workflows/verdict.yml").contains("permission-pull-requests: write"),
        "checks mode: the App writes the verdict record comment"
    );
}

/// The text of job `id` of a workflow.
fn job<'a>(yaml: &'a str, id: &str) -> &'a str {
    let from = yaml
        .find(&format!("\n  {id}:\n"))
        .unwrap_or_else(|| panic!("no job {id}"));
    let rest = &yaml[from + 1..];
    // The next line at job level (two spaces): a job id or its comment.
    let end = rest.match_indices("\n  ").map(|(i, _)| i).find(|i| {
        let next = rest.as_bytes()[i + 3];
        next != b' '
    });
    &rest[..end.unwrap_or(rest.len())]
}

/// `[review] mode = "ci"` with `[checks] mode = "checks"`: the job that asks the model cannot post,
/// the job that posts has no Anthropic key, and nothing is paid for before a post is possible.
#[test]
fn review_ci_splits_the_model_key_from_the_app_token() {
    assert_eq!(config()["review"]["mode"].as_str(), Some("ci"));
    let yaml = root(".github/workflows/review.yml");
    let (pre, review, post) = (
        job(&yaml, "preflight"),
        job(&yaml, "review"),
        job(&yaml, "post"),
    );
    // Only a new head cancels a review: closing and reopening the PR cannot cut one off.
    assert!(
        yaml.contains("  cancel-in-progress: ${{ github.event.action == 'synchronize' }}\n"),
        "{yaml}"
    );
    // Preflight: a token or exit 3, before `review` starts. It runs no repo code.
    assert!(pre.contains("name: bosun-app") && pre.contains("exit 3"));
    assert!(pre.contains("MINTED: ${{ steps.app.outcome }}"));
    assert!(!pre.contains("outputs.token"), "the token leaves the step");
    assert!(!pre.contains("bosun review-ci") && !pre.contains("checkout"));
    assert!(!pre.contains("ANTHROPIC") && !pre.contains("outputs:\n"));
    // Review: the key, no App token, no write scope that could post the gate.
    assert!(review.contains("needs: preflight") && review.contains("environment: review\n"));
    assert!(review.contains("secrets.ANTHROPIC_API_KEY") && review.contains("--emit "));
    for bad in [
        "BOSUN_APP",
        "checks: write",
        "statuses: write",
        "pull-requests: write",
    ] {
        assert!(!review.contains(bad), "review: {bad}");
    }
    // Post: the App token as in verdict.yml, no key and no model call.
    assert!(post.contains("needs: [preflight, review]") && post.contains("!cancelled()"));
    assert!(post.contains("needs.preflight.result == 'success'"));
    assert!(
        !post.contains("needs.review.result"),
        "a failed review is red"
    );
    assert!(post.contains("name: bosun-app\n      deployment: false"));
    assert!(!post.contains("ANTHROPIC") && !post.contains("--emit"));
    let verdict = root(".github/workflows/verdict.yml");
    let mint = |t: &str| {
        let at = t.find("uses: actions/create-github-app-token@").unwrap();
        let end = t[at..].find("permission-pull-requests: write").unwrap();
        t[at..at + end].to_string()
    };
    assert_eq!(mint(post), mint(&verdict));
    assert_eq!(mint(pre), mint(&verdict));
    // The record binds to this job and step (cli/verdict_run.rs).
    let step = "- name: bosun review-ci record ${{ github.event.pull_request.number }}\n";
    let step = &post[post.find(step).expect("the record step")..];
    let step = &step[..step.find("\n      - ").unwrap()];
    for want in [
        "BOSUN_APP_TOKEN: ${{ steps.app.outputs.token }}",
        "BOSUN_RUN_ID: ${{ github.run_id }}",
        "BOSUN_RUN_ATTEMPT: ${{ github.run_attempt }}",
        "HEAD: ${{ github.event.pull_request.head.sha }}",
        "--record \"$RUNNER_TEMP/review-ci-in/review-ci-outcome.json\" --head \"$HEAD\"",
    ] {
        assert!(step.contains(want), "{want}: {step}");
    }
    assert!(!step.contains("continue-on-error"), "{step}");
    assert!(post.contains("path: ${{ runner.temp }}/review-ci-in\n"));
    // The artifact is data: never an output or an environment variable. The one output a script
    // sets is the constant of the key check, before anything is read.
    assert_eq!(yaml.matches("GITHUB_OUTPUT").count(), 1);
    assert!(review.contains("echo \"no_key=true\" >> \"$GITHUB_OUTPUT\"\n"));
    assert!(!yaml.contains("GITHUB_ENV"));
    // Then the PR is judged again, as after a verdict comment.
    assert!(post.contains("bosun risk-check \"$PR\" || rc=$?"));
}
