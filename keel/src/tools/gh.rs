use super::{failure, json, not_found};
use crate::exec::{Cmd, Out, Runner};

/// None: `gh` is not installed. `gh auth status` first; where it is blocked (Claude cloud
/// sessions allow `gh api` REST only) `gh api user` decides.
pub fn auth_ok(r: &dyn Runner) -> Option<bool> {
    let o = r.run(&Cmd::new("gh", &["auth", "status"]));
    if not_found(&o) {
        None
    } else if o.code == 0 {
        Some(true)
    } else {
        Some(r.run(&Cmd::new("gh", &["api", "user"])).code == 0)
    }
}

pub fn login(r: &dyn Runner) -> Option<String> {
    let o = r.run(&Cmd::new("gh", &["api", "user", "--jq", ".login"]));
    let l = o.stdout.trim();
    (o.code == 0 && !l.is_empty()).then(|| l.to_string())
}

/// Whether the logged-in user has admin on `repo` (`gh api repos/R --jq .permissions.admin`).
pub fn is_admin(r: &dyn Runner, repo: &str) -> Result<bool, String> {
    let c = Cmd::new(
        "gh",
        &[
            "api",
            &format!("repos/{repo}"),
            "--jq",
            ".permissions.admin",
        ],
    );
    let o = r.run(&c);
    if o.code != 0 {
        return Err(failure(&c, &o));
    }
    Ok(o.stdout.trim() == "true")
}

/// What `gh api repos/R` says about a repo; a field is `None` when the answer lacks it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoInfo {
    pub private: Option<bool>,
    pub admin: Option<bool>,
    pub owner: Option<String>,
    pub owner_is_org: bool,
}

/// `gh api repos/R`, read only. `None` when the call fails or prints no JSON object.
pub fn repo_info(r: &dyn Runner, repo: &str) -> Option<RepoInfo> {
    let o = r.run(&Cmd::new("gh", &["api", &format!("repos/{repo}")]));
    if o.code != 0 {
        return None;
    }
    let v = json(&o).filter(|v| v.is_object())?;
    Some(RepoInfo {
        private: v["private"].as_bool(),
        admin: v["permissions"]["admin"].as_bool(),
        owner: v["owner"]["login"].as_str().map(str::to_string),
        owner_is_org: v["owner"]["type"].as_str() == Some("Organization"),
    })
}

/// The lowercase plan name (`free`, `team`, `pro`, `enterprise`) of the owner of a repo:
/// `gh api orgs/OWNER` for an organization, `gh api users/OWNER` for a user. GitHub shows `plan`
/// there only to the user themselves or org owners, so when the owner is the logged-in user
/// (`gh api user`) that answer is read instead. `None` when GitHub does not say.
pub fn plan_name(r: &dyn Runner, owner: &str, is_org: bool) -> Option<String> {
    let plan = |o: &Out| {
        json(o)?["plan"]["name"]
            .as_str()
            .map(|p| p.trim().to_lowercase())
    };
    if !is_org {
        let me = r.run(&Cmd::new("gh", &["api", "user"]));
        if me.code == 0
            && json(&me)
                .and_then(|v| v["login"].as_str().map(|l| l.eq_ignore_ascii_case(owner)))
                .unwrap_or(false)
        {
            return plan(&me);
        }
    }
    let path = if is_org {
        format!("orgs/{owner}")
    } else {
        format!("users/{owner}")
    };
    let o = r.run(&Cmd::new("gh", &["api", &path]));
    if o.code != 0 {
        return None;
    }
    plan(&o)
}

/// The scopes of the token `gh` uses, from the `Token scopes:` line of `gh auth status`.
/// `None` when the line is absent (fine-grained or app tokens list none).
pub fn token_scopes(r: &dyn Runner) -> Option<Vec<String>> {
    let o = r.run(&Cmd::new("gh", &["auth", "status"]));
    let text = format!("{}\n{}", o.stdout, o.stderr);
    let line = text.lines().find_map(|l| l.split_once("Token scopes:"))?;
    let scopes: Vec<String> = line
        .1
        .split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty() && s != "none")
        .collect();
    // `none` or an empty list is what fine-grained and App tokens print: unknown, not "no scope".
    (!scopes.is_empty()).then_some(scopes)
}

/// The repo's default branch; an error detail when the repo does not exist or is not readable.
/// REST (`gh api repos/R`), not `gh repo view` (GraphQL).
pub fn default_branch(r: &dyn Runner, repo: &str) -> Result<String, String> {
    let c = Cmd::new("gh", &["api", &format!("repos/{repo}")]);
    let o = r.run(&c);
    if o.code != 0 {
        return Err(failure(&c, &o));
    }
    json(&o)
        .and_then(|v| v["default_branch"].as_str().map(str::to_string))
        .ok_or_else(|| super::not_json(&c))
}

/// `OWNER/NAME` of the repo checked out in `dir`: `gh api repos/{owner}/{repo}` (gh fills the
/// placeholders from the remote), else the `origin` URL.
pub fn repo_of_dir(r: &dyn Runner, dir: &std::path::Path) -> Result<String, String> {
    let c = Cmd::new("gh", &["api", "repos/{owner}/{repo}"]).dir(dir);
    let o = r.run(&c);
    if o.code == 0
        && let Some(n) = json(&o).and_then(|v| v["full_name"].as_str().map(str::to_string))
    {
        return Ok(n);
    }
    let from_git =
        super::git::origin(r, dir).and_then(|u| crate::steps::preflight::repo_of_url(&u));
    from_git.ok_or_else(|| failure(&c, &o))
}

/// Of `slugs`, the GitHub Apps installed on `repo` for the user: `gh api user/installations`,
/// then each `selected` installation's repositories.
pub fn installed_apps(r: &dyn Runner, repo: &str, slugs: &[&str]) -> Result<Vec<String>, String> {
    let c = Cmd::new(
        "gh",
        &[
            "api",
            "user/installations",
            "--paginate",
            "--jq",
            ".installations[]",
        ],
    );
    let o = r.run(&c);
    if o.code != 0 {
        return Err(failure(&c, &o));
    }
    let mut found = Vec::new();
    for line in o.stdout.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).map_err(|_| super::not_json(&c))?;
        let Some(slug) = v["app_slug"].as_str() else {
            continue;
        };
        if !slugs.contains(&slug) || found.iter().any(|f| f == slug) {
            continue;
        }
        let covers = if v["repository_selection"].as_str() == Some("selected") {
            let id = v["id"].as_i64().unwrap_or_default().to_string();
            let rc = Cmd::new(
                "gh",
                &[
                    "api",
                    &format!("user/installations/{id}/repositories"),
                    "--paginate",
                    "--jq",
                    ".repositories[].full_name",
                ],
            );
            let ro: Out = r.run(&rc);
            if ro.code != 0 {
                return Err(failure(&rc, &ro));
            }
            ro.stdout
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case(repo))
        } else {
            true
        };
        if covers {
            found.push(slug.to_string());
        }
    }
    Ok(found)
}

/// Whether the environment secret exists. Only an HTTP 404 says it does not; any other failure
/// (no login, no permission, no network) is `Err`.
pub fn secret_exists(r: &dyn Runner, repo: &str, env: &str, name: &str) -> Result<bool, String> {
    let c = Cmd::new(
        "gh",
        &[
            "api",
            &format!("repos/{repo}/environments/{env}/secrets/{name}"),
        ],
    );
    let o = r.run(&c);
    match o.code {
        0 => Ok(true),
        _ if o.stderr.contains("HTTP 404") => Ok(false),
        _ => Err(failure(&c, &o)),
    }
}

/// A run of a workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub status: String,
    pub conclusion: String,
    pub url: String,
    pub head_sha: String,
    /// URL of the newest run listed before this one (a newer push), if any.
    pub newer_url: Option<String>,
}

/// The newest run of a workflow on a branch whose `headSha` is `sha`: `gh run list --repo R
/// --workflow W --branch B --limit 20 --json status,conclusion,url,headSha`, filtered here.
/// `None` when no such run exists (yet).
pub fn run_for_commit(
    r: &dyn Runner,
    repo: &str,
    workflow: &str,
    branch: &str,
    sha: &str,
) -> Result<Option<Run>, String> {
    let c = Cmd::new(
        "gh",
        &[
            "run",
            "list",
            "--repo",
            repo,
            "--workflow",
            workflow,
            "--branch",
            branch,
            "--limit",
            "20",
            "--json",
            "status,conclusion,url,headSha",
        ],
    );
    let o = r.run(&c);
    if o.code != 0 {
        return Err(failure(&c, &o));
    }
    let v = json(&o).ok_or_else(|| super::not_json(&c))?;
    let Some(runs) = v.as_array() else {
        return Err(super::not_json(&c));
    };
    let s = |r: &serde_json::Value, k: &str| r[k].as_str().unwrap_or("").to_string();
    // `gh run list` is newest first: whatever precedes the match is a newer run.
    let at = runs
        .iter()
        .position(|r| !sha.is_empty() && r["headSha"].as_str() == Some(sha));
    Ok(at.map(|i| Run {
        status: s(&runs[i], "status"),
        conclusion: s(&runs[i], "conclusion"),
        url: s(&runs[i], "url"),
        head_sha: s(&runs[i], "headSha"),
        newer_url: runs[..i]
            .iter()
            .map(|r| s(r, "url"))
            .find(|u| !u.is_empty()),
    }))
}

pub fn label_create(r: &dyn Runner, repo: &str, name: &str) -> Result<(), String> {
    let c = Cmd::new("gh", &["label", "create", name, "--repo", repo, "--force"]);
    let o = r.run(&c);
    if o.code == 0 {
        Ok(())
    } else {
        Err(failure(&c, &o))
    }
}

/// `gh secret set NAME --env ENV --repo R`; the value goes on stdin, never into argv.
pub fn secret_cmd(repo: &str, env: &str, name: &str, value: &[u8]) -> Cmd {
    Cmd::new("gh", &["secret", "set", name, "--env", env, "--repo", repo]).stdin(value.to_vec())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    pub head: String,
    /// The merge commit's sha (`mergeCommit.oid`); empty until the PR is merged.
    pub merge_commit: String,
}

/// Percent-encode everything but unreserved characters and `:` (the owner/branch separator).
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The PR of `branch`, if any, over REST: `gh api repos/R/pulls?head=OWNER:BRANCH&state=all`
/// (an open one wins over a closed one). `state` is `OPEN`, `MERGED` or `CLOSED`.
pub fn pr_view(r: &dyn Runner, dir: &std::path::Path, repo: &str, branch: &str) -> Option<Pr> {
    pr_lookup(r, dir, repo, branch).ok().flatten()
}

/// Like [`pr_view`], but a failed `gh` call (not logged in, no network) is `Err`, not "no PR".
pub fn pr_lookup(
    r: &dyn Runner,
    dir: &std::path::Path,
    repo: &str,
    branch: &str,
) -> Result<Option<Pr>, String> {
    let owner = repo.split('/').next().unwrap_or("");
    let o = r.run(
        &Cmd::new(
            "gh",
            &[
                "api",
                &format!(
                    "repos/{repo}/pulls?head={}&state=all",
                    encode(&format!("{owner}:{branch}"))
                ),
            ],
        )
        .dir(dir),
    );
    if o.code != 0 {
        return Err(o.stderr.trim().to_string());
    }
    parse_pr(&o).ok_or_else(|| format!("`gh api repos/{repo}/pulls` printed no readable PR list"))
}

/// `None`: the answer is not a PR list. `Some(None)`: an empty list.
fn parse_pr(o: &Out) -> Option<Option<Pr>> {
    let v = json(o)?;
    let list = v.as_array()?;
    let Some(v) = list
        .iter()
        .find(|p| p["state"].as_str() == Some("open"))
        .or_else(|| list.first())
    else {
        return Some(None);
    };
    let state = if v["state"].as_str() == Some("open") {
        "OPEN"
    } else if v["merged_at"].is_string() {
        "MERGED"
    } else {
        "CLOSED"
    };
    Some(Some(Pr {
        number: v["number"].as_u64()?,
        url: v["html_url"].as_str()?.to_string(),
        state: state.into(),
        head: v["head"]["sha"].as_str().unwrap_or("").to_string(),
        merge_commit: if state == "MERGED" {
            v["merge_commit_sha"].as_str().unwrap_or("").to_string()
        } else {
            String::new()
        },
    }))
}

/// `gh api -X POST repos/R/pulls -f head=B -f base=BASE -f title=T -F body=@-`; the body goes on
/// stdin. The answer is JSON: read the URL with [`pr_url`].
pub fn pr_create_cmd(
    dir: &std::path::Path,
    repo: &str,
    branch: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Cmd {
    Cmd::new(
        "gh",
        &[
            "api",
            "-X",
            "POST",
            &format!("repos/{repo}/pulls"),
            "-f",
            &format!("head={branch}"),
            "-f",
            &format!("base={base}"),
            "-f",
            &format!("title={title}"),
            "-F",
            "body=@-",
        ],
    )
    .dir(dir)
    .stdin(body.as_bytes().to_vec())
}

/// `html_url` of the PR `pr_create_cmd` answered with.
pub fn pr_url(stdout: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    v["html_url"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeRunner, Out};

    fn scopes(line: &str) -> Option<Vec<String>> {
        let r = FakeRunner::new().on(&["gh", "auth", "status"], Out::ok(line));
        token_scopes(&r)
    }

    #[test]
    fn token_scopes_none_or_empty_is_unknown() {
        assert_eq!(scopes("  - Token scopes: none\n"), None);
        assert_eq!(scopes("  - Token scopes: \n"), None);
        assert_eq!(
            scopes("  - Token scopes: 'repo', 'workflow'\n"),
            Some(vec!["repo".into(), "workflow".into()])
        );
    }

    #[test]
    fn auth_falls_back_to_gh_api_user_when_auth_status_fails() {
        let r = FakeRunner::new()
            .on(&["gh", "auth", "status"], Out::with(1, "", "blocked"))
            .on(&["gh", "api", "user"], Out::ok("{}"));
        assert_eq!(auth_ok(&r), Some(true));
        let r = FakeRunner::new()
            .on(&["gh", "auth", "status"], Out::with(1, "", "blocked"))
            .on(&["gh", "api", "user"], Out::with(1, "", "401"));
        assert_eq!(auth_ok(&r), Some(false));
        let r = FakeRunner::new();
        assert_eq!(auth_ok(&r), None);
    }

    #[test]
    fn default_branch_reads_the_rest_repo() {
        let r = FakeRunner::new().on(
            &["gh", "api", "repos/o/n"],
            Out::ok(r#"{"default_branch":"trunk"}"#),
        );
        assert_eq!(default_branch(&r, "o/n").unwrap(), "trunk");
        assert!(r.calls().iter().all(|c| c.args[0] == "api"));
    }

    #[test]
    fn plan_of_the_logged_in_user_owner_is_read_from_user() {
        let r = FakeRunner::new()
            .on(
                &["gh", "api", "user"],
                Out::ok(r#"{"login":"Ada","plan":{"name":"Free"}}"#),
            )
            .on(&["gh", "api", "users/ada"], Out::ok("{}"));
        assert_eq!(plan_name(&r, "ada", false).as_deref(), Some("free"));
        // Another owner: users/OWNER is read.
        let r = FakeRunner::new()
            .on(&["gh", "api", "user"], Out::ok(r#"{"login":"bob"}"#))
            .on(
                &["gh", "api", "users/ada"],
                Out::ok(r#"{"plan":{"name":"pro"}}"#),
            );
        assert_eq!(plan_name(&r, "ada", false).as_deref(), Some("pro"));
    }

    #[test]
    fn pr_lookup_tells_a_failed_call_from_no_pr() {
        let d = std::path::Path::new(".");
        let r = FakeRunner::new().on(&["gh", "api"], Out::with(1, "", "not logged in"));
        assert!(pr_lookup(&r, d, "o/n", "b").is_err());
        let r = FakeRunner::new().on(&["gh", "api"], Out::ok("[]"));
        assert_eq!(pr_lookup(&r, d, "o/n", "b"), Ok(None));
    }

    #[test]
    fn pr_lookup_refuses_an_answer_it_cannot_read() {
        let d = std::path::Path::new(".");
        for bad in ["", "<html>", "{}", r#"[{"state":"open"}]"#] {
            let r = FakeRunner::new().on(&["gh", "api"], Out::ok(bad));
            let e = pr_lookup(&r, d, "o/n", "b").expect_err(bad);
            assert!(e.contains("gh api"), "{e}");
        }
    }

    #[test]
    fn pr_view_encodes_the_branch() {
        let r = FakeRunner::new().on(
            &[
                "gh",
                "api",
                "repos/o/n/pulls?head=o:a%26b%23c%2Bd&state=all",
            ],
            Out::ok(r#"[{"number":1,"html_url":"u","state":"open","head":{"sha":"abc"}}]"#),
        );
        let pr = pr_view(&r, std::path::Path::new("."), "o/n", "a&b#c+d").unwrap();
        assert_eq!(pr.number, 1);
    }

    #[test]
    fn pr_view_lists_pulls_by_head_over_rest() {
        let r = FakeRunner::new().on(
            &["gh", "api", "repos/o/n/pulls?head=o:keel/x&state=all"],
            Out::ok(
                r#"[{"number":7,"html_url":"https://github.com/o/n/pull/7","state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"sha":"abc"},"merge_commit_sha":"def"}]"#,
            ),
        );
        let pr = pr_view(&r, std::path::Path::new("."), "o/n", "keel/x").unwrap();
        assert_eq!(
            pr,
            Pr {
                number: 7,
                url: "https://github.com/o/n/pull/7".into(),
                state: "MERGED".into(),
                head: "abc".into(),
                merge_commit: "def".into(),
            }
        );
        let r = FakeRunner::new().on(&["gh", "api"], Out::ok("[]"));
        assert!(pr_view(&r, std::path::Path::new("."), "o/n", "b").is_none());
        let r = FakeRunner::new().on(
            &["gh", "api"],
            Out::ok(
                r#"[{"number":8,"html_url":"u","state":"open","merged_at":null,"head":{"sha":"a"},"merge_commit_sha":"zzz"}]"#,
            ),
        );
        let pr = pr_view(&r, std::path::Path::new("."), "o/n", "b").unwrap();
        assert_eq!((pr.state.as_str(), pr.merge_commit.as_str()), ("OPEN", ""));
    }

    #[test]
    fn pr_create_is_a_rest_post_with_the_body_on_stdin() {
        let c = pr_create_cmd(std::path::Path::new("."), "o/n", "b", "main", "T", "body");
        assert_eq!(
            c.args,
            [
                "api",
                "-X",
                "POST",
                "repos/o/n/pulls",
                "-f",
                "head=b",
                "-f",
                "base=main",
                "-f",
                "title=T",
                "-F",
                "body=@-"
            ]
        );
        assert_eq!(c.stdin.as_ref().map(|s| s.as_slice()), Some(&b"body"[..]));
        assert_eq!(
            pr_url(r#"{"html_url":"https://github.com/o/n/pull/9"}"#).as_deref(),
            Some("https://github.com/o/n/pull/9")
        );
    }
}
