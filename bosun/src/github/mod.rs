//! GitHub as the shared store: the `Github` trait and its live implementation (spec §1, D28).

pub mod b64;
pub mod environments;
pub mod gate;
pub mod ghcli;
pub mod http;
pub mod types;

use http::{Http, enc};
use serde_json::{Value, json};
use types::RawGitCommit;
pub use types::{
    AppCredentials, CheckRun, Comment, Compare, GateRun, GitCommit, GitTree, Issue, Job, Label,
    PrFile, Pull, Review, RunJob, RunPull, RunPullBase, RunState, RunStep, Secret, ShaRun, Status,
    TreeEntry, WorkflowRun,
};

pub use crate::output::BosunError;
pub type Result<T> = std::result::Result<T, BosunError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
    All,
}

impl IssueState {
    pub fn as_str(self) -> &'static str {
        match self {
            IssueState::Open => "open",
            IssueState::Closed => "closed",
            IssueState::All => "all",
        }
    }
}

/// The states an issue can be moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchState {
    Open,
    Closed,
}

impl PatchState {
    pub fn as_str(self) -> &'static str {
        match self {
            PatchState::Open => "open",
            PatchState::Closed => "closed",
        }
    }
}

/// Fields to change on an issue; `None` leaves a field alone.
#[derive(Debug, Clone, Default)]
pub struct IssuePatch {
    pub title: Option<String>,
    pub body: Option<String>,
    pub state: Option<PatchState>,
    pub state_reason: Option<String>,
}

/// Compare pages read at most (3000 files, GitHub's own cap).
const MAX_COMPARE_PAGES: usize = 30;
/// GitHub lists at most this many files in a comparison.
const COMPARE_FILE_CAP: usize = 300;

/// What `GET /issues/N` says about one number.
pub enum Probe {
    Issue(Box<Issue>),
    /// 404: no such number (the numbers end here).
    Missing,
    /// Deleted (410) or transferred (301): the number is used but holds nothing for this repo.
    Gone,
}

/// A required check and the App it is pinned to (`integration_id`; `None`: any source).
pub type Pin = (String, Option<u64>);

/// Pages (of 100) that `recent_issues` reads.
pub const RECENT_PAGES: usize = 5;

/// What `permission` returns when a proxy hides the answer: not a writer, not known to lack access.
pub const UNKNOWN_PERMISSION: &str = "unknown";

/// Most pages of `GET /actions/runs?status=waiting` one read takes (100 runs a page); each
/// waiting run may cost one more `pending_deployments` read in `inbox`.
pub const WAITING_RUNS_PAGES: usize = 3;

pub trait Github {
    /// Issues (never pull requests) carrying all of `labels`.
    fn list_issues(&self, labels: &[&str], state: IssueState) -> Result<Vec<Issue>>;
    /// Issues (never pull requests) updated since `since` (RFC 3339), newest update first, at
    /// most `RECENT_PAGES` pages of 100; the flag says that more pages were left.
    fn recent_issues(&self, since: &str) -> Result<(Vec<Issue>, bool)>;
    fn get_issue(&self, number: u64) -> Result<Option<Issue>>;
    /// Like `get_issue`, but a deleted or transferred number is `Gone`, not an error.
    fn probe_issue(&self, number: u64) -> Result<Probe>;
    fn create_issue(&self, title: &str, body: &str, labels: &[&str]) -> Result<Issue>;
    fn update_issue(&self, number: u64, patch: IssuePatch) -> Result<Issue>;
    fn add_labels(&self, number: u64, labels: &[&str]) -> Result<()>;
    /// A label that is not on the issue is fine.
    fn remove_label(&self, number: u64, label: &str) -> Result<()>;
    /// Whether the repository has the label.
    fn label_exists(&self, name: &str) -> Result<bool>;
    /// Whether the branch exists on GitHub (is pushed).
    fn branch_exists(&self, name: &str) -> Result<bool>;
    /// Whether the git tag `name` exists in the repository `owner/repo`, which need not be this
    /// one (404 is `false`). Same token and API base as every other call.
    fn tag_exists_in(&self, owner: &str, repo: &str, name: &str) -> Result<bool>;
    /// Delete the label from the repository; one that does not exist is fine.
    fn delete_label(&self, name: &str) -> Result<()>;
    /// Create the label; one that already exists is fine.
    fn ensure_label(&self, name: &str, color: &str, description: &str) -> Result<()>;
    fn list_comments(&self, number: u64) -> Result<Vec<Comment>>;
    fn add_comment(&self, number: u64, body: &str) -> Result<Comment>;
    /// A user's permission on the repository (`admin`, `write`, `read` or `none`; maintain
    /// reads as `write`); `None` when GitHub does not know the user.
    fn permission(&self, user: &str) -> Result<Option<String>>;

    /// Set the time budget for all GitHub calls of this command (`None` = none).
    fn set_budget(&self, _secs: Option<u64>) {}
    /// One issue or PR comment by id; `None` when it does not exist.
    fn get_comment(&self, id: u64) -> Result<Option<Comment>>;
    fn update_comment(&self, id: u64, body: &str) -> Result<Comment>;
    /// A repository Actions variable.
    fn variable(&self, name: &str) -> Result<Variable>;
    fn get_pull(&self, number: u64) -> Result<Option<Pull>>;
    /// Pull requests in `state`; `head` is `owner:branch`.
    fn list_pulls(&self, head: Option<&str>, state: IssueState) -> Result<Vec<Pull>>;
    /// Pull requests (any state) last updated at or after `since` (RFC 3339, UTC) and some older
    /// ones: newest update first, pages read until one ends before `since`.
    fn list_pulls_updated_since(&self, since: &str) -> Result<Vec<Pull>>;
    /// Every changed file, all pages.
    fn pull_files(&self, number: u64) -> Result<Vec<PrFile>>;
    /// The files changed between two commits (`base...head`).
    fn compare_files(&self, base: &str, head: &str) -> Result<Vec<PrFile>>;
    /// Like `compare_files`, with the comparison's `status` (`ahead` when base is an ancestor).
    fn compare(&self, base: &str, head: &str) -> Result<Compare>;
    /// The git commit `sha` (tree and parents); `None` when GitHub has no such commit.
    fn commit(&self, sha: &str) -> Result<Option<GitCommit>>;
    /// The tree `sha`, recursive; `None` when GitHub has no such tree. Check `truncated`.
    fn tree(&self, sha: &str) -> Result<Option<GitTree>>;
    /// The shas of the pull request's commits (GitHub lists at most 250).
    fn pull_commits(&self, number: u64) -> Result<Vec<String>>;
    /// The messages of the pull request's commits, in one paged list (GitHub lists at most 250).
    /// An entry without a message is an error: a caller that reads closing refs fails closed.
    fn pull_commit_messages(&self, number: u64) -> Result<Vec<String>>;
    /// The first parent of commit `sha`; `None` when GitHub has no such commit or it has no parent.
    fn first_parent(&self, sha: &str) -> Result<Option<String>>;
    /// `draft` opens the pull request as a draft (REST `draft` field).
    fn create_pull(
        &self,
        title: &str,
        head: &str,
        base: &str,
        body: &str,
        draft: bool,
    ) -> Result<Pull>;
    /// Turn a pull request into a draft (`draft` true) or mark it ready for review (false);
    /// `node_id` is the pull request's. GraphQL only: a Claude Code cloud session gets the
    /// proxy refusal, which `is_ccr_refusal` recognises.
    fn set_draft(&self, node_id: &str, draft: bool) -> Result<()>;
    fn update_pull_body(&self, number: u64, body: &str) -> Result<()>;
    fn list_reviews(&self, number: u64) -> Result<Vec<Review>>;
    /// When review `review_id` was dismissed (issue timeline); `None` without such an event.
    fn review_dismissed_at(&self, number: u64, review_id: u64) -> Result<Option<String>>;
    /// `state` is `success`, `failure`, `pending` or `error`; the description is cut to 140
    /// characters.
    fn create_status(
        &self,
        sha: &str,
        context: &str,
        state: &str,
        description: &str,
        target_url: Option<&str>,
    ) -> Result<()>;
    /// The combined status of `sha`: the newest status per context.
    fn statuses(&self, sha: &str) -> Result<Vec<Status>>;
    /// Every status of `sha`, newest first (not only the newest per context), with its creator.
    fn status_history(&self, sha: &str) -> Result<Vec<Status>>;
    /// GitHub's default view: the newest check run per name and App.
    fn check_runs(&self, sha: &str) -> Result<Vec<CheckRun>>;
    /// Every check run of `sha` (`filter=all`), superseded ones too, each with its App.
    fn check_runs_all(&self, sha: &str) -> Result<Vec<CheckRun>>;
    /// Create a gate check run (a token of the App that owns it); returns the run's id.
    fn create_check_run(&self, run: &GateRun) -> Result<u64>;
    /// Move run `id` to `run`'s state and output (the head sha cannot change).
    fn update_check_run(&self, id: u64, run: &GateRun) -> Result<()>;
    /// A file at a ref; `None` when it is missing or is a directory.
    fn file_at(&self, path: &str, git_ref: &str) -> Result<Option<String>>;
    /// `method` is `SQUASH`, `MERGE` or `REBASE`; `node_id` is the pull request's.
    fn enable_auto_merge(&self, node_id: &str, method: &str) -> Result<()>;
    /// Jobs of the workflow runs of `sha` that failed, were cancelled or timed out.
    fn failed_jobs(&self, sha: &str) -> Result<Vec<Job>>;
    /// A job's log squashed: the first `head` and last `tail` lines plus up to 20 error lines
    /// from the middle, with `… N lines cut …` markers (`core::text::squash_log`).
    fn job_log(&self, job_id: u64, head: usize, tail: usize) -> Result<String>;
    /// The repository itself; `None` when it is not readable (404).
    fn repo_info(&self) -> Result<Option<RepoInfo>>;
    /// The owner (user or org) of the repository this client talks to.
    fn repo_owner(&self) -> &str;
    /// The slugs of the child teams of org team `org/slug` (`GET /orgs/{org}/teams/{slug}/teams`,
    /// every page). Any 403, 404, error or page that is no list is an error: the caller treats
    /// the team as unreadable (spec §16, fail closed).
    fn team_child_teams(&self, org: &str, slug: &str) -> Result<Vec<String>>;
    /// The member logins of org team `org/slug` (`GET /orgs/{org}/teams/{slug}/members?per_page=100`,
    /// every page, role ignored). A 403, 404, error, bad page or more than 1000 members is an error.
    fn team_members(&self, org: &str, slug: &str) -> Result<Vec<String>>;
    /// Workflow run `id` (`GET /actions/runs/{id}`); `None` on 404. Any other failure is an error.
    fn workflow_run(&self, id: u64) -> Result<Option<WorkflowRun>>;
    /// Attempt `n` of workflow run `id` (`GET /actions/runs/{id}/attempts/{n}`); `None` on 404.
    fn workflow_run_attempt(&self, id: u64, n: u64) -> Result<Option<WorkflowRun>>;
    /// The jobs of attempt `n` of run `id`, with their steps; a 404 is an error.
    fn run_attempt_jobs(&self, id: u64, n: u64) -> Result<Vec<RunJob>>;
    /// The same jobs with each job's own conclusion (spec §9, main-health); a 404 is an error.
    fn attempt_job_results(&self, id: u64, n: u64) -> Result<Vec<types::AttemptJob>>;
    /// The workflow runs of `sha` (`GET /actions/runs?head_sha=`, every page), each with its
    /// workflow file (`path`) and event, newest first as GitHub lists them.
    fn workflow_runs_of(&self, sha: &str) -> Result<Vec<ShaRun>>;
    /// The runs GitHub says wait (`GET /actions/runs?status=waiting`), for example on an
    /// environment's required reviewers: at most [`WAITING_RUNS_PAGES`] pages, and whether a
    /// page was left (`truncated`). The default knows none.
    fn waiting_runs_capped(&self) -> Result<(Vec<ShaRun>, bool)> {
        Ok((Vec::new(), false))
    }
    /// [`Github::waiting_runs_capped`] without the flag; a cut list is said on stderr.
    fn waiting_runs(&self) -> Result<Vec<ShaRun>> {
        let (runs, truncated) = self.waiting_runs_capped()?;
        if truncated {
            eprintln!(
                "bosun: warning: more than {WAITING_RUNS_PAGES} pages of waiting runs; only the first are listed"
            );
        }
        Ok(runs)
    }
    /// The environments run `id` waits on (`GET /actions/runs/{id}/pending_deployments`);
    /// `None` when that is unknown (the read failed or this client cannot read it).
    fn pending_deployments(&self, _id: u64) -> Result<Option<Vec<String>>> {
        Ok(None)
    }
    /// The jobs of run `id`'s latest attempt (`GET /actions/runs/{id}/jobs`, every page).
    fn run_jobs(&self, id: u64) -> Result<Vec<Job>>;
    /// The repository name this client talks to.
    fn repo_name(&self) -> &str;
    /// The login the token belongs to (`GET /user`); `None` when GitHub will not say.
    fn current_user(&self) -> Result<Option<String>>;
    /// The newest published release; `None` when there is none.
    fn latest_release(&self) -> Result<Option<Release>>;
    /// The newest releases (first page, up to 30), newest first; a repo with none gives none.
    fn list_releases(&self) -> Result<Vec<Release>>;
    /// The status checks the default branch enforces: rulesets plus classic branch protection.
    fn required_status_checks(&self, branch: &str) -> Result<Live>;
    /// Auto-merge through the Claude Code cloud route; `method` is `merge`, `squash` or `rebase`.
    fn enable_auto_merge_rest(&self, number: u64, method: &str) -> Result<()>;
    /// Merge PR `number` only while its head is `sha` (`PUT /pulls/{n}/merge`); a moved head
    /// (409) or an unmergeable PR (405) is a conflict (exit 3).
    fn merge_pull(&self, number: u64, sha: &str, method: &str) -> Result<()>;
    /// Whether the repo path `rest` (such as `/actions/secrets/NAME`) exists: 200 is `Some(true)`,
    /// 404 `Some(false)`, 403 (the token cannot read it) `None`.
    fn exists(&self, rest: &str) -> Result<Option<bool>>;
    /// The `(context, integration_id)` pairs the rulesets on `branch` require; `None` on 403.
    fn ruleset_pins(&self, branch: &str) -> Result<Option<Vec<Pin>>>;
    /// Which branches may deploy to the environment `name`.
    fn environment_branches(&self, name: &str) -> Result<EnvBranches>;
    /// Exchange a GitHub App manifest `code` once (`POST /app-manifests/{code}/conversions`).
    /// The code never appears in an error or a log; the client and webhook secrets are dropped.
    fn convert_manifest(&self, code: &str) -> Result<AppCredentials>;
    /// Create or update environment `name` with no reviewers and the deployment branch policy
    /// `main` only (idempotent).
    fn put_environment_main_only(&self, name: &str) -> Result<()>;
    /// Whether the environment `name` has a required-reviewers protection rule.
    fn environment_has_reviewers(&self, name: &str) -> Result<bool>;
    /// Set variable `name` of environment `env`: created, or updated when it exists.
    fn put_environment_variable(&self, env: &str, name: &str, value: &str) -> Result<()>;
    /// Seal `value` with the environment's public key from the API and set secret `name`; the
    /// plaintext is never sent. Returns nothing: the value is not kept.
    fn put_environment_secret(&self, env: &str, name: &str, value: &Secret) -> Result<()>;
}

/// An environment's deployment branches as the token sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvBranches {
    /// 404: no such environment.
    Missing,
    /// 403 (not a rate limit) on the environment or its branch policies.
    Forbidden,
    /// `deployment_branch_policy` is null: any branch can deploy.
    Any,
    /// `protected_branches`: every protected branch can deploy.
    Protected,
    /// Custom branch policies: (name, type) each; a missing type is `branch`.
    Custom(Vec<(String, String)>),
}

/// Whether this is a Claude cloud session. Its proxy answers 403 for `/collaborators`, so the
/// call is skipped from the start (no 403 noise) and `permission` degrades as after a refusal.
fn cloud_proxy() -> bool {
    crate::core::approve::in_cloud(
        std::env::var("CCR_AGENT_PROXY_ENABLED").ok().as_deref(),
        std::env::var("CLAUDE_CODE_REMOTE_ENVIRONMENT_TYPE")
            .ok()
            .as_deref(),
    )
}

/// What the Claude Code cloud proxy says when it refuses GraphQL.
pub const CCR_GRAPHQL_REFUSAL: &str = "GraphQL is not available from Claude Code sessions";

/// Whether the Claude Code cloud proxy refused a GraphQL call (403 with its fixed message).
pub fn is_ccr_refusal(e: &BosunError) -> bool {
    // Any 403 on `/graphql` that is not a rate limit: the proxy's wording may change.
    e.message.contains(" 403 ")
        && (e.message.contains(CCR_GRAPHQL_REFUSAL)
            || (cloud_proxy()
                && e.message.contains("POST /graphql")
                && !e.message.to_lowercase().contains("rate limit")))
}

/// Turn on squash auto-merge: GraphQL first, the CCR route when the proxy refuses GraphQL.
/// Returns the route used: `graphql` or `ccr`.
pub fn enable_auto_merge_any(gh: &dyn Github, pull: &Pull) -> Result<&'static str> {
    match gh.enable_auto_merge(&pull.node_id, "SQUASH") {
        Ok(()) => Ok("graphql"),
        Err(e) if is_ccr_refusal(&e) => {
            gh.enable_auto_merge_rest(pull.number, "squash")?;
            Ok("ccr")
        }
        Err(e) => Err(e),
    }
}

/// Whether GitHub refused auto-merge because the PR is already mergeable ("Pull request is in
/// clean status"): there is nothing left to wait for, so auto-merge cannot be turned on.
pub fn is_already_clean(e: &BosunError) -> bool {
    e.message.to_lowercase().contains("clean status")
}

/// Whether GitHub refused auto-merge because a check is failing ("Pull request is in unstable
/// status").
pub fn is_unstable(e: &BosunError) -> bool {
    e.message.to_lowercase().contains("unstable status")
}

/// The required status checks of a branch as the token sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Live {
    /// The contexts enforced (empty: nothing is, or the branch has no rule).
    Checks(Vec<String>),
    /// One endpoint answered 403 (named): the contexts the other one enforces, which may be
    /// only part of them (classic protection is often unreadable while rulesets are not).
    Partial(Vec<String>, &'static str),
    /// Both endpoints answered 403: a private repo on a free plan has no rulesets, or the token
    /// lacks Administration: read.
    Forbidden,
}

/// A repository Actions variable as the token sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Variable {
    Set(String),
    /// 404: the variable does not exist.
    Unset,
    /// 403 (not a rate limit): the token may not read variables.
    Forbidden,
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct RepoInfo {
    pub default_branch: String,
    #[serde(default)]
    pub allow_auto_merge: bool,
    /// Present with an authenticated token: what the token may do.
    #[serde(default)]
    pub permissions: Option<Value>,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub owner: Option<Login>,
}

/// A GitHub account as the API nests it (`{"login": ..., "type": ...}`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Login {
    pub login: String,
    /// `User` or `Organization`; empty when GitHub did not say.
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Release {
    pub tag_name: String,
    /// RFC 3339 time GitHub published it; `None` when absent (`bosun digest`).
    #[serde(default)]
    pub published_at: Option<String>,
}

const STATUS_STATES: [&str; 4] = ["success", "failure", "pending", "error"];

/// GitHub's limit on a check run's `output.summary`, in characters.
const SUMMARY_MAX: usize = 65_535;

/// Name, status, conclusion and output of a gate run; never `neutral` or `skipped` (UC-B2-6).
fn check_run_body(run: &GateRun) -> Value {
    let summary: String = run.summary.chars().take(SUMMARY_MAX).collect();
    let mut body = json!({
        "name": run.name,
        "output": {"title": run.title, "summary": summary},
    });
    match run.state {
        RunState::Pending => body["status"] = json!("in_progress"),
        RunState::Success | RunState::Failure => {
            body["status"] = json!("completed");
            body["conclusion"] = json!(if run.state == RunState::Success {
                "success"
            } else {
                "failure"
            });
        }
    }
    body
}
const MERGE_METHODS: [&str; 3] = ["SQUASH", "MERGE", "REBASE"];
const AUTO_MERGE: &str = "mutation($id: ID!, $method: PullRequestMergeMethod!) { \
    enablePullRequestAutoMerge(input: {pullRequestId: $id, mergeMethod: $method}) \
    { pullRequest { number } } }";
const TO_DRAFT: &str = "mutation($id: ID!) { convertPullRequestToDraft(input: {pullRequestId: $id}) \
    { pullRequest { number } } }";
const TO_READY: &str = "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) \
    { pullRequest { number } } }";

pub struct LiveGithub {
    http: Http,
    owner: String,
    repo: String,
    /// The token's login (`GET /user`), looked up once; `None` when unknown.
    login: std::sync::OnceLock<Option<String>>,
    /// The proxy refused `/collaborators` once: later lookups skip the call.
    collab_blocked: std::sync::atomic::AtomicBool,
}

impl LiveGithub {
    /// Base URL and token come from the environment (`BOSUN_GITHUB_API`, `GITHUB_TOKEN`).
    pub fn new(owner: &str, repo: &str) -> Result<Self> {
        Ok(LiveGithub {
            http: Http::from_env()?,
            owner: owner.to_string(),
            repo: repo.to_string(),
            login: std::sync::OnceLock::new(),
            collab_blocked: std::sync::atomic::AtomicBool::new(cloud_proxy()),
        })
    }

    /// The given token (not the `GITHUB_TOKEN` of the environment) against `BOSUN_GITHUB_API`.
    pub fn with_token(token: &str, owner: &str, repo: &str) -> Self {
        LiveGithub {
            http: Http::with_env_url(token),
            owner: owner.to_string(),
            repo: repo.to_string(),
            login: std::sync::OnceLock::new(),
            collab_blocked: std::sync::atomic::AtomicBool::new(cloud_proxy()),
        }
    }

    /// No token at all against `BOSUN_GITHUB_API`: unauthenticated reads (a public repo).
    pub fn anonymous(owner: &str, repo: &str) -> Self {
        Self::with_token("", owner, repo)
    }

    /// Explicit settings, for tests.
    pub fn with(base_url: &str, token: &str, owner: &str, repo: &str, max_sleep_ms: u64) -> Self {
        LiveGithub {
            http: Http::new(base_url, token, max_sleep_ms),
            owner: owner.to_string(),
            repo: repo.to_string(),
            login: std::sync::OnceLock::new(),
            collab_blocked: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The token's login (`GET /user`), once per client; `None` when GitHub will not say.
    fn own_login(&self) -> Option<String> {
        self.login
            .get_or_init(|| {
                let v = self.http.get_json("/user").ok().flatten()?;
                v["login"].as_str().map(str::to_string)
            })
            .clone()
    }

    /// The token's own permission from `GET /repos/o/r` `permissions`, named like the
    /// collaborators endpoint's `permission` (maintain is `write`, triage is `read`).
    fn own_permission(&self) -> Result<Option<String>> {
        let v = self.http.get_json(&self.path(""))?.unwrap_or_default();
        let p = &v["permissions"];
        let has = |k: &str| p[k].as_bool() == Some(true);
        Ok(if has("admin") {
            Some("admin")
        } else if has("maintain") || has("push") {
            Some("write")
        } else if has("triage") || has("pull") {
            Some("read")
        } else {
            None
        }
        .map(str::to_string))
    }

    fn path(&self, rest: &str) -> String {
        format!("/repos/{}/{}{rest}", enc(&self.owner), enc(&self.repo))
    }

    fn parse<T: serde::de::DeserializeOwned>(&self, what: &str, v: Value) -> Result<T> {
        serde_json::from_value(v).map_err(|e| {
            BosunError::error(
                format!("GitHub sent an unexpected {what}: {e}"),
                "retry; if it persists check https://www.githubstatus.com",
            )
        })
    }

    fn parse_all<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        v: Vec<Value>,
    ) -> Result<Vec<T>> {
        v.into_iter().map(|i| self.parse(what, i)).collect()
    }
}

/// Pages of 100 read for a team: one more than 1000 members need (the extra page is the cap check).
const TEAM_PAGES: usize = 11;
/// A bound on pages read (GitHub lists at most 250 commits of a PR, 100 per page; the caller
/// treats 250 as a cut list). Generous so a smaller page size never trips it.
const COMMIT_PAGES: usize = 130;
const TEAM_MEMBERS_MAX: usize = 1000;

fn team_error(org: &str, slug: &str, what: &str) -> BosunError {
    BosunError::error(
        format!("team {org}/{slug}: {what}"),
        "give the bosun App Members read and pass BOSUN_APP_TOKEN, or list the owner by login in governance/owners.toml",
    )
}

impl Github for LiveGithub {
    fn current_user(&self) -> Result<Option<String>> {
        Ok(self.own_login())
    }

    fn repo_owner(&self) -> &str {
        &self.owner
    }

    fn team_child_teams(&self, org: &str, slug: &str) -> Result<Vec<String>> {
        let path = format!("/orgs/{}/teams/{}/teams?per_page=100", enc(org), enc(slug));
        let (items, more) = self.http.get_pages_strict(&path, TEAM_PAGES)?;
        if more {
            return Err(team_error(org, slug, "too many child teams"));
        }
        items
            .iter()
            .map(|t| {
                t["slug"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| team_error(org, slug, "a child team without a slug"))
            })
            .collect()
    }

    fn team_members(&self, org: &str, slug: &str) -> Result<Vec<String>> {
        let path = format!(
            "/orgs/{}/teams/{}/members?per_page=100",
            enc(org),
            enc(slug)
        );
        let (items, more) = self.http.get_pages_strict(&path, TEAM_PAGES)?;
        if more || items.len() > TEAM_MEMBERS_MAX {
            return Err(team_error(org, slug, "more than 1000 members"));
        }
        items
            .iter()
            .map(|m| {
                m["login"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| team_error(org, slug, "a member without a login"))
            })
            .collect()
    }

    fn repo_info(&self) -> Result<Option<RepoInfo>> {
        match self.http.get_json(&self.path(""))? {
            Some(v) => Ok(Some(self.parse("repository", v)?)),
            None => Ok(None),
        }
    }

    fn workflow_run(&self, id: u64) -> Result<Option<WorkflowRun>> {
        match self
            .http
            .get_json(&self.path(&format!("/actions/runs/{id}")))?
        {
            Some(v) => Ok(Some(self.parse("workflow run", v)?)),
            None => Ok(None),
        }
    }

    fn workflow_run_attempt(&self, id: u64, n: u64) -> Result<Option<WorkflowRun>> {
        let path = self.path(&format!("/actions/runs/{id}/attempts/{n}"));
        match self.http.get_json(&path)? {
            Some(v) => Ok(Some(self.parse("workflow run attempt", v)?)),
            None => Ok(None),
        }
    }

    fn run_attempt_jobs(&self, id: u64, n: u64) -> Result<Vec<RunJob>> {
        let path = self.path(&format!(
            "/actions/runs/{id}/attempts/{n}/jobs?per_page=100"
        ));
        self.parse_all("job", self.http.get_all_in(&path, "jobs")?)
    }

    fn attempt_job_results(&self, id: u64, n: u64) -> Result<Vec<types::AttemptJob>> {
        let path = self.path(&format!(
            "/actions/runs/{id}/attempts/{n}/jobs?per_page=100"
        ));
        self.parse_all("job", self.http.get_all_in(&path, "jobs")?)
    }

    fn repo_name(&self) -> &str {
        &self.repo
    }

    fn latest_release(&self) -> Result<Option<Release>> {
        match self.http.get_json(&self.path("/releases/latest"))? {
            Some(v) => Ok(Some(self.parse("release", v)?)),
            None => Ok(None),
        }
    }

    fn list_releases(&self) -> Result<Vec<Release>> {
        match self.http.get_json(&self.path("/releases?per_page=30"))? {
            Some(Value::Array(a)) => a.into_iter().map(|v| self.parse("release", v)).collect(),
            _ => Ok(Vec::new()),
        }
    }

    fn list_issues(&self, labels: &[&str], state: IssueState) -> Result<Vec<Issue>> {
        let mut path = self.path(&format!("/issues?state={}&per_page=100", state.as_str()));
        if !labels.is_empty() {
            let joined = labels.iter().map(|l| enc(l)).collect::<Vec<_>>().join(",");
            path.push_str(&format!("&labels={joined}"));
        }
        let issues: Vec<Issue> = self.parse_all("issue", self.http.get_all(&path)?)?;
        Ok(issues.into_iter().filter(|i| !i.pull_request).collect())
    }

    fn recent_issues(&self, since: &str) -> Result<(Vec<Issue>, bool)> {
        let path = self.path(&format!(
            "/issues?state=all&sort=updated&direction=desc&since={}&per_page=100",
            enc(since)
        ));
        let (items, more) = self.http.get_pages(&path, RECENT_PAGES)?;
        let issues: Vec<Issue> = self.parse_all("issue", items)?;
        Ok((
            issues.into_iter().filter(|i| !i.pull_request).collect(),
            more,
        ))
    }

    fn get_issue(&self, number: u64) -> Result<Option<Issue>> {
        match self
            .http
            .get_json(&self.path(&format!("/issues/{number}")))?
        {
            Some(v) => Ok(Some(self.parse("issue", v)?)),
            None => Ok(None),
        }
    }

    fn probe_issue(&self, number: u64) -> Result<Probe> {
        match self
            .http
            .get_json_or_gone(&self.path(&format!("/issues/{number}")))?
        {
            Ok(Some(v)) => Ok(Probe::Issue(Box::new(self.parse("issue", v)?))),
            Ok(None) => Ok(Probe::Missing),
            Err(()) => Ok(Probe::Gone),
        }
    }

    fn create_issue(&self, title: &str, body: &str, labels: &[&str]) -> Result<Issue> {
        let v = self.http.send_json(
            "POST",
            &self.path("/issues"),
            &json!({"title": title, "body": body, "labels": labels}),
        )?;
        self.parse("issue", v)
    }

    fn update_issue(&self, number: u64, patch: IssuePatch) -> Result<Issue> {
        let mut body = serde_json::Map::new();
        if let Some(t) = patch.title {
            body.insert("title".into(), json!(t));
        }
        if let Some(b) = patch.body {
            body.insert("body".into(), json!(b));
        }
        if let Some(s) = patch.state {
            body.insert("state".into(), json!(s.as_str()));
        }
        if let Some(r) = patch.state_reason {
            body.insert("state_reason".into(), json!(r));
        }
        let v = self.http.send_json(
            "PATCH",
            &self.path(&format!("/issues/{number}")),
            &Value::Object(body),
        )?;
        self.parse("issue", v)
    }

    fn add_labels(&self, number: u64, labels: &[&str]) -> Result<()> {
        let path = self.path(&format!("/issues/{number}/labels"));
        self.http
            .send_json("POST", &path, &json!({"labels": labels}))?;
        Ok(())
    }

    fn remove_label(&self, number: u64, label: &str) -> Result<()> {
        let path = self.path(&format!("/issues/{number}/labels/{}", enc(label)));
        self.http
            .send_accepting("DELETE", &path, &Value::Null, &[404])?;
        Ok(())
    }

    fn label_exists(&self, name: &str) -> Result<bool> {
        let path = self.path(&format!("/labels/{}", enc(name)));
        Ok(self.http.get_json(&path)?.is_some())
    }

    fn branch_exists(&self, name: &str) -> Result<bool> {
        let path = self.path(&format!("/branches/{}", enc(name)));
        Ok(self.http.get_json(&path)?.is_some())
    }

    fn tag_exists_in(&self, owner: &str, repo: &str, name: &str) -> Result<bool> {
        let path = format!(
            "/repos/{}/{}/git/ref/tags/{}",
            enc(owner),
            enc(repo),
            enc(name)
        );
        Ok(self.http.get_json(&path)?.is_some())
    }

    fn delete_label(&self, name: &str) -> Result<()> {
        let path = self.path(&format!("/labels/{}", enc(name)));
        self.http
            .send_accepting("DELETE", &path, &Value::Null, &[404])?;
        Ok(())
    }

    fn ensure_label(&self, name: &str, color: &str, description: &str) -> Result<()> {
        let body = json!({"name": name, "color": color, "description": description});
        self.http
            .send_accepting("POST", &self.path("/labels"), &body, &[422])?;
        Ok(())
    }

    fn list_comments(&self, number: u64) -> Result<Vec<Comment>> {
        let path = self.path(&format!("/issues/{number}/comments?per_page=100"));
        self.parse_all("comment", self.http.get_all(&path)?)
    }

    fn add_comment(&self, number: u64, body: &str) -> Result<Comment> {
        let path = self.path(&format!("/issues/{number}/comments"));
        let v = self.http.send_json("POST", &path, &json!({"body": body}))?;
        self.parse("comment", v)
    }

    fn set_budget(&self, secs: Option<u64>) {
        self.http.set_budget(secs);
    }

    fn permission(&self, user: &str) -> Result<Option<String>> {
        use std::sync::atomic::Ordering::Relaxed;
        let path = self.path(&format!("/collaborators/{}/permission", enc(user)));
        let asked = if self.collab_blocked.load(Relaxed) {
            Err(())
        } else {
            self.http.get_json_or_forbidden(&path)?
        };
        if asked.is_err() {
            self.collab_blocked.store(true, Relaxed);
        }
        match asked {
            Ok(v) => Ok(v.and_then(|v| v["permission"].as_str().map(str::to_string))),
            // A proxy (Claude Code cloud) answers 403 for /collaborators. Degrade, never fail:
            // only the token's own login gets the rights the repo document shows; any other
            // login (or an unknown own login) is `unknown`: not a writer, but not known to be
            // harmless either.
            Err(()) => match self.own_login() {
                Some(l) if l == user => match self.own_permission() {
                    Ok(p) => Ok(p),
                    Err(_) => Ok(Some(UNKNOWN_PERMISSION.into())),
                },
                // Another login, or none known: `unknown`, never write. Readers of approvals
                // and verdicts treat it as untrusted; leases and spend still count it.
                _ => Ok(Some(UNKNOWN_PERMISSION.into())),
            },
        }
    }

    fn get_comment(&self, id: u64) -> Result<Option<Comment>> {
        match self
            .http
            .get_json(&self.path(&format!("/issues/comments/{id}")))?
        {
            Some(v) => Ok(Some(self.parse("comment", v)?)),
            None => Ok(None),
        }
    }

    fn update_comment(&self, id: u64, body: &str) -> Result<Comment> {
        let path = self.path(&format!("/issues/comments/{id}"));
        let v = self
            .http
            .send_json("PATCH", &path, &json!({"body": body}))?;
        self.parse("comment", v)
    }

    fn required_status_checks(&self, branch: &str) -> Result<Live> {
        let b = enc(branch);
        let rules = self
            .http
            .get_json_or_forbidden(&self.path(&format!("/rules/branches/{b}")))?;
        let classic = self.http.get_json_or_forbidden(
            &self.path(&format!("/branches/{b}/protection/required_status_checks")),
        )?;
        if rules.is_err() && classic.is_err() {
            return Ok(Live::Forbidden);
        }
        let (rules_403, classic_403) = (rules.is_err(), classic.is_err());
        let mut out: Vec<String> = Vec::new();
        for rule in rules
            .ok()
            .flatten()
            .iter()
            .flat_map(|v| v.as_array())
            .flatten()
        {
            if rule["type"] == "required_status_checks" {
                let list = rule["parameters"]["required_status_checks"].as_array();
                out.extend(
                    list.into_iter()
                        .flatten()
                        .filter_map(|c| c["context"].as_str().map(String::from)),
                );
            }
        }
        if let Some(c) = classic.ok().flatten() {
            let ctx = c["contexts"].as_array().into_iter().flatten();
            let checks = c["checks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| &x["context"]);
            out.extend(
                ctx.chain(checks)
                    .filter_map(|x| x.as_str().map(String::from)),
            );
        }
        out.sort();
        out.dedup();
        Ok(if rules_403 {
            Live::Partial(out, "rulesets (/rules/branches)")
        } else if classic_403 {
            Live::Partial(out, "classic branch protection")
        } else {
            Live::Checks(out)
        })
    }

    fn put_environment_main_only(&self, name: &str) -> Result<()> {
        self.put_env_main_only(name)
    }

    fn put_environment_variable(&self, env: &str, name: &str, value: &str) -> Result<()> {
        self.put_env_variable(env, name, value)
    }

    fn environment_has_reviewers(&self, name: &str) -> Result<bool> {
        self.env_has_reviewers(name)
    }

    fn put_environment_secret(&self, env: &str, name: &str, value: &Secret) -> Result<()> {
        // A 422 means the key rotated between the read and the write: read it again once.
        let mut last = None;
        for _ in 0..2 {
            let (key_id, key) = self.env_public_key(env)?;
            let sealed = environments::seal(&key, value)?;
            match self.put_env_secret_sealed(env, name, &key_id, &sealed) {
                Ok(()) => return Ok(()),
                Err(e) if e.message.contains(" 422") => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| BosunError::error("GitHub rejected the secret", "rerun")))
    }

    fn convert_manifest(&self, code: &str) -> Result<AppCredentials> {
        let bad = |what: &str| {
            BosunError::error(
                format!("GitHub App manifest conversion: {what}"),
                "the code is single use and expires in an hour: rerun the owner step to get a new one",
            )
        };
        let path = format!("/app-manifests/{}/conversions", enc(code));
        let mut v = self.http.send_json("POST", &path, &serde_json::json!({}))?;
        let Some(map) = v.as_object_mut() else {
            return Err(bad("GitHub sent no object"));
        };
        let pem = map.remove("pem").and_then(|p| match p {
            Value::String(s) => Some(Secret::new(s)),
            _ => None,
        });
        let creds = (|| {
            Some(AppCredentials {
                id: map.get("id")?.as_u64()?,
                client_id: map.get("client_id")?.as_str()?.to_string(),
                slug: map.get("slug")?.as_str()?.to_string(),
                key: pem?,
            })
        })();
        // The client secret, the webhook secret and the rest of the answer are wiped, not kept.
        for val in map.values_mut() {
            if let Value::String(s) = val {
                zeroize::Zeroize::zeroize(s);
            }
        }
        creds.ok_or_else(|| bad("GitHub sent no id, client_id, slug or pem"))
    }

    fn variable(&self, name: &str) -> Result<Variable> {
        let path = self.path(&format!("/actions/variables/{}", enc(name)));
        Ok(match self.http.get_json_or_forbidden(&path)? {
            Ok(Some(v)) => Variable::Set(v["value"].as_str().unwrap_or("").to_string()),
            Ok(None) => Variable::Unset,
            Err(()) => Variable::Forbidden,
        })
    }

    fn get_pull(&self, number: u64) -> Result<Option<Pull>> {
        match self
            .http
            .get_json(&self.path(&format!("/pulls/{number}")))?
        {
            Some(v) => Ok(Some(self.parse("pull request", v)?)),
            None => Ok(None),
        }
    }

    fn first_parent(&self, sha: &str) -> Result<Option<String>> {
        let v = self
            .http
            .get_json_or_unknown(&self.path(&format!("/commits/{}", enc(sha))))?;
        Ok(v.and_then(|v| v["parents"][0]["sha"].as_str().map(String::from)))
    }

    fn list_pulls(&self, head: Option<&str>, state: IssueState) -> Result<Vec<Pull>> {
        let mut path = self.path(&format!("/pulls?state={}&per_page=100", state.as_str()));
        if let Some(h) = head {
            path.push_str(&format!("&head={}", enc(h)));
        }
        self.parse_all("pull request", self.http.get_all(&path)?)
    }

    fn list_pulls_updated_since(&self, since: &str) -> Result<Vec<Pull>> {
        let path = self.path("/pulls?state=all&sort=updated&direction=desc&per_page=100");
        let old = |p: &Value| p["updated_at"].as_str().is_some_and(|t| t < since);
        self.parse_all("pull request", self.http.get_all_until(&path, &old)?)
    }

    fn pull_files(&self, number: u64) -> Result<Vec<PrFile>> {
        let path = self.path(&format!("/pulls/{number}/files?per_page=100"));
        self.parse_all("pull request file", self.http.get_all(&path)?)
    }

    fn compare_files(&self, base: &str, head: &str) -> Result<Vec<PrFile>> {
        Ok(self.compare(base, head)?.files)
    }

    fn pull_commits(&self, number: u64) -> Result<Vec<String>> {
        let path = self.path(&format!("/pulls/{number}/commits?per_page=100"));
        Ok(self
            .http
            .get_all(&path)?
            .iter()
            .filter_map(|c| c["sha"].as_str().map(String::from))
            .collect())
    }

    fn pull_commit_messages(&self, number: u64) -> Result<Vec<String>> {
        let path = self.path(&format!("/pulls/{number}/commits?per_page=100"));
        let (commits, more) = self.http.get_pages_strict(&path, COMMIT_PAGES)?;
        if more {
            return Err(BosunError::error(
                format!("PR #{number} has more commits than bosun reads"),
                "rerun; closing refs in later commits cannot be ruled out",
            ));
        }
        commits
            .iter()
            .map(|c| {
                c["commit"]["message"]
                    .as_str()
                    .map(String::from)
                    .ok_or_else(|| {
                        BosunError::error(
                            format!("GitHub listed a commit of PR #{number} without its message"),
                            "rerun; GitHub's commit list was incomplete",
                        )
                    })
            })
            .collect()
    }

    fn compare(&self, base: &str, head: &str) -> Result<Compare> {
        let mut status = String::new();
        let mut merge_base = None;
        let mut truncated = false;
        // The endpoint pages its `files` array; read pages until one is short.
        let mut all: Vec<Value> = Vec::new();
        for page in 1..=MAX_COMPARE_PAGES {
            let path = self.path(&format!(
                "/compare/{}...{}?page={page}&per_page=100",
                enc(base),
                enc(head)
            ));
            let Some(v) = self.http.get_json(&path)? else {
                return Err(BosunError::error(
                    format!("GitHub cannot compare {base}...{head}"),
                    "check that both commits exist; a force-push may have removed the old one",
                ));
            };
            if page == 1 {
                status = v["status"].as_str().unwrap_or_default().to_string();
                merge_base = v["merge_base_commit"]["sha"].as_str().map(String::from);
            }
            let files = v["files"].as_array().cloned().unwrap_or_default();
            let short = files.len() < 100;
            all.extend(files);
            if short {
                break;
            }
            truncated = page == MAX_COMPARE_PAGES;
        }
        Ok(Compare {
            status,
            truncated: truncated || all.len() >= COMPARE_FILE_CAP,
            merge_base,
            files: self.parse_all("compared file", all)?,
        })
    }

    fn commit(&self, sha: &str) -> Result<Option<GitCommit>> {
        match self
            .http
            .get_json(&self.path(&format!("/git/commits/{}", enc(sha))))?
        {
            Some(v) => Ok(Some(self.parse::<RawGitCommit>("git commit", v)?.into())),
            None => Ok(None),
        }
    }

    fn tree(&self, sha: &str) -> Result<Option<GitTree>> {
        match self
            .http
            .get_json(&self.path(&format!("/git/trees/{}?recursive=1", enc(sha))))?
        {
            Some(v) => Ok(Some(self.parse("git tree", v)?)),
            None => Ok(None),
        }
    }

    fn create_pull(
        &self,
        title: &str,
        head: &str,
        base: &str,
        body: &str,
        draft: bool,
    ) -> Result<Pull> {
        let v = self.http.send_json(
            "POST",
            &self.path("/pulls"),
            &json!({"title": title, "head": head, "base": base, "body": body, "draft": draft}),
        )?;
        self.parse("pull request", v)
    }

    fn set_draft(&self, node_id: &str, draft: bool) -> Result<()> {
        let query = if draft { TO_DRAFT } else { TO_READY };
        let body = json!({"query": query, "variables": {"id": node_id}});
        let v = self.http.send_json("POST", "/graphql", &body)?;
        match v["errors"].as_array().and_then(|e| e.first()) {
            Some(first) => {
                let why = first["message"].as_str().unwrap_or("unknown GraphQL error");
                Err(BosunError::error(
                    format!("GitHub refused to change the draft state: {why}"),
                    "use the web UI (Ready for review / Convert to draft) or ask the owner",
                ))
            }
            None => Ok(()),
        }
    }

    fn update_pull_body(&self, number: u64, body: &str) -> Result<()> {
        let path = self.path(&format!("/pulls/{number}"));
        self.http
            .send_json("PATCH", &path, &json!({"body": body}))?;
        Ok(())
    }

    fn list_reviews(&self, number: u64) -> Result<Vec<Review>> {
        let path = self.path(&format!("/pulls/{number}/reviews?per_page=100"));
        self.parse_all("review", self.http.get_all(&path)?)
    }

    fn review_dismissed_at(&self, number: u64, review_id: u64) -> Result<Option<String>> {
        let path = self.path(&format!("/issues/{number}/timeline?per_page=100"));
        let events = self.http.get_all(&path)?;
        Ok(events
            .iter()
            .filter(|e| {
                e["event"] == "review_dismissed" && e["dismissed_review"]["review_id"] == review_id
            })
            .filter_map(|e| e["created_at"].as_str())
            .max()
            .map(String::from))
    }

    fn create_status(
        &self,
        sha: &str,
        context: &str,
        state: &str,
        description: &str,
        target_url: Option<&str>,
    ) -> Result<()> {
        if !STATUS_STATES.contains(&state) {
            return Err(BosunError::error(
                format!("status state {state:?} is not one GitHub accepts"),
                "use success, failure, pending or error",
            ));
        }
        let description: String = description.chars().take(140).collect();
        let mut body = json!({"state": state, "context": context, "description": description});
        if let Some(u) = target_url {
            body["target_url"] = json!(u);
        }
        let path = self.path(&format!("/statuses/{}", enc(sha)));
        self.http.send_json("POST", &path, &body)?;
        Ok(())
    }

    fn statuses(&self, sha: &str) -> Result<Vec<Status>> {
        let path = self.path(&format!("/commits/{}/status?per_page=100", enc(sha)));
        match self.http.get_json(&path)? {
            Some(v) => self.parse_all(
                "status",
                v["statuses"].as_array().cloned().unwrap_or_default(),
            ),
            None => Ok(vec![]),
        }
    }

    fn status_history(&self, sha: &str) -> Result<Vec<Status>> {
        let path = self.path(&format!("/commits/{}/statuses?per_page=100", enc(sha)));
        self.parse_all("status", self.http.get_all(&path)?)
    }

    fn check_runs(&self, sha: &str) -> Result<Vec<CheckRun>> {
        let path = self.path(&format!("/commits/{}/check-runs?per_page=100", enc(sha)));
        self.parse_all("check run", self.http.get_all_in(&path, "check_runs")?)
    }

    fn check_runs_all(&self, sha: &str) -> Result<Vec<CheckRun>> {
        let path = self.path(&format!(
            "/commits/{}/check-runs?filter=all&per_page=100",
            enc(sha)
        ));
        self.parse_all("check run", self.http.get_all_in(&path, "check_runs")?)
    }

    fn create_check_run(&self, run: &GateRun) -> Result<u64> {
        let mut body = check_run_body(run);
        body["head_sha"] = json!(run.head_sha);
        let v = self
            .http
            .send_json("POST", &self.path("/check-runs"), &body)?;
        v["id"].as_u64().ok_or_else(|| {
            BosunError::error(
                format!("GitHub created check run {:?} without an id", run.name),
                "re-run the gate; if it repeats, check the App's Checks permission",
            )
        })
    }

    fn update_check_run(&self, id: u64, run: &GateRun) -> Result<()> {
        let path = self.path(&format!("/check-runs/{id}"));
        self.http.send_json("PATCH", &path, &check_run_body(run))?;
        Ok(())
    }

    fn file_at(&self, path: &str, git_ref: &str) -> Result<Option<String>> {
        let segments: Vec<String> = path.split('/').map(enc).collect();
        let url = self.path(&format!(
            "/contents/{}?ref={}",
            segments.join("/"),
            enc(git_ref)
        ));
        let Some(v) = self.http.get_json(&url)? else {
            return Ok(None);
        };
        if v["type"] != "file" {
            return Ok(None); // a directory (an array), symlink or submodule
        }
        let unusable = |why: String| {
            BosunError::error(
                format!("GitHub sent {path} at {git_ref} in a form bosun cannot read: {why}"),
                "files over 1 MB are not served by the contents API; keep this file smaller",
            )
        };
        if v["encoding"] != "base64" {
            return Err(unusable(format!("encoding {}", v["encoding"])));
        }
        let bytes = b64::decode(v["content"].as_str().unwrap_or(""))
            .ok_or_else(|| unusable("invalid base64".into()))?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| unusable("not UTF-8 text".into()))
    }

    fn enable_auto_merge(&self, node_id: &str, method: &str) -> Result<()> {
        if !MERGE_METHODS.contains(&method) {
            return Err(BosunError::error(
                format!("merge method {method:?} is not one GitHub accepts"),
                "use SQUASH, MERGE or REBASE",
            ));
        }
        let body = json!({"query": AUTO_MERGE, "variables": {"id": node_id, "method": method}});
        let v = self.http.send_json("POST", "/graphql", &body)?;
        match v["errors"].as_array().and_then(|e| e.first()) {
            Some(first) => {
                let why = first["message"].as_str().unwrap_or("unknown GraphQL error");
                let fix = if http::auto_merge_off(why) {
                    http::AUTO_MERGE_OFF_FIX
                } else {
                    "enable 'Allow auto-merge' in the repository settings and require status checks on the base branch"
                };
                Err(BosunError::error(
                    format!("GitHub refused auto-merge: {why}"),
                    fix,
                ))
            }
            None => Ok(()),
        }
    }

    fn enable_auto_merge_rest(&self, number: u64, method: &str) -> Result<()> {
        if !["merge", "squash", "rebase"].contains(&method) {
            return Err(BosunError::error(
                format!("merge method {method:?} is not one GitHub accepts"),
                "use merge, squash or rebase",
            ));
        }
        let path = self.path(&format!("/pulls/{number}/ccr/auto_merge"));
        self.http
            .send_json("PUT", &path, &json!({"merge_method": method}))?;
        Ok(())
    }

    fn merge_pull(&self, number: u64, sha: &str, method: &str) -> Result<()> {
        if !["merge", "squash", "rebase"].contains(&method) {
            return Err(BosunError::usage(
                format!("merge method {method:?} is not one GitHub accepts"),
                "use merge, squash or rebase",
            ));
        }
        let path = self.path(&format!("/pulls/{number}/merge"));
        let body = json!({"sha": sha, "merge_method": method});
        match self.http.send_json("PUT", &path, &body) {
            Ok(_) => Ok(()),
            Err(e)
                if crate::cli::merge::http_status(&e.message, 405)
                    || crate::cli::merge::http_status(&e.message, 409) =>
            {
                // A retried request (after a 5xx) can find its own merge done: that is success.
                if let Ok(Some(p)) = self.get_pull(number)
                    && p.merged
                    && p.merge_commit_sha.is_some()
                    && p.head_sha == sha
                {
                    return Ok(());
                }
                Err(BosunError::conflict(
                    e.message,
                    format!(
                        "nothing was merged: rerun `bosun merge {number}` on the PR's current head once its checks pass"
                    ),
                ))
            }
            Err(e) => Err(e),
        }
    }

    fn workflow_runs_of(&self, sha: &str) -> Result<Vec<ShaRun>> {
        let path = self.path(&format!("/actions/runs?head_sha={}&per_page=100", enc(sha)));
        self.parse_all(
            "workflow run",
            self.http.get_all_in(&path, "workflow_runs")?,
        )
    }

    fn waiting_runs_capped(&self) -> Result<(Vec<ShaRun>, bool)> {
        let path = self.path("/actions/runs?status=waiting&per_page=100");
        let (items, truncated) =
            self.http
                .get_pages_in(&path, "workflow_runs", WAITING_RUNS_PAGES)?;
        Ok((self.parse_all("workflow run", items)?, truncated))
    }

    fn pending_deployments(&self, id: u64) -> Result<Option<Vec<String>>> {
        let path = self.path(&format!("/actions/runs/{id}/pending_deployments"));
        let Ok(Ok(Some(v))) = self.http.get_json_or_forbidden(&path) else {
            return Ok(None);
        };
        Ok(v.as_array().map(|items| {
            items
                .iter()
                .filter_map(|i| i["environment"]["name"].as_str().map(String::from))
                .collect()
        }))
    }

    fn run_jobs(&self, id: u64) -> Result<Vec<Job>> {
        let path = self.path(&format!("/actions/runs/{id}/jobs?per_page=100"));
        self.parse_all("job", self.http.get_all_in(&path, "jobs")?)
    }

    fn failed_jobs(&self, sha: &str) -> Result<Vec<Job>> {
        let path = self.path(&format!("/actions/runs?head_sha={}&per_page=100", enc(sha)));
        let mut failed = Vec::new();
        for run in self.http.get_all_in(&path, "workflow_runs")? {
            let Some(id) = run["id"].as_u64() else {
                continue;
            };
            let path = self.path(&format!("/actions/runs/{id}/jobs?per_page=100"));
            let jobs: Vec<Job> = self.parse_all("job", self.http.get_all_in(&path, "jobs")?)?;
            failed.extend(jobs.into_iter().filter(|j| {
                ["failure", "cancelled", "timed_out"].contains(&j.conclusion.as_str())
            }));
        }
        Ok(failed)
    }

    fn job_log(&self, job_id: u64, head: usize, tail: usize) -> Result<String> {
        let path = self.path(&format!("/actions/jobs/{job_id}/logs"));
        let text = self.http.get_text(&path)?.ok_or_else(|| {
            BosunError::error(
                format!("GitHub has no log for job {job_id}"),
                "logs expire after 90 days; check the job id",
            )
        })?;
        Ok(crate::core::text::squash_log(&text, head, tail, 20))
    }

    fn ruleset_pins(&self, branch: &str) -> Result<Option<Vec<Pin>>> {
        // One page of 100 rules: a branch has a handful (the gates are one rule).
        let path = self.path(&format!("/rules/branches/{}?per_page=100", enc(branch)));
        let Ok(rules) = self.http.get_json_or_forbidden(&path)? else {
            return Ok(None);
        };
        let rules = rules.unwrap_or_default();
        let checks = (rules.as_array().into_iter().flatten())
            .filter(|r| r["type"] == "required_status_checks")
            .flat_map(|r| {
                r["parameters"]["required_status_checks"]
                    .as_array()
                    .cloned()
            })
            .flatten();
        Ok(Some(
            checks
                .filter_map(|c| {
                    Some((
                        c["context"].as_str()?.to_string(),
                        c["integration_id"].as_u64(),
                    ))
                })
                .collect(),
        ))
    }

    fn exists(&self, rest: &str) -> Result<Option<bool>> {
        Ok(match self.http.get_json_or_forbidden(&self.path(rest))? {
            Ok(found) => Some(found.is_some()),
            Err(()) => None,
        })
    }

    fn environment_branches(&self, name: &str) -> Result<EnvBranches> {
        let base = format!("/environments/{}", enc(name));
        let env = match self.http.get_json_or_forbidden(&self.path(&base))? {
            Ok(Some(v)) => v,
            Ok(None) => return Ok(EnvBranches::Missing),
            Err(()) => return Ok(EnvBranches::Forbidden),
        };
        let p = &env["deployment_branch_policy"];
        if p["custom_branch_policies"] != true {
            let protected = p["protected_branches"] == true;
            return Ok(if protected {
                EnvBranches::Protected
            } else {
                EnvBranches::Any
            });
        }
        // One page of 100: more than one policy is not main-only anyway.
        let rest = format!("{base}/deployment-branch-policies?per_page=100");
        let list = match self.http.get_json_or_forbidden(&self.path(&rest))? {
            Ok(v) => v.map_or(Value::Null, |v| v["branch_policies"].clone()),
            Err(()) => return Ok(EnvBranches::Forbidden),
        };
        let field = |b: &Value, k: &str| b[k].as_str().map(String::from);
        let policies = list.as_array().into_iter().flatten().map(|b| {
            let kind = field(b, "type").unwrap_or_else(|| "branch".into());
            (field(b, "name").unwrap_or_default(), kind)
        });
        Ok(EnvBranches::Custom(policies.collect()))
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn only_a_non_rate_limit_403_on_graphql_is_a_refusal() {
        let e = |m: &str| BosunError::error(m, "x");
        assert!(is_ccr_refusal(&e(
            "GitHub POST /graphql: 403 GraphQL is not available from Claude Code sessions"
        )));
        assert!(!is_ccr_refusal(&e(
            "GitHub POST /graphql: 403 API rate limit exceeded"
        )));
        assert!(!is_ccr_refusal(&e("GitHub GET /pulls/1: 403 Forbidden")));
        assert!(!is_ccr_refusal(&e("GitHub POST /graphql: 500 boom")));
    }
}

#[cfg(test)]
mod commit_list_tests {
    use super::*;
    use std::io::{Read, Write};

    fn serve(body: &'static str) -> LiveGithub {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for conn in l.incoming().take(1) {
                let mut c = conn.unwrap();
                let mut buf = [0u8; 2048];
                let _ = c.read(&mut buf);
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        LiveGithub {
            http: Http::new(&url, "", 0),
            owner: "o".into(),
            repo: "r".into(),
            login: std::sync::OnceLock::new(),
            collab_blocked: std::sync::atomic::AtomicBool::new(false),
        }
    }

    #[test]
    fn a_non_list_commit_page_is_an_error_not_no_commits() {
        let gh = serve(r#"{"message":"Server Error"}"#);
        assert!(gh.pull_commit_messages(1).is_err());
        let gh = serve(r#"[{"sha":"a","commit":{"message":"Closes #3"}}]"#);
        assert_eq!(gh.pull_commit_messages(1).unwrap(), ["Closes #3"]);
    }
}

#[cfg(test)]
mod waiting_runs_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A server whose every `actions/runs` page holds one waiting run and links a next page.
    fn endless() -> (LiveGithub, Arc<AtomicUsize>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let served = Arc::new(AtomicUsize::new(0));
        let (count, base) = (served.clone(), url.clone());
        std::thread::spawn(move || {
            for conn in l.incoming().take(50) {
                let mut c = conn.unwrap();
                let mut buf = [0u8; 2048];
                let _ = c.read(&mut buf);
                let k = count.fetch_add(1, Ordering::SeqCst) + 1;
                let body = format!(
                    r#"{{"workflow_runs":[{{"id":{k},"status":"waiting","path":".github/workflows/release.yml"}}]}}"#
                );
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nLink: <{base}/repos/o/r/actions/runs?status=waiting&per_page=100&page={}>; rel=\"next\"\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                    k + 1
                );
            }
        });
        let gh = LiveGithub {
            http: Http::new(&url, "", 0),
            owner: "o".into(),
            repo: "r".into(),
            login: std::sync::OnceLock::new(),
            collab_blocked: std::sync::atomic::AtomicBool::new(false),
        };
        (gh, served)
    }

    #[test]
    fn waiting_runs_stop_at_the_page_cap_and_say_so() {
        let (gh, served) = endless();
        let (runs, truncated) = gh.waiting_runs_capped().unwrap();
        assert!(truncated);
        assert_eq!(runs.len(), WAITING_RUNS_PAGES);
        assert_eq!(served.load(Ordering::SeqCst), WAITING_RUNS_PAGES);
        let (gh, served) = endless();
        assert_eq!(gh.waiting_runs().unwrap().len(), WAITING_RUNS_PAGES);
        assert_eq!(served.load(Ordering::SeqCst), WAITING_RUNS_PAGES);
    }
}
