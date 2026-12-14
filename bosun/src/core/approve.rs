//! `bosun approve`: which open PRs wait for an owner and are ready for one (spec section 8).
//! Pure: the command reads the statuses and check runs and passes them in.

use crate::core::lease::Member;
use crate::time::Timestamp;

/// The start of the `risk-check` description while a high-risk PR waits for an owner.
pub const WAITING_PREFIX: &str = "high risk, owner approval needed";
/// The only creator whose `risk-check` and `review-verdict` statuses count: the Actions token.
/// Anyone with write access (an agent) can post a status under any context. Posting as this
/// creator needs a workflow run in the repo, which raises the bar but is not a guarantee: a
/// pushed branch with an `on: push` workflow and `statuses: write` can post as it too.
pub const TRUSTED_CREATOR: &str = "github-actions[bot]";
/// The only app whose `ci-ok` check run counts.
pub const TRUSTED_APP: &str = "github-actions";

/// A commit status: its context, state, description and who posted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub context: String,
    pub state: String,
    pub description: String,
    pub creator: String,
}

/// A check run: `at` is `completed_at`, else `started_at` (empty when GitHub sent neither).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: u64,
    pub name: String,
    pub conclusion: Option<String>,
    pub at: String,
    pub app: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    /// Waits for an owner and both other gates are green; the risk rule ids from the status text.
    Ready(Vec<String>),
    /// Waits for an owner, but `why` is not green.
    Waiting(&'static str),
    /// The risk-check does not wait for an owner.
    NotWaiting,
}

/// The newest status of `context` posted by the Actions token (`statuses` is newest first).
fn status<'a>(statuses: &'a [Stat], context: &str) -> Option<&'a Stat> {
    statuses
        .iter()
        .find(|s| s.context == context && s.creator == TRUSTED_CREATOR)
}

/// The rule ids of a waiting description: the comma-separated list after the colon.
pub fn risk_ids(description: &str) -> Vec<String> {
    let Some((_, ids)) = description.split_once(':') else {
        return Vec::new();
    };
    ids.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// `ci-ok` is green: the newest check run of that name created by GitHub Actions concluded
/// `success`. A `ci-ok` commit status never counts (anyone with write access can post one).
pub fn ci_green(runs: &[Run]) -> bool {
    ci_green_named(runs, "ci-ok")
}

/// As [`ci_green`] for the check run named `name` (the CI signer reads `bosun-ci-ok`).
pub fn ci_green_named(runs: &[Run], name: &str) -> bool {
    runs.iter()
        .filter(|r| r.name == name && r.app == TRUSTED_APP)
        .max_by(|a, b| (&a.at, a.id).cmp(&(&b.at, b.id)))
        .is_some_and(|r| r.conclusion.as_deref() == Some("success"))
}

/// `statuses` newest first.
pub fn readiness(statuses: &[Stat], runs: &[Run]) -> Readiness {
    let risk = status(statuses, "risk-check");
    // A run in flight or one that could not finish holds the PR: the owner board shows it.
    if risk.is_some_and(|s| matches!(s.state.as_str(), "pending" | "error")) {
        return Readiness::Waiting(
            "risk-check pending or errored: comment `/bosun recheck` (or re-run the risk workflow) if it stays",
        );
    }
    let waiting =
        risk.filter(|s| s.state == "failure" && s.description.starts_with(WAITING_PREFIX));
    let Some(risk) = waiting else {
        return Readiness::NotWaiting;
    };
    if !status(statuses, "review-verdict").is_some_and(|s| s.state == "success") {
        return Readiness::Waiting("review-verdict not green");
    }
    if !ci_green(runs) {
        return Readiness::Waiting("ci-ok not green");
    }
    Readiness::Ready(risk_ids(&risk.description))
}

/// Whether the head has a `risk-check` status from the Actions token (`statuses` newest first).
/// Without one, the risk workflow may never have started: see [`startup_failures`].
pub fn has_risk_check(statuses: &[Stat]) -> bool {
    status(statuses, "risk-check").is_some()
}

/// Why a PR waits when its head has no `risk-check` status and a gate workflow never started.
pub const NO_RISK_CHECK: &str = "no risk-check on this head";

/// Whether `path` is a gate workflow: a workflow file of [`TRUST_FILES`] (risk, verdict, signer,
/// main-open, review).
pub fn is_gate_workflow(path: &str) -> bool {
    path.starts_with(".github/workflows/") && TRUST_FILES.contains(&path)
}

/// One workflow run on a head, as [`startup_failures`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadRun<'a> {
    /// The workflow file (`.github/workflows/risk.yml`).
    pub path: &'a str,
    /// The workflow's display name; untrusted.
    pub name: &'a str,
    pub conclusion: &'a str,
}

/// The gate workflows whose newest run (`runs` newest first, as GitHub lists them) ended with
/// `startup_failure`: each name (the path when the name is empty) inert in a code span, sorted,
/// each once.
pub fn startup_failures(runs: &[HeadRun]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    for r in runs {
        if !is_gate_workflow(r.path) || !seen.insert(r.path) {
            continue;
        }
        if r.conclusion == "startup_failure" {
            let name = if r.name.trim().is_empty() {
                r.path
            } else {
                r.name
            };
            names.insert(crate::core::text::inert(name, 80));
        }
    }
    names.into_iter().collect()
}

/// `why` with the workflows that never started named (`names` from [`startup_failures`]);
/// `why` alone when there are none.
pub fn startup_text(why: &str, names: &[String]) -> String {
    if names.is_empty() {
        return why.to_string();
    }
    format!(
        "{why}; workflow {} had `startup_failure` on this head: the owner checks Settings > Actions > General > Policies (allow pull_request_target runs)",
        names.join(", ")
    )
}

/// `<pr>@<40-hex head sha>` -> (pr, lowercase sha).
pub fn parse_target(arg: &str) -> Option<(u64, String)> {
    let (pr, sha) = arg.split_once('@')?;
    let ok = sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then_some((pr.parse().ok()?, sha.to_ascii_lowercase()))
}

/// The command that approves exactly this list; `None` when it is empty.
pub fn approve_command(ready: &[(u64, String)]) -> Option<String> {
    if ready.is_empty() {
        return None;
    }
    let args: Vec<String> = ready
        .iter()
        .map(|(pr, sha)| format!("{pr}@{sha}"))
        .collect();
    Some(format!("bosun approve {}", args.join(" ")))
}

/// Most PRs one owner message lists; the rest are only counted.
const MESSAGE_PRS: usize = 10;
/// Longest title in the owner message, in characters.
const MESSAGE_TITLE: usize = 50;

/// The owner's chat message (design F7) for a ready list of `(pr, head_sha, title)`.
pub struct BatchMessage {
    /// First 8 hex characters of the SHA-256 of the shown pairs' sorted `<pr>@<head>\n` lines.
    pub id: String,
    pub text: String,
    /// The shown `<pr>@<full head>` pairs, in the order shown: the binding of the message.
    pub pairs: Vec<String>,
}

/// The message id of shown `<pr>@<head>` pairs.
pub fn message_id(pairs: &[String]) -> String {
    let mut lines: Vec<String> = pairs.iter().map(|p| format!("{p}\n")).collect();
    lines.sort();
    let digest = ring::digest::digest(&ring::digest::SHA256, lines.concat().as_bytes());
    digest.as_ref()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The chat message for `ready`; titles are shown inert. `None` when nothing is ready.
pub fn batch_message(ready: &[(u64, String, String)]) -> Option<BatchMessage> {
    if ready.is_empty() {
        return None;
    }
    let shown = &ready[..ready.len().min(MESSAGE_PRS)];
    let pairs: Vec<String> = shown.iter().map(|(pr, h, _)| format!("{pr}@{h}")).collect();
    let id = message_id(&pairs);
    let mut text = if ready.len() == 1 {
        format!("1 PR waits for your approval (message {id}):")
    } else {
        format!("{} PRs wait for your approval (message {id}):", ready.len())
    };
    for (pr, head, title) in shown {
        // The full head: it is what the owner types (display only; `pairs` are unchanged).
        let title = crate::core::text::inert(title, MESSAGE_TITLE);
        text.push_str(&format!("\n- #{pr}@{head}"));
        if !title.is_empty() {
            text.push(' ');
            text.push_str(&title);
        }
    }
    if ready.len() > shown.len() {
        text.push_str(&format!("\n- … and {} more", ready.len() - shown.len()));
    }
    Some(BatchMessage { id, text, pairs })
}

/// Whether this is a Claude cloud session, whose agent proxy rewrites GitHub writes (app
/// attribution and a footer): `CCR_AGENT_PROXY_ENABLED` is `1`/`true`, or
/// `CLAUDE_CODE_REMOTE_ENVIRONMENT_TYPE` starts with `cloud`.
pub fn in_cloud(proxy_enabled: Option<&str>, environment_type: Option<&str>) -> bool {
    let proxy = proxy_enabled.map(str::trim);
    proxy.is_some_and(|v| {
        v == "1"
            || ["true", "yes", "on"]
                .iter()
                .any(|t| v.eq_ignore_ascii_case(t))
    }) || environment_type.is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("cloud"))
}

/// The owner token only goes to https, or to a loopback host (the tests' fake).
pub fn api_url_ok(url: &str) -> bool {
    let loopback = |host: &str| {
        url.strip_prefix(host)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    };
    url.starts_with("https://") || loopback("http://127.0.0.1") || loopback("http://localhost")
}

/// Where risk-check reads the enrolled approval keys: the default branch, never a PR's head.
pub const APPROVERS_PATH: &str = ".bosun/approvers.toml";

/// One enrolled key of `.bosun/approvers.toml`: `ed25519` is the base64 raw public key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproverKey {
    pub id: String,
    pub ed25519: String,
    /// `owner` (the default), `delegate` or `signer`.
    #[serde(default)]
    pub role: Role,
}

/// What a key's signature stands for. Each role signs its own message, so a signature of one
/// role never counts as the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Owner,
    Delegate,
    /// The CI signer: verifies only the autonomous form, never any other owner use.
    Signer,
    /// Signs independent review verdicts only (no-CI trust); never an approval of any form.
    Reviewer,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Delegate => "delegate",
            Role::Signer => "signer",
            Role::Reviewer => "reviewer",
        }
    }

    /// The first word of the signed message.
    fn prefix(self) -> &'static str {
        match self {
            Role::Owner => "bosun-approve",
            Role::Delegate => "bosun-delegate",
            // Nothing accepts a v1 message with this prefix: a signer signs only the autonomous form.
            Role::Signer => "bosun-signer",
            // Nothing accepts an approval signed with this prefix: a reviewer signs verdicts.
            Role::Reviewer => "bosun-reviewer",
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproversFile {
    #[serde(default)]
    key: Vec<ApproverKey>,
}

/// Parse `.bosun/approvers.toml`. Ids must be unique tokens without whitespace.
pub fn parse_approvers(text: &str) -> Result<Vec<ApproverKey>, String> {
    let file: ApproversFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    for (i, k) in file.key.iter().enumerate() {
        if k.id.is_empty() || k.id.chars().any(char::is_whitespace) {
            return Err(format!("key id {:?} is empty or has whitespace", k.id));
        }
        if file.key[..i].iter().any(|o| o.id == k.id) {
            return Err(format!("key id {:?} is listed twice", k.id));
        }
    }
    Ok(file.key)
}

/// The exact bytes a key of `role` signs. Owner and repo are lowercased (GitHub names are
/// case-insensitive), so the signer and risk-check agree however each spells them.
pub fn signed_message(role: Role, owner: &str, repo: &str, pr: u64, head: &str) -> String {
    format!(
        "{} v1 {}/{}#{pr} {head}",
        role.prefix(),
        owner.to_ascii_lowercase(),
        repo.to_ascii_lowercase()
    )
}

/// What a signed approval comment's first line says it is; each form signs its own message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `/bosun approve <head>`.
    V1,
    /// `/bosun approve <head> after-review <id>`: bound to a dismissed owner review.
    V2(u64),
    /// `/bosun approve <head> bootstrap`: an owner key in bootstrap mode (D-012).
    Bootstrap,
    /// `/bosun approve <head> autonomous`: an owner key under the autonomous policy (D-017).
    Autonomous,
}

/// The form of a comment's first line for `head`: a v2 review id is plain decimal digits without
/// a leading zero, else `None` (fail closed).
fn form(first: &str, head: &str) -> Option<Form> {
    let rest = first.strip_prefix(&format!("/bosun approve {head}"))?;
    match rest {
        "" => return Some(Form::V1),
        " bootstrap" => return Some(Form::Bootstrap),
        " autonomous" => return Some(Form::Autonomous),
        _ => {}
    }
    let id = rest.strip_prefix(" after-review ")?;
    let n: u64 = id.parse().ok()?;
    (n.to_string() == id).then_some(Form::V2(n))
}

/// The `(form, key id, base64 signature)` of each `bosun-sig ed25519 <id> <sig>` line of a
/// comment whose first line has a `Form`; empty for any other comment.
pub fn signature_lines<'a>(body: &'a str, head: &str) -> Vec<(Form, &'a str, &'a str)> {
    let mut lines = body.lines();
    let first = lines.next().unwrap_or_default().trim();
    if head.len() != 40 {
        return Vec::new();
    }
    let Some(form) = form(first, head) else {
        return Vec::new();
    };
    lines
        .filter_map(|l| {
            let parts: Vec<&str> = l.trim().split(' ').collect();
            match parts.as_slice() {
                ["bosun-sig", "ed25519", id, sig] if !id.is_empty() && !sig.is_empty() => {
                    Some((form, *id, *sig))
                }
                _ => None,
            }
        })
        .collect()
}

/// Whether `sig` is a valid ed25519 signature of `msg` by the raw 32-byte `public_key`.
pub fn verify_ed25519(public_key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    use ring::signature::{ED25519, UnparsedPublicKey};
    public_key.len() == 32
        && sig.len() == 64
        && UnparsedPublicKey::new(&ED25519, public_key)
            .verify(msg, sig)
            .is_ok()
}

/// The bytes an owner key signs to clear the withdrawal of the dismissed owner review `review`:
/// bound to that review, so it cannot be replayed after a newer dismissal.
pub fn signed_message_v2(owner: &str, repo: &str, pr: u64, head: &str, review: u64) -> String {
    format!(
        "bosun-approve v2 {}/{}#{pr} {head} after-review {review}",
        owner.to_ascii_lowercase(),
        repo.to_ascii_lowercase()
    )
}

/// The bytes an owner key signs in bootstrap mode (D-012): its own prefix, so it never verifies
/// as an owner v1 or v2 signature, nor they as it.
pub fn signed_message_bootstrap(owner: &str, repo: &str, pr: u64, head: &str) -> String {
    let (o, r) = (owner.to_ascii_lowercase(), repo.to_ascii_lowercase());
    format!("bosun-bootstrap v1 {o}/{r}#{pr} {head}")
}

/// The bytes an owner key signs under the autonomous policy (D-017): its own prefix again, so it
/// never verifies as an owner approval of any other form.
pub fn signed_message_autonomous(owner: &str, repo: &str, pr: u64, head: &str) -> String {
    let (o, r) = (owner.to_ascii_lowercase(), repo.to_ascii_lowercase());
    format!("bosun-autonomous v1 {o}/{r}#{pr} {head}")
}

/// The line a bootstrap-mode comment carries, for the reader; the first line is the marker.
pub fn bootstrap_line(until: &str) -> String {
    format!("Signed in bootstrap mode (D-012, until {until})")
}

/// The note line of an autonomous-mode signature (D-017).
pub const AUTONOMOUS_LINE: &str = "Signed in autonomous mode (D-017), not an owner answer";
/// The note line of a quorum signature (D-022).
pub const QUORUM_LINE: &str = "Signed under the quorum policy (D-022), not an owner answer";
/// The line of a quorum signature under owner delegation (D-027): it may cover the trust root.
pub const DELEGATION_LINE: &str =
    "Signed under the quorum policy (D-022) with owner delegation (D-027), not an owner answer";

/// `[approvals] policy`: who may approve gated PRs once bootstrap mode (D-012) is over (D-014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Policy {
    /// Only the owner approves; the default, so a repo without the key fails safe.
    #[default]
    Owner,
    /// The orchestrator approves R-ci changes outside the CI workflows; the owner the rest.
    OwnerGated,
    /// The orchestrator approves everything the exclusions leave to a signature.
    Orchestrator,
    /// As `Orchestrator`, gated PRs included, but only with a clean independent verdict on the
    /// head (D-017); releases, environments and secrets stay with the owner.
    Autonomous,
    /// D-022: an autonomous signature plus two counting verdicts passes on every path except the
    /// trust root (`risk::TRUST_ROOT`); needs a pin of 0.22.0 or later.
    Quorum,
    /// D-033: no approval is needed; risk-check passes a sensitive PR with a notice and five
    /// hard stops stay with the owner. Needs the release after 0.27.2.
    Unattended,
}

impl Policy {
    pub fn name(self) -> &'static str {
        match self {
            Policy::Owner => "owner",
            Policy::OwnerGated => "owner-gated",
            Policy::Orchestrator => "orchestrator",
            Policy::Autonomous => "autonomous",
            Policy::Quorum => "quorum",
            Policy::Unattended => "unattended",
        }
    }
}

/// D-012's last day; no `bootstrap_until` later than this widens the window.
pub const BOOTSTRAP_END: &str = "2026-11-30";
/// CI workflow files of every provider R-ci names: owner-class in every policy, in the window too.
/// Their permissions, environments and publish steps cannot be judged reliably from a diff.
pub const WORKFLOW_PATHS: [&str; 13] = [
    ".github/workflows/**",
    ".github/actions/**",
    // Local composite actions (`uses: ./path`) run inside a workflow.
    "**/action.yml",
    "**/action.yaml",
    ".circleci/**",
    ".gitlab-ci.yml",
    ".gitlab/ci/**",
    ".buildkite/**",
    "**/jenkinsfile",
    "azure-pipelines.y*ml",
    "bitbucket-pipelines.yml",
    ".travis.yml",
    ".drone.yml",
];

/// What decides whether an orchestrator approval (the bootstrap-form signature) counts on a PR.
pub struct OrchestratorCase<'a> {
    pub policy: Policy,
    /// `[approvals] bootstrap_until` at base, already validated.
    pub bootstrap_until: Option<&'a str>,
    /// `YYYY-MM-DD`, UTC.
    pub today: &'a str,
    /// The name of the PR's approval requirement.
    pub requirement: &'a str,
    /// `risk::bootstrap_excluded` output: always the owner.
    pub excluded: &'a [String],
    /// The ids of every matched rule.
    pub rules: &'a [&'a str],
    /// Changed paths (previous names too) in [`WORKFLOW_PATHS`].
    pub workflows: &'a [String],
    /// `risk::autonomous_excluded` output: owner-only under [`Policy::Autonomous`].
    pub autonomous_excluded: &'a [String],
    /// `risk::trust_root_changed` output: owner-only under [`Policy::Quorum`] (D-022).
    pub trust_root: &'a [String],
    /// The PR's capabilities (labels and linked task metadata, plus `weaken` for findings).
    pub capabilities: &'a [String],
    /// `[approvals] owner_delegation = "all"` at base under quorum (D-027): `trust_root` then
    /// holds only what delegation never covers (a strong secret, a base config that fails).
    pub delegated: bool,
}

/// `Ok(label for the status)` when an orchestrator approval can count, else `Err(why)`.
pub fn orchestrator_counts(c: &OrchestratorCase) -> Result<String, String> {
    if c.policy == Policy::Unattended {
        return Err("unattended policy (D-033): no signature is needed or counted".into());
    }
    // D-022 decides before the R-weaken refusals: the quorum covers everything but the trust root.
    // risk-check adds the verdict, signature and halt conditions.
    if c.policy == Policy::Quorum {
        if c.trust_root.is_empty() {
            if c.delegated {
                return Ok("quorum with owner delegation, D-022, D-027".into());
            }
            return Ok("quorum, D-022".into());
        }
        return Err(format!(
            "quorum (D-022) never covers the trust root ({}): the owner approves",
            c.trust_root.join(", ")
        ));
    }
    // A weakened gate is the owner's under every policy and in the window (owner decision).
    if c.rules.contains(&"R-weaken") {
        return Err("a PR that weakens a gate (R-weaken) always needs the owner".into());
    }
    // The capability counts too, whatever rule id carries it.
    if c.capabilities.iter().any(|x| x == "weaken") {
        return Err("a PR with the weaken capability always needs the owner".into());
    }
    // D-017 decides first: its own exclusions only, and risk-check adds the verdict condition.
    if c.policy == Policy::Autonomous {
        if c.autonomous_excluded.is_empty() {
            return Ok("autonomous mode, D-017".into());
        }
        return Err(format!(
            "autonomous mode (D-017) never covers {}: the owner approves",
            c.autonomous_excluded.join(", ")
        ));
    }
    if c.requirement != "owner" {
        return Err(format!(
            "the PR needs {}, not the owner class",
            c.requirement
        ));
    }
    if !c.excluded.is_empty() {
        return Err(format!(
            "the PR touches {}, which always needs the owner",
            c.excluded.join(", ")
        ));
    }
    if !c.workflows.is_empty() {
        return Err(format!(
            "the PR changes {}: a CI workflow always needs the owner (D-014)",
            c.workflows.join(", ")
        ));
    }
    let end = c.bootstrap_until.map(|u| u.min(BOOTSTRAP_END));
    if end.is_some_and(|e| c.today <= e) {
        // The rest of R-gov (hook settings, REVIEW.md, plans, agent instructions) and production
        // writes are not `BOOTSTRAP_EXCLUDED` paths, yet the window never covers them either.
        let gated: Vec<&str> = (c.rules.iter().copied())
            .filter(|r| ["R-gov", "R-prod-write", "R-oneoff-size"].contains(r))
            .collect();
        if !gated.is_empty() {
            return Err(format!(
                "bootstrap mode (D-012) never covers {}: the owner approves",
                gated.join(", ")
            ));
        }
        return Ok("bootstrap mode, D-012".into());
    }
    let window = match end {
        Some(e) => format!("bootstrap mode ended on {e}, D-012"),
        None => "bootstrap mode is off: `[approvals] bootstrap_until` is not set, D-012".into(),
    };
    let label = |p: Policy| Ok(format!("policy {}, D-014", p.name()));
    match c.policy {
        Policy::Orchestrator => label(c.policy),
        Policy::Autonomous | Policy::Quorum | Policy::Unattended => unreachable!("decided above"),
        Policy::Owner => Err(format!(
            "approval policy owner: only the owner approves ({window})"
        )),
        Policy::OwnerGated => {
            let other: Vec<&str> = (c.rules.iter().copied()).filter(|r| *r != "R-ci").collect();
            if other.is_empty() {
                return label(c.policy);
            }
            Err(format!(
                "approval policy owner-gated: only R-ci changes outside workflows; {} need the owner ({window})",
                other.join(", ")
            ))
        }
    }
}

/// The line a comment signed under an approval policy (not the bootstrap window) carries.
pub fn policy_line(p: Policy) -> String {
    format!("Signed under approval policy {} (D-014)", p.name())
}

/// The trusted `risk-check` status waits for an owner and lists R-ci alone.
pub fn only_r_ci(statuses: &[Stat]) -> bool {
    let waiting = status(statuses, "risk-check")
        .filter(|s| s.state == "failure" && s.description.starts_with(WAITING_PREFIX));
    waiting.is_some_and(|s| risk_ids(&s.description) == ["R-ci"])
}

/// Files that decide who approves: a PR that changes one (or renames one away) never passes on a
/// signed approval, owner or delegate key, so a compromised key cannot enroll keys or owners.
/// Also the org decisions index and D-022, which name the trust root and the quorum (D-022
/// names its own row as trust root), as the keelstack monorepo keeps them in `decisions/`.
/// And `.bosun/bosun.toml`, whose `[approvals]` table sets the approval policy (D-022): as a
/// whole file, so every edit of it (`[[folders]]`, which also names the code roots, `[slack]`,
/// any table) is owner-signed only. And what applies this list to the next PR: the risk rules
/// (`.bosun/risk.toml`) and the workflows that run risk-check, the verdict, the signer, the
/// main-open check and the review; a signed PR that weakened one would have every later PR
/// judged by the weakened copy. Dependency manifests (`Cargo.toml`, `Cargo.lock`) are no trust
/// files: they are owner-approved under R-deps.
pub const TRUST_FILES: [&str; 21] = [
    APPROVERS_PATH,
    APPROVALS_CONFIG,
    "governance/owners.toml",
    "CODEOWNERS",
    ".github/CODEOWNERS",
    "docs/CODEOWNERS",
    DECISIONS_INDEX,
    DECISION_TRUST_ROOT,
    DECISION_CHAT_APPROVALS,
    ".bosun/risk.toml",
    ".github/workflows/risk.yml",
    ".github/workflows/verdict.yml",
    ".github/workflows/signer.yml",
    ".github/workflows/main-open.yml",
    ".github/workflows/review.yml",
    ".github/workflows/risk.yaml",
    ".github/workflows/verdict.yaml",
    ".github/workflows/signer.yaml",
    ".github/workflows/main-open.yaml",
    ".github/workflows/review.yaml",
    // What the judge is pinned by.
    ".bosun/pins.toml",
];

/// What bosun's own build reads at the repo root: the toolchain and cargo's config. Trust files
/// only in a repo that has bosun's code (a code root), where they are on the critical floor
/// through `APPROVAL_CODE_PATHS`; in any other repo they are ordinary R-ci tool files.
pub const TRUST_BUILD_FILES: [&str; 4] = [
    "rust-toolchain.toml",
    "rust-toolchain",
    ".cargo/config",
    ".cargo/config.toml",
];

/// What the quorum adds to [`TRUST_BUILD_FILES`] at the repo root when there is a code root: the
/// workspace manifest and lockfile that build the judge. Quorum trust root only
/// (`risk::trust_root_changed`), not trust files of every policy: a signed approval may still
/// cover a dependency bump where the policy is not quorum (R-deps).
pub const QUORUM_BUILD_FILES: [&str; 2] = ["Cargo.toml", "Cargo.lock"];

/// The bosun config that holds `[approvals]` (D-022 trust root).
pub const APPROVALS_CONFIG: &str = ".bosun/bosun.toml";

/// bosun's code that decides who approves: the risk path lists (`CRITICAL_PATHS` and the floor
/// in `src/core/risk.rs`), this trust list, and the code that applies them: risk-check
/// (`src/cli/risk_check.rs`, which also reads the code roots), the folder re-rooting
/// (`src/core/folders.rs`), the glob matcher (`src/core/glob.rs`), and the verdict quorum:
/// `APPROVE_MIN` and the verdict rules (`src/core/verdict.rs`), the verdict command that records
/// and applies them (`src/cli/verdict.rs`) and the approval carry-over (`src/core/carry.rs`,
/// `src/cli/carry_over.rs`). Trust files only under a code root (where bosun's code is: the repo
/// root of bosun itself, `bosun/` in the monorepo), so another repo's `src/core/risk.rs` is no
/// trust file. Entries are globs (`**` for a folder), matched by [`is_trust_path`].
pub const TRUST_CODE_FILES: [&str; 30] = [
    "src/core/risk.rs",
    "src/core/approve.rs",
    "src/cli/risk_check.rs",
    "src/core/folders.rs",
    "src/core/glob.rs",
    "src/core/verdict.rs",
    "src/cli/verdict.rs",
    "src/core/carry.rs",
    "src/cli/carry_over.rs",
    // Every other file that judges or gates a merge: the default rules, the lease check, the
    // output envelope, `bosun merge` and its gates, the gate and hook code and the guard.
    "src/core/risk_default.toml",
    "src/core/lease.rs",
    "src/output.rs",
    "src/cli/pr_no_ci.rs",
    "src/cli/merge.rs",
    "src/cli/merge_gates.rs",
    "src/gates/**",
    "src/hooks/**",
    "src/core/guard.rs",
    "src/core/guard/**",
    // What those call to judge: the PR gates and stamps, test integrity, the review packs, the
    // budget and local risk checks, the lockfile merge (carry rule 6), state and plan parsing.
    "src/cli/pr.rs",
    "src/cli/stamps.rs",
    "src/cli/test_integrity.rs",
    "src/cli/review_ci.rs",
    "src/cli/review_pack.rs",
    "src/cli/budget.rs",
    "src/cli/risk_local.rs",
    "src/core/lockmerge.rs",
    "src/core/state.rs",
    "src/core/plan.rs",
    "src/core/shape.rs",
];

/// bosun's own code under quorum, as a rule and not a list of files: everything that builds or
/// decides the judge. Every file under a code root's `src/` and `profiles/` (the gate profiles),
/// its manifest, build script and launchers, so a new file needs no list edit. A superset of
/// [`TRUST_CODE_FILES`] (the trust files of every policy); `risk::trust_root_changed` uses it.
pub const QUORUM_CODE_FILES: [&str; 6] = [
    "src/**",
    "profiles/**",
    // Compiled into the binary with `include_str!` (adopt.rs).
    "channel/**",
    "Cargo.toml",
    "build.rs",
    "npm/**",
];

/// The org decisions index (D-002), read in place in the monorepo.
pub const DECISIONS_INDEX: &str = "decisions/DECISIONS.md";
/// D-022, whose row and file set the trust root and the merge quorum.
pub const DECISION_TRUST_ROOT: &str = "decisions/decisions/022-hands-off-approvals.md";
/// D-025, which retired chat approvals: the approval channels are part of the trust root.
pub const DECISION_CHAT_APPROVALS: &str = "decisions/decisions/025-chat-approvals-retired.md";

/// The changed trust files among `(path, previous path)` pairs.
pub fn trust_files_changed<'a>(
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Vec<String> {
    trust_files_changed_in(files, &[])
}

/// [`TRUST_FILES`] at the root and under each of `roots` (bosun's folder in a monorepo), and
/// [`TRUST_BUILD_FILES`] at the root when there is a code root, and
/// [`TRUST_CODE_FILES`] under each of `roots` (`""` is the repo root).
pub fn trust_files_in(roots: &[String]) -> Vec<String> {
    let mut out: Vec<String> = TRUST_FILES.iter().map(|t| t.to_string()).collect();
    if !roots.is_empty() {
        out.extend(TRUST_BUILD_FILES.iter().map(|t| t.to_string()));
    }
    for r in roots {
        out.extend(super::folders::under(r, &TRUST_FILES));
        out.extend(super::folders::under(r, &TRUST_CODE_FILES));
    }
    out.sort();
    out.dedup();
    out
}

/// Whether `path` is one of `trust` (entries of [`trust_files_in`]: exact paths or globs).
pub fn is_trust_path<S: AsRef<str>>(trust: &[S], path: &str) -> bool {
    trust.iter().any(|t| {
        let t = t.as_ref();
        // As the quorum check (`risk::trust_root_changed`): any case, and `..` is a hit.
        t == path
            || path.split('/').any(|s| s == "..")
            || super::glob::Glob::parse(t).is_ok_and(|g| super::risk::matches_any_case(&g, path))
    })
}

/// [`trust_files_changed`] with the trust files also under each of `roots`.
pub fn trust_files_changed_in<'a>(
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    roots: &[String],
) -> Vec<String> {
    let trust = trust_files_in(roots);
    files
        .into_iter()
        .filter(|(p, prev)| {
            std::iter::once(*p)
                .chain(*prev)
                .any(|x| is_trust_path(&trust, x))
        })
        .map(|(p, _)| p.to_string())
        .collect()
}

/// The comment `bosun approve --sign-key` posts; `note` is a line for the reader.
pub fn signed_comment(
    head: &str,
    form: Form,
    note: Option<&str>,
    key_id: &str,
    sig_b64: &str,
) -> String {
    let tail = match form {
        Form::V1 => String::new(),
        Form::V2(r) => format!(" after-review {r}"),
        Form::Bootstrap => " bootstrap".into(),
        Form::Autonomous => " autonomous".into(),
    };
    let note = note.map_or(String::new(), |n| format!("{n}\n"));
    format!("/bosun approve {head}{tail}\n{note}bosun-sig ed25519 {key_id} {sig_b64}")
}

/// Whether `session`'s newest registry record is an orchestrator: it has no parent and is a
/// root (depth 1) or origin `local` or `slack`, never origin `spawned` or `routine` (parent and
/// depth are self-declared, the origin is not a claim of authority), and it has not expired at `now` (the registry
/// parses `expires` on load; one that did not parse never reaches here). Wave agent ids
/// (`S/task`, any `/`) never are.
pub fn is_orchestrator(members: &[Member], session: &str, now: Timestamp) -> bool {
    if session.is_empty() || session.contains('/') {
        return false;
    }
    members
        .iter()
        .filter(|m| m.session == session)
        .max_by_key(|m| m.comment_id)
        .is_some_and(|m| {
            m.parent.is_none()
                && m.expires.0 > now.0
                && !matches!(m.origin.as_str(), "spawned" | "routine")
                && (m.depth == 1 || matches!(m.origin.as_str(), "local" | "slack"))
        })
}

/// The id bosun puts in an approval question: `<pr>-<short head>-<unix secs>`.
pub fn question_id(pr: u64, head: &str, unix: i64) -> String {
    let short: String = head.chars().take(7).collect();
    format!("{pr}-{short}-{unix}")
}

const READY_MARKER: &str = "<!-- bosun:ready v1 head=";

/// The no-CI summary `bosun pr --ready` posts per head; `risk`: `normal` or `high: <ids>`.
pub fn ready_summary(
    head: &str,
    gates: &[String],
    risk: &str,
    verdict: &str,
    approval: Option<&str>,
) -> String {
    format!(
        "/bosun ready {head}\n\n- gates: {}\n- risk: {risk}\n- verdict: {verdict}\n- approval: {}\n\n{READY_MARKER}{head} -->",
        gates.join(", "),
        approval.unwrap_or("none")
    )
}

/// `body` is a ready summary of `head`: its first line and its marker both name it.
pub fn parse_ready_summary(body: &str, head: &str) -> bool {
    let mut lines = body.lines();
    lines.next() == Some(format!("/bosun ready {head}").as_str())
        && lines.any(|l| l == format!("{READY_MARKER}{head} -->"))
}

fn summary_field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("- {name}: ");
    body.lines().find_map(|l| l.strip_prefix(prefix.as_str()))
}

/// No-CI readiness from the newest summary of the head: high risk with no approval waits.
pub fn summary_readiness(summary: Option<&str>) -> (Readiness, String) {
    let Some(body) = summary else {
        return (Readiness::NotWaiting, String::new());
    };
    let verdict = summary_field(body, "verdict")
        .unwrap_or_default()
        .to_string();
    let risk = summary_field(body, "risk").unwrap_or_default();
    let waiting = risk.starts_with("high") && summary_field(body, "approval") == Some("none");
    let r = match risk {
        _ if waiting => Readiness::Ready(risk_ids(risk)),
        "normal" => Readiness::NotWaiting,
        r if r.starts_with("high") => Readiness::NotWaiting,
        // An unreadable risk line is no "normal": the board says so.
        _ => Readiness::Waiting("its ready summary has no readable risk line"),
    };
    (r, verdict)
}

#[cfg(test)]
mod tests {

    const H: &str = "abcdef1234567890abcdef1234567890abcdef12";

    fn member(session: &str, origin: &str, parent: Option<&str>, depth: u32, id: u64) -> Member {
        Member {
            session: session.into(),
            origin: origin.into(),
            area: None,
            parent: parent.map(Into::into),
            depth,
            expires: crate::time::Timestamp(1000),
            slack: None,
            comment_id: id,
        }
    }

    /// D-022 trust root: `[approvals]` in `.bosun/bosun.toml` and the risk path list in
    /// `src/core/risk.rs` (and the trust list itself) need the owner, never a signature: at the
    /// repo root (bosun's own repo) and under bosun's folder in a monorepo.
    #[test]
    fn approvals_config_and_risk_code_are_trust_files() {
        let mono = vec!["bosun".to_string()];
        for (p, roots) in [
            (".bosun/bosun.toml", &[][..]),
            ("bosun/.bosun/bosun.toml", &mono[..]),
            ("src/core/risk.rs", &[String::new()][..]),
            ("src/core/approve.rs", &[String::new()][..]),
            ("bosun/src/core/risk.rs", &mono[..]),
            ("bosun/src/core/approve.rs", &mono[..]),
        ] {
            let t = trust_files_changed_in([(p, None)], roots);
            assert_eq!(t, [p], "{p}");
            // A rename away counts too.
            let t = trust_files_changed_in([("x.rs", Some(p))], roots);
            assert_eq!(t, ["x.rs"], "{p}");
        }
        // bosun's code is a trust file only where bosun's code is (a code root).
        assert!(trust_files_changed_in([("src/core/risk.rs", None)], &[]).is_empty());
        assert!(trust_files_changed_in([("splice/src/core/risk.rs", None)], &mono).is_empty());
    }

    /// The code and files that apply the trust list are trust files too: a signed PR that weakened
    /// them would have the next PR judged by the weakened code (the risk rules, the code roots, the
    /// glob matcher, and the workflows that run risk-check, verdict and the signer).
    #[test]
    fn the_code_and_files_that_apply_the_trust_list_are_trust_files() {
        let mono = vec!["bosun".to_string()];
        for p in [
            ".bosun/risk.toml",
            ".github/workflows/risk.yml",
            ".github/workflows/verdict.yml",
            ".github/workflows/signer.yml",
            ".github/workflows/main-open.yml",
            ".github/workflows/review.yml",
            ".github/workflows/risk.yaml",
            ".github/workflows/verdict.yaml",
            ".github/workflows/signer.yaml",
            ".github/workflows/main-open.yaml",
            ".github/workflows/review.yaml",
        ] {
            assert_eq!(trust_files_changed_in([(p, None)], &[]), [p], "{p}");
            assert_eq!(trust_files_changed_in([(p, None)], &mono), [p], "{p}");
            assert!(trust_files_in(&mono).contains(&p.to_string()), "{p}");
        }
        for p in [
            "src/cli/risk_check.rs",
            "src/core/folders.rs",
            "src/core/glob.rs",
            "src/core/verdict.rs",
            "src/cli/verdict.rs",
            "src/core/carry.rs",
            "src/cli/carry_over.rs",
        ] {
            let at_root = trust_files_changed_in([(p, None)], &[String::new()]);
            assert_eq!(at_root, [p], "{p}");
            let q = format!("bosun/{p}");
            assert_eq!(
                trust_files_changed_in([(q.as_str(), None)], &mono),
                [q.as_str()]
            );
            // Only under a code root, never another folder's `src/`.
            assert!(trust_files_changed_in([(p, None)], &[]).is_empty(), "{p}");
            let other = format!("splice/{p}");
            assert!(trust_files_changed_in([(other.as_str(), None)], &mono).is_empty());
        }
    }

    /// Every file the judge reads is a trust file: the build inputs at the repo root, the pins, and
    /// the gate, hook, guard and merge code (under each code root), by glob.
    #[test]
    fn trust_root_is_re_rooted_under_each_code_root() {
        let mono = vec!["bosun".to_string()];
        let at_root = vec![String::new()];
        assert_eq!(
            trust_files_changed_in([(".bosun/pins.toml", None)], &[]),
            [".bosun/pins.toml"]
        );
        assert_eq!(
            trust_files_changed_in([(".bosun/pins.toml", None)], &mono),
            [".bosun/pins.toml"]
        );
        // Any case, as the quorum check: a case-insensitive filesystem has one file.
        assert_eq!(
            trust_files_changed_in([(".Bosun/Pins.toml", None)], &mono),
            [".Bosun/Pins.toml"]
        );
        assert!(is_trust_path(&["src/gates/**"], "src/Gates/mod.rs"));
        // The build inputs at the repo root: trust files where bosun's code is, in a monorepo too;
        // in any other repo they are plain tool files.
        for p in TRUST_BUILD_FILES {
            assert_eq!(trust_files_changed_in([(p, None)], &mono), [p], "{p}");
            assert_eq!(trust_files_changed_in([(p, None)], &at_root), [p], "{p}");
            assert!(trust_files_changed_in([(p, None)], &[]).is_empty(), "{p}");
        }
        for p in [
            "src/core/risk_default.toml",
            "src/core/lease.rs",
            "src/output.rs",
            "src/cli/pr_no_ci.rs",
            "src/cli/merge.rs",
            "src/cli/merge_gates.rs",
            "src/gates/ts.rs",
            "src/gates/sub/deep.rs",
            "src/hooks/pre_tool_use.rs",
            "src/core/guard.rs",
            "src/core/guard/writes.rs",
        ] {
            let at_root = trust_files_changed_in([(p, None)], &[String::new()]);
            assert_eq!(at_root, [p], "{p}");
            let q = format!("bosun/{p}");
            assert_eq!(
                trust_files_changed_in([(q.as_str(), None)], &mono),
                [q.as_str()],
                "{q}"
            );
            assert!(trust_files_changed_in([(p, None)], &[]).is_empty(), "{p}");
            let other = format!("splice/{p}");
            assert!(trust_files_changed_in([(other.as_str(), None)], &mono).is_empty());
        }
        // A near miss is no trust file.
        assert!(
            trust_files_changed_in([("src/core/guarded.rs", None)], &[String::new()]).is_empty()
        );
    }
    /// The trust files of every policy are a subset of the quorum trust root: a path a signed
    /// approval may not cover is never one a quorum may cover.
    #[test]
    fn every_trust_file_is_quorum_trust_root() {
        for roots in [vec![], vec![String::new()], vec!["bosun".to_string()]] {
            for t in trust_files_in(&roots) {
                let p = t.replace("**", "x/y").replace('*', "z");
                assert_eq!(
                    super::super::risk::trust_root_changed(&[(p.as_str(), None)], &roots),
                    [p.as_str()],
                    "{t}"
                );
            }
        }
    }

    #[test]
    fn orchestrator_root_local_slack() {
        let m = vec![
            member("root", "local", None, 1, 1),
            member("loc", "local", Some("root"), 2, 2),
            member("slk", "slack", Some("root"), 2, 3),
            member("kid", "spawned", Some("root"), 2, 4),
            member("S/1", "local", None, 1, 5),
        ];
        let is_orchestrator = |m: &[Member], s: &str| super::is_orchestrator(m, s, Timestamp(100));
        assert!(is_orchestrator(&m, "root"));
        assert!(!is_orchestrator(&m, "loc"), "origin local with a parent");
        assert!(!is_orchestrator(&m, "slk"), "origin slack with a parent");
        assert!(!is_orchestrator(&m, "kid"));
        assert!(!is_orchestrator(&m, "S/1"));
        // A self-declared root (no parent, depth 1) of origin spawned or routine is no one.
        let fake = vec![
            member("sp", "spawned", None, 1, 1),
            member("rt", "routine", None, 1, 2),
        ];
        assert!(!is_orchestrator(&fake, "sp"));
        assert!(!is_orchestrator(&fake, "rt"));
        assert!(!is_orchestrator(&m, "nobody"));
        assert!(!is_orchestrator(&m, ""));
        let mut free = vec![
            member("loc", "local", None, 2, 1),
            member("slk", "slack", None, 2, 2),
        ];
        assert!(is_orchestrator(&free, "loc"));
        assert!(is_orchestrator(&free, "slk"));
        // Expiry is honoured: expired at `now` (equal counts as expired).
        free[0].expires = Timestamp(100);
        assert!(!is_orchestrator(&free, "loc"));
        free[0].expires = Timestamp(101);
        assert!(is_orchestrator(&free, "loc"));
        // The newest record for a session wins.
        let later = vec![
            member("x", "local", None, 1, 1),
            member("x", "spawned", Some("p"), 2, 9),
        ];
        assert!(!is_orchestrator(&later, "x"));
        let rev = vec![
            member("x", "spawned", Some("p"), 2, 9),
            member("x", "local", None, 1, 1),
        ];
        assert!(!is_orchestrator(&rev, "x"));
    }

    #[test]
    fn question_id_format() {
        assert_eq!(question_id(12, H, 1_700_000_000), "12-abcdef1-1700000000");
    }

    fn case<'a>(policy: Policy, until: Option<&'a str>, today: &'a str) -> OrchestratorCase<'a> {
        OrchestratorCase {
            policy,
            bootstrap_until: until,
            today,
            requirement: "owner",
            excluded: &[],
            rules: &["R-ci"],
            workflows: &[],
            autonomous_excluded: &[],
            trust_root: &[],
            capabilities: &[],
            delegated: false,
        }
    }

    #[test]
    fn quorum_decides_before_weaken_and_ignores_every_exclusion_but_the_trust_root() {
        let w = vec![".github/workflows/ci.yml".to_string()];
        let x = vec!["hoist.toml".to_string(), "R-secrets".to_string()];
        let caps = vec!["weaken".to_string()];
        let mut c = case(Policy::Quorum, None, "2027-01-01");
        c.requirement = "owner";
        c.rules = &["R-weaken", "R-gate", "R-gov", "R-ci", "R-secrets", "R-deps"];
        c.excluded = &w;
        c.workflows = &w;
        c.autonomous_excluded = &x;
        c.capabilities = &caps;
        assert_eq!(orchestrator_counts(&c).unwrap(), "quorum, D-022");
        let t = vec![".bosun/approvers.toml".to_string()];
        c.trust_root = &t;
        let why = orchestrator_counts(&c).unwrap_err();
        assert!(
            why.contains("D-022") && why.contains(".bosun/approvers.toml") && why.contains("owner"),
            "{why}"
        );
        assert_eq!(Policy::Quorum.name(), "quorum");
        assert_eq!(Policy::Unattended.name(), "unattended");
        let p: Policy = serde_json::from_str("\"unattended\"").unwrap();
        assert_eq!(p, Policy::Unattended);
        let c = case(Policy::Unattended, None, "2027-01-01");
        assert_eq!(
            orchestrator_counts(&c),
            Err("unattended policy (D-033): no signature is needed or counted".into())
        );
    }

    #[test]
    fn autonomous_still_refuses_weaken_and_ignores_the_trust_root_field() {
        let t = vec![".bosun/approvers.toml".to_string()];
        let mut c = case(Policy::Autonomous, None, "2027-01-01");
        c.trust_root = &t;
        assert_eq!(orchestrator_counts(&c).unwrap(), "autonomous mode, D-017");
        c.rules = &["R-weaken"];
        assert!(orchestrator_counts(&c).unwrap_err().contains("R-weaken"));
    }

    #[test]
    fn a_quorum_waiting_status_is_not_an_owner_wait() {
        let mut s = base();
        s[0].description =
            "high risk, quorum (D-022): 2 clean verdicts and orchestrator signature needed: R-ci"
                .into();
        assert_eq!(readiness(&s, &[]), Readiness::NotWaiting);
        assert!(!s[0].description.starts_with(WAITING_PREFIX));
    }

    #[test]
    fn autonomous_decides_first_and_only_the_exclusions_stop_it() {
        let w = vec![".github/workflows/ci.yml".to_string()];
        let mut c = case(Policy::Autonomous, None, "2027-01-01");
        c.requirement = "two-verdicts";
        c.excluded = &w;
        c.workflows = &w;
        assert_eq!(orchestrator_counts(&c).unwrap(), "autonomous mode, D-017");
        let x = vec!["hoist.toml".to_string(), "R-secrets".to_string()];
        c.autonomous_excluded = &x;
        let why = orchestrator_counts(&c).unwrap_err();
        assert!(
            why.contains("D-017") && why.contains("hoist.toml, R-secrets"),
            "{why}"
        );
        // Other policies ignore the field.
        let mut c = case(Policy::Orchestrator, None, "2027-01-01");
        c.autonomous_excluded = &x;
        assert_eq!(
            orchestrator_counts(&c).unwrap(),
            "policy orchestrator, D-014"
        );
        assert_eq!(Policy::Autonomous.name(), "autonomous");
    }

    #[test]
    fn an_autonomous_waiting_status_is_not_an_owner_wait() {
        let mut s = base();
        s[0].description = "high risk, autonomous mode (D-017): clean verdict and orchestrator signature needed: R-ci".into();
        assert_eq!(readiness(&s, &[]), Readiness::NotWaiting);
    }

    #[test]
    fn r_weaken_never_counts_for_the_orchestrator() {
        let rules = ["R-ci", "R-weaken"];
        for p in [
            Policy::Owner,
            Policy::OwnerGated,
            Policy::Orchestrator,
            Policy::Autonomous,
        ] {
            for (until, today) in [(Some("2026-11-30"), "2026-11-10"), (None, "2026-12-01")] {
                let mut c = case(p, until, today);
                c.rules = &rules;
                let why = orchestrator_counts(&c).unwrap_err();
                assert!(why.contains("R-weaken"), "{p:?} {until:?}: {why}");
            }
        }
    }

    #[test]
    fn the_weaken_capability_never_counts_for_the_orchestrator() {
        let caps = vec!["weaken".to_string()];
        for p in [Policy::Orchestrator, Policy::Autonomous] {
            let mut c = case(p, Some("2026-11-30"), "2026-11-10");
            c.rules = &["R-gate-loosen"];
            c.capabilities = &caps;
            let why = orchestrator_counts(&c).unwrap_err();
            assert!(why.contains("weaken"), "{p:?}: {why}");
        }
    }

    #[test]
    fn the_window_counts_through_its_last_day_and_is_capped() {
        let ok = |c: &OrchestratorCase| orchestrator_counts(c).unwrap();
        let c = case(Policy::Owner, Some("2026-11-30"), "2026-11-30");
        assert_eq!(ok(&c), "bootstrap mode, D-012");
        let c = case(Policy::Owner, Some("2027-06-30"), "2026-11-30");
        assert_eq!(ok(&c), "bootstrap mode, D-012");
        let c = case(Policy::Owner, Some("2027-06-30"), "2026-12-01");
        let why = orchestrator_counts(&c).unwrap_err();
        assert!(why.contains("2026-11-30") && why.contains("D-012"), "{why}");
        let c = case(Policy::Owner, None, "2026-11-10");
        assert!(orchestrator_counts(&c).unwrap_err().contains("is off"));
    }

    #[test]
    fn the_window_never_covers_the_rest_of_r_gov_or_production_writes() {
        for r in ["R-gov", "R-prod-write", "R-oneoff-size"] {
            let mut c = case(Policy::Owner, Some("2026-11-30"), "2026-11-10");
            let rules = ["R-ci", r];
            c.rules = &rules;
            let why = orchestrator_counts(&c).unwrap_err();
            assert!(why.contains(r) && why.contains("D-012"), "{why}");
            // After the window the policy decides, as before.
            let mut c = case(Policy::Orchestrator, None, "2026-12-01");
            c.rules = &rules;
            assert!(orchestrator_counts(&c).is_ok(), "{r}");
        }
    }

    #[test]
    fn after_the_window_the_policy_decides() {
        let c = case(Policy::OwnerGated, None, "2026-12-01");
        assert_eq!(
            orchestrator_counts(&c).unwrap(),
            "policy owner-gated, D-014"
        );
        let mut c = case(Policy::OwnerGated, None, "2026-12-01");
        c.rules = &["R-ci", "R-gov"];
        assert!(orchestrator_counts(&c).unwrap_err().contains("R-gov"));
        let w = vec![".github/workflows/ci.yml".to_string()];
        let mut c = case(Policy::OwnerGated, None, "2026-12-01");
        c.workflows = &w;
        assert!(orchestrator_counts(&c).unwrap_err().contains("ci.yml"));
        let mut c = case(Policy::Orchestrator, None, "2026-12-01");
        c.rules = &["R-gov"];
        assert_eq!(
            orchestrator_counts(&c).unwrap(),
            "policy orchestrator, D-014"
        );
        // A workflow always needs the owner, in every policy and in the window.
        c.workflows = &w;
        assert!(orchestrator_counts(&c).unwrap_err().contains("D-014"));
        let mut c = case(Policy::Orchestrator, Some("2026-11-30"), "2026-11-10");
        c.workflows = &w;
        assert!(orchestrator_counts(&c).unwrap_err().contains("ci.yml"));
        assert_eq!(Policy::default(), Policy::Owner);
        let c = case(Policy::Owner, None, "2026-12-01");
        assert!(
            orchestrator_counts(&c)
                .unwrap_err()
                .contains("only the owner")
        );
    }

    #[test]
    fn excluded_paths_and_other_classes_never_count() {
        let ex = vec!["hoist.toml".to_string()];
        for p in [Policy::Owner, Policy::OwnerGated, Policy::Orchestrator] {
            let mut c = case(p, Some("2026-11-30"), "2026-11-10");
            c.excluded = &ex;
            assert!(orchestrator_counts(&c).unwrap_err().contains("hoist.toml"));
            let mut c = case(p, Some("2026-11-30"), "2026-11-10");
            c.requirement = "two-verdicts";
            assert!(
                orchestrator_counts(&c)
                    .unwrap_err()
                    .contains("two-verdicts")
            );
        }
    }
    use super::*;

    fn st(context: &str, state: &str, description: &str) -> Stat {
        by(context, state, description, TRUSTED_CREATOR)
    }

    fn by(context: &str, state: &str, description: &str, creator: &str) -> Stat {
        Stat {
            context: context.into(),
            state: state.into(),
            description: description.into(),
            creator: creator.into(),
        }
    }

    fn run(id: u64, conclusion: Option<&str>, at: &str) -> Run {
        Run {
            id,
            name: "ci-ok".into(),
            conclusion: conclusion.map(String::from),
            at: at.into(),
            app: TRUSTED_APP.into(),
        }
    }

    fn base() -> Vec<Stat> {
        vec![
            st(
                "risk-check",
                "failure",
                "high risk, owner approval needed: R-gov, R-ci",
            ),
            st("review-verdict", "success", "approved"),
        ]
    }

    #[test]
    fn risk_ids_come_after_the_colon() {
        assert_eq!(
            risk_ids("high risk, owner approval needed: R-gov, R-ci"),
            ["R-gov", "R-ci"]
        );
        assert!(risk_ids("high risk, owner approval needed").is_empty());
        let unlinked = "high risk, owner approval needed (links no task, so verdicts cannot count): R-gov, R-ci-review";
        assert!(unlinked.starts_with(WAITING_PREFIX));
        assert_eq!(risk_ids(unlinked), ["R-gov", "R-ci-review"]);
    }

    #[test]
    fn ready_needs_waiting_verdict_and_ci() {
        let runs = [run(1, Some("success"), "2026-10-22T10:00:00Z")];
        assert_eq!(
            readiness(&base(), &runs),
            Readiness::Ready(vec!["R-gov".into(), "R-ci".into()])
        );
    }

    #[test]
    fn newest_status_and_run_decide() {
        let mut s = base();
        s[1].state = "failure".into();
        let runs = [run(1, Some("success"), "t1")];
        assert_eq!(
            readiness(&s, &runs),
            Readiness::Waiting("review-verdict not green")
        );
        // A newer failed run beats an older success, in either list order.
        let runs = [run(2, Some("failure"), "t2"), run(1, Some("success"), "t1")];
        assert_eq!(
            readiness(&base(), &runs),
            Readiness::Waiting("ci-ok not green")
        );
        // Same time: the higher id is newer. An unfinished newest run is not green.
        let runs = [run(1, Some("success"), "t1"), run(2, None, "t1")];
        assert!(!ci_green(&runs));
        // The first (newest) trusted status of a context decides.
        let s = [
            st("review-verdict", "failure", ""),
            st("review-verdict", "success", ""),
        ];
        assert!(status(&s, "review-verdict").is_some_and(|s| s.state == "failure"));
    }

    #[test]
    fn statuses_from_anyone_else_do_not_count() {
        // An agent's newer statuses neither hide nor fake the Actions ones.
        let mut s = vec![
            by("review-verdict", "failure", "", "octocat"),
            by("risk-check", "success", "normal risk", "octocat"),
        ];
        s.extend(base());
        let runs = [run(1, Some("success"), "t")];
        assert!(matches!(readiness(&s, &runs), Readiness::Ready(_)));
        // Only agent statuses: nothing waits, nothing is ready.
        let forged = [
            by("risk-check", "failure", WAITING_PREFIX, "octocat"),
            by("review-verdict", "success", "", "octocat"),
        ];
        assert_eq!(readiness(&forged, &runs), Readiness::NotWaiting);
        let no_verdict = [base()[0].clone(), forged[1].clone()];
        assert_eq!(
            readiness(&no_verdict, &runs),
            Readiness::Waiting("review-verdict not green")
        );
    }

    #[test]
    fn ci_ok_counts_only_from_actions() {
        let other = Run {
            app: "some-app".into(),
            ..run(1, Some("success"), "t")
        };
        assert!(!ci_green(&[other]));
        assert!(!ci_green(&[]));
        let lint = Run {
            name: "lint".into(),
            ..run(1, Some("success"), "t")
        };
        assert!(!ci_green(&[lint]));
        // A ci-ok commit status is no replacement.
        let mut s = base();
        s.push(st("ci-ok", "success", ""));
        assert_eq!(readiness(&s, &[]), Readiness::Waiting("ci-ok not green"));
    }

    #[test]
    fn a_pending_or_errored_risk_check_waits_on_a_rerun() {
        for state in ["pending", "error"] {
            let s = [st("risk-check", state, "risk-check is judging this head")];
            assert_eq!(
                readiness(&s, &[]),
                Readiness::Waiting(
                    "risk-check pending or errored: comment `/bosun recheck` (or re-run the risk workflow) if it stays"
                ),
                "{state}"
            );
        }
        // Only the Actions token's status counts, as for every other state.
        let forged = [by("risk-check", "error", "x", "mallory")];
        assert_eq!(readiness(&forged, &[]), Readiness::NotWaiting);
    }

    #[test]
    fn other_risk_states_do_not_wait() {
        assert_eq!(readiness(&[], &[]), Readiness::NotWaiting);
        let s = [st("risk-check", "success", "normal risk")];
        assert_eq!(readiness(&s, &[]), Readiness::NotWaiting);
        let s = [st(
            "risk-check",
            "success",
            "high risk (R-gov), approved by ada",
        )];
        assert_eq!(readiness(&s, &[]), Readiness::NotWaiting);
    }

    #[test]
    fn targets_name_the_head() {
        let sha = "a".repeat(40);
        assert_eq!(parse_target(&format!("12@{sha}")), Some((12, sha.clone())));
        assert_eq!(
            parse_target(&format!("12@{}", sha.to_uppercase())),
            Some((12, sha.clone()))
        );
        for bad in [
            "12",
            "12@abc",
            "x@",
            &format!("x@{sha}"),
            &format!("1@{sha}0"),
        ] {
            assert_eq!(parse_target(bad), None, "{bad}");
        }
        assert_eq!(approve_command(&[]), None);
        assert_eq!(
            approve_command(&[(1, "a".into()), (2, "b".into())]).as_deref(),
            Some("bosun approve 1@a 2@b")
        );
    }

    fn item(pr: u64, head: &str, title: &str) -> (u64, String, String) {
        (pr, head.into(), title.into())
    }

    #[test]
    fn the_message_id_is_a_known_answer() {
        // printf '12@<40 a>\n3@<40 b>\n' | sha256sum | cut -c1-8   ("12@" sorts before "3@")
        let pairs = vec![
            format!("3@{}", "b".repeat(40)),
            format!("12@{}", "a".repeat(40)),
        ];
        assert_eq!(message_id(&pairs), "77926130");
    }

    #[test]
    fn the_batch_message_binds_the_shown_pairs() {
        assert!(batch_message(&[]).is_none());
        let h = "abcdef0123".repeat(4);
        let m = batch_message(&[item(1, &h, "`**x**`"), item(2, &h, " ")]).unwrap();
        assert_eq!(m.pairs, vec![format!("1@{h}"), format!("2@{h}")]);
        assert_eq!(m.id, message_id(&m.pairs));
        // The full head is shown: it is what the owner types.
        assert!(m.text.ends_with(&format!("\n- #1@{h} `ˋ**x**ˋ`\n- #2@{h}")));
        // D-025: no chat reply is asked for.
        assert!(!m.text.contains("Reply") && !m.text.contains("approve 1 2"));
        let many: Vec<_> = (1..=11).map(|n| item(n, &h, "t")).collect();
        let m = batch_message(&many).unwrap();
        assert_eq!(m.pairs.len(), 10);
        assert!(m.text.ends_with("\n- … and 1 more"));
        assert!(!m.text.contains("Reply"));
    }

    #[test]
    fn cloud_sessions_are_told_by_two_variables() {
        assert!(in_cloud(Some("1"), None));
        for v in ["True", "YES", "on", " 1 "] {
            assert!(in_cloud(Some(v), None), "{v}");
        }
        assert!(in_cloud(None, Some("Cloud_default")));
        assert!(!in_cloud(Some("off"), Some("local")));
        assert!(in_cloud(None, Some("cloud_default")));
        assert!(!in_cloud(Some("0"), Some("local")));
        assert!(!in_cloud(Some(""), Some("")));
        assert!(!in_cloud(None, None));
    }

    #[test]
    fn the_owner_token_goes_to_https_or_loopback_only() {
        for ok in [
            "https://api.github.com",
            "http://127.0.0.1:8080",
            "http://127.0.0.1",
            "http://localhost:9/x",
        ] {
            assert!(api_url_ok(ok), "{ok}");
        }
        for bad in [
            "http://api.github.com",
            "http://127.0.0.1.evil.com",
            "http://localhost.evil.com",
            "ftp://x",
            "",
        ] {
            assert!(!api_url_ok(bad), "{bad}");
        }
    }

    #[test]
    fn signature_lines_tell_v1_from_v2() {
        let h = "a".repeat(40);
        let sig = "bosun-sig ed25519 k1 AAAA";
        let b1 = format!("/bosun approve {h}\n{sig}");
        let v1 = signature_lines(&b1, &h);
        assert_eq!(v1, [(Form::V1, "k1", "AAAA")]);
        let b2 = format!("/bosun approve {h} after-review 42\n{sig}");
        let v2 = signature_lines(&b2, &h);
        assert_eq!(v2, [(Form::V2(42), "k1", "AAAA")]);
        let b3 = format!(
            "/bosun approve {h} bootstrap\n{}\n{sig}",
            bootstrap_line("2026-11-30")
        );
        assert_eq!(signature_lines(&b3, &h), [(Form::Bootstrap, "k1", "AAAA")]);
        let b4 = format!("/bosun approve {h} autonomous\n{sig}");
        assert_eq!(signature_lines(&b4, &h), [(Form::Autonomous, "k1", "AAAA")]);
        assert_eq!(
            signed_message_autonomous("Acme", "Widget", 3, &h),
            format!("bosun-autonomous v1 acme/widget#3 {h}")
        );
        for bad in ["", "x", "07", "-1", "1 2", "99999999999999999999999"] {
            let body = format!("/bosun approve {h} after-review {bad}\n{sig}");
            assert!(signature_lines(&body, &h).is_empty(), "{bad:?}");
            let body = format!("/bosun approve {h} bootstrap {bad}x\n{sig}");
            assert!(signature_lines(&body, &h).is_empty(), "{bad:?}");
        }
        assert_eq!(
            signed_message_v2("Acme", "Widget", 3, &h, 7),
            format!("bosun-approve v2 acme/widget#3 {h} after-review 7")
        );
        assert_eq!(
            signed_message_bootstrap("Acme", "Widget", 3, &h),
            format!("bosun-bootstrap v1 acme/widget#3 {h}")
        );
    }
}
