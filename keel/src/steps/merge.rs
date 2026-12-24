use super::{repo, work_branch};
use crate::ctx::Ctx;
use crate::error::KeelError;
use crate::report::HumanStep;
use crate::step::{Check, Step};
use crate::tools::gh;

pub struct Merge;

impl Step for Merge {
    fn id(&self) -> &'static str {
        "merge"
    }

    fn check(&self, cx: &mut Ctx) -> Result<Check, KeelError> {
        let repo = repo(cx)?;
        let branch = match work_branch(cx) {
            Ok(b) => b,
            Err(e) => return Ok(Check::Failed(e)),
        };
        let pr = match gh::pr_lookup(cx.runner, &cx.dir, &repo, &branch) {
            Ok(p) => p,
            Err(e) => {
                return Ok(Check::Failed(format!(
                    "cannot read the pull request of {branch}: {e}"
                )));
            }
        };
        Ok(match pr {
            Some(p) if p.state == "MERGED" => Check::Done(format!("PR #{} is merged", p.number)),
            Some(p) if p.state == "OPEN" => Check::Human(HumanStep {
                id: self.id().into(),
                title: format!("Approve head {} and merge PR #{}", p.head, p.number),
                url: p.url,
                command: "keel up".into(),
            }),
            _ => Check::Todo(format!("wait for the pull request of {branch}")),
        })
    }

    fn apply(&self, cx: &mut Ctx) -> Result<Check, KeelError> {
        let branch = match work_branch(cx) {
            Ok(b) => b,
            Err(e) => return Ok(Check::Failed(e)),
        };
        Ok(Check::Failed(format!(
            "no open pull request for {branch}; run `keel up` to open it"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;
    use crate::ctx::Opts;
    use crate::exec::{FakeRunner, Out};

    fn go(view: Out) -> Check {
        go_on("keel/bootstrap\n", view)
    }

    fn go_on(head: &str, view: Out) -> Check {
        let r = FakeRunner::new()
            .on(
                &["gh", "api", "repos/owner/name"],
                Out::ok(r#"{"default_branch":"main"}"#),
            )
            .on(&["git", "rev-parse", "--abbrev-ref", "HEAD"], Out::ok(head))
            .on(
                &[
                    "gh",
                    "api",
                    "repos/owner/name/pulls?head=owner:keel/bootstrap&state=all",
                ],
                view,
            );
        let mut cx = ctx(
            &r,
            ".".into(),
            manifest("rust"),
            PINS,
            Opts::default(),
            &no_sleep,
            &no_stdin,
        );
        Merge.check(&mut cx).unwrap()
    }

    fn pr(state: &str) -> Out {
        let (st, merged) = match state {
            "MERGED" => ("closed", r#""2026-01-01T00:00:00Z""#),
            _ => ("open", "null"),
        };
        Out::ok(&format!(
            r#"[{{"number":7,"html_url":"https://github.com/o/n/pull/7","state":"{st}","merged_at":{merged},"head":{{"sha":"abc123"}}}}]"#
        ))
    }

    #[test]
    fn merged_is_done() {
        assert!(matches!(go(pr("MERGED")), Check::Done(_)));
    }

    #[test]
    fn open_is_a_human_step_with_sha_and_url() {
        let Check::Human(h) = go(pr("OPEN")) else {
            panic!()
        };
        assert_eq!(h.title, "Approve head abc123 and merge PR #7");
        assert_eq!(h.url, "https://github.com/o/n/pull/7");
    }

    #[test]
    fn on_the_default_branch_after_merge_the_manifest_branch_is_looked_up() {
        assert!(matches!(go_on("main\n", pr("MERGED")), Check::Done(_)));
    }

    #[test]
    fn no_pr_is_todo() {
        assert!(matches!(go(Out::ok("[]")), Check::Todo(_)));
    }

    #[test]
    fn a_failed_pr_lookup_is_an_error_not_a_missing_pr() {
        let c = go(Out::with(1, "", "gh: Bad credentials (HTTP 401)"));
        assert!(matches!(&c, Check::Failed(m) if m.contains("401")), "{c:?}");
    }
}
