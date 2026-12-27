//! The consumer's GitHub environment, read before `hoist secrets grant` stores a key in it (spec
//! §15.8.2). GET only.

use crate::error::HoistError;
use crate::http::{Fetched, Http, HttpError, seg};
use serde_json::Value;

/// Environment `env` of repository `owner/name`.
pub struct Consumer<'a> {
    pub owner: &'a str,
    pub name: &'a str,
    pub env: &'a str,
}

impl Consumer<'_> {
    fn base(&self) -> String {
        let (o, n, e) = (seg(self.owner), seg(self.name), seg(self.env));
        format!("/repos/{o}/{n}/environments/{e}")
    }

    fn what(&self) -> String {
        format!("environment {} of {}/{}", self.env, self.owner, self.name)
    }

    fn get(&self, http: &Http, path: &str) -> Result<Option<Value>, HoistError> {
        match http.get_json(path)? {
            Fetched::Ok(v) => Ok(Some(v)),
            Fetched::NotFound => Ok(None),
            Fetched::Forbidden(msg) => Err(self.forbidden(path, &msg)),
        }
    }

    fn forbidden(&self, path: &str, msg: &str) -> HoistError {
        HoistError::Network(format!(
            "GitHub refused GET {path} (403) for {}: {msg}. The token needs Environments and \
             Secrets read access",
            self.what()
        ))
    }
}

/// Refuses an environment that anything but its own ref can deploy to: a workflow pushed on
/// another branch or tag could name it and print the key (spec §15.8.2). Every custom rule must
/// be branch `main`; for `release`, tag `*-v*` plus a required reviewer. Protected branches do
/// not pass: without a classic protection rule, GitHub lets every branch deploy.
pub fn require_branch_rules(http: &Http, c: &Consumer) -> Result<(), HoistError> {
    let usage = |msg: String| Err(HoistError::Usage(format!("secrets grant: {msg}")));
    let Some(env) = c.get(http, &c.base())? else {
        return usage(format!(
            "no environment {} in {}/{}; create it with deployment branch rules (`main` only, \
             spec §15.8.2), then grant",
            c.env, c.owner, c.name
        ));
    };
    let (kind, name) = match c.env {
        "release" => ("tag", "*-v*"),
        _ => ("branch", "main"),
    };
    let policy = &env["deployment_branch_policy"];
    let custom = policy["custom_branch_policies"] == Value::Bool(true)
        && policy["protected_branches"] != Value::Bool(true);
    let mut rules = Vec::new();
    if custom {
        let path = format!("{}/deployment-branch-policies", c.base());
        match http.get_all(&path, Some("branch_policies"))? {
            Fetched::Ok(Value::Array(all)) => rules = all,
            Fetched::Ok(_) | Fetched::NotFound => {}
            Fetched::Forbidden(msg) => return Err(c.forbidden(&path, &msg)),
        }
    }
    // A rule without a type is a branch rule (GitHub's default).
    let only = |r: &Value| r["type"].as_str().unwrap_or("branch") == kind && r["name"] == name;
    if rules.is_empty() || !rules.iter().all(only) {
        return usage(format!(
            "{} must let only {kind} `{name}` deploy (selected branches and tags, spec §15.8.2), \
             or a workflow pushed elsewhere could read SOPS_AGE_KEY; set its deployment \
             branches, then grant",
            c.what()
        ));
    }
    // Anyone who can push a release tag chooses the workflow it runs: an owner approves.
    let reviewed = env["protection_rules"].as_array().is_some_and(|all| {
        all.iter().any(|r| {
            r["type"] == "required_reviewers"
                && r["reviewers"].as_array().is_some_and(|a| !a.is_empty())
        })
    });
    if kind == "tag" && !reviewed {
        return usage(format!(
            "{} needs a required reviewer (the owner, spec §15.8.2): any release tag pushed \
             runs the workflow it points at; add one, then grant",
            c.what()
        ));
    }
    Ok(())
}

/// Whether the environment already has a `SOPS_AGE_KEY` secret (its value is never readable).
pub fn holds_age_key(http: &Http, c: &Consumer) -> Result<bool, HoistError> {
    let path = format!("{}/secrets/SOPS_AGE_KEY", c.base());
    Ok(c.get(http, &path)?.is_some())
}

/// The plan name of a repo owner, `None` when GitHub does not say. `orgs/OWNER` and `users/OWNER`
/// show `plan` only to the user themselves or org owners, so a user owner that is the logged-in
/// user is read from `/user` instead.
/// The lowercase plan name in a `/orgs`, `/users` or `/user` answer (GitHub may spell it `Free`).
fn plan_of(v: &Value) -> Option<String> {
    v["plan"]["name"].as_str().map(str::to_lowercase)
}

fn owner_plan(http: &Http, owner: &str, is_user: bool) -> Option<String> {
    let plan = plan_of;
    if !is_user {
        let Ok(Fetched::Ok(o)) = http.get_json(&format!("/orgs/{}", seg(owner))) else {
            return None;
        };
        return plan(&o);
    }
    if let Ok(Fetched::Ok(me)) = http.get_json("/user")
        && me["login"]
            .as_str()
            .is_some_and(|l| l.eq_ignore_ascii_case(owner))
    {
        return plan(&me);
    }
    let Ok(Fetched::Ok(o)) = http.get_json(&format!("/users/{}", seg(owner))) else {
        return None;
    };
    plan(&o)
}

/// Whether GitHub enforces protection rules in a repo (D-032).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// Public, or on a paid plan.
    Enforced,
    /// Private, on GitHub Free: any branch's workflow can read the secrets of any environment.
    FreePrivate,
    /// Private, and GitHub does not show the owner's plan to this token.
    UnknownPlan,
}

/// `Err`: the repo cannot be read, or the answer does not say whether it is private; what GitHub
/// answered, for the caller to decide.
pub fn protection(http: &Http, repo: &str) -> Result<Protection, Result<Fetched, HttpError>> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let r = match http.get_json(&format!("/repos/{}/{}", seg(owner), seg(name))) {
        Ok(Fetched::Ok(r)) => r,
        other => return Err(other),
    };
    match r["private"].as_bool() {
        Some(true) => {}
        Some(false) => return Ok(Protection::Enforced),
        None => return Err(Ok(Fetched::Ok(r))),
    }
    let plan = owner_plan(http, owner, r["owner"]["type"] == "User");
    Ok(match plan.as_deref() {
        Some("free") => Protection::FreePrivate,
        Some(_) => Protection::Enforced,
        None => Protection::UnknownPlan,
    })
}

/// Refuses a private repo whose owner is on the Free plan (D-032): GitHub enforces no
/// environment protection there, so `SOPS_AGE_KEY` would be readable from any branch. A private
/// repo whose plan is unreadable is refused too, unless `allow_unknown_plan`. An unreadable repo
/// does not block: the environment checks follow.
pub fn refuse_free_private(
    http: &Http,
    repo: &str,
    allow_unknown_plan: bool,
) -> Result<(), HoistError> {
    match protection(http, repo) {
        Err(_) | Ok(Protection::Enforced) => return Ok(()),
        Ok(Protection::UnknownPlan) if allow_unknown_plan => return Ok(()),
        Ok(Protection::UnknownPlan) => {
            return Err(HoistError::Usage(format!(
                "secrets grant: the plan of {repo}'s owner is unknown (GitHub does not show it to \
                 this token) and the repo is private: on GitHub Free environment protection is not \
                 enforced (D-032). Confirm the owner is not on GitHub Free, then rerun with \
                 `--allow-unknown-plan`"
            )));
        }
        Ok(Protection::FreePrivate) => {}
    }
    Err(HoistError::Usage(format!(
        "secrets grant: {repo} is a private repo on the GitHub Free plan, which enforces no \
         environment protection (D-032): SOPS_AGE_KEY in its environment would let a workflow \
         on any branch decrypt everything granted to it. Keep the values local: edit them with \
         `hoist secrets edit` and decrypt only on the owner's computer; do not run \
         `hoist secrets grant` or `hoist secrets exec` for this repo"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_name_is_lowercased() {
        let p = |s: &str| plan_of(&serde_json::from_str(s).unwrap());
        assert_eq!(p(r#"{"plan":{"name":"Free"}}"#).as_deref(), Some("free"));
        assert_eq!(p(r#"{"plan":{"name":"team"}}"#).as_deref(), Some("team"));
        assert_eq!(p("{}"), None);
    }
}
