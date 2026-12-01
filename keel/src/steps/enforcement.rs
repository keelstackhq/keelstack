//! The free-private path (D-032): a private repo on GitHub Free. GitHub enforces no rulesets,
//! environment protection or auto-merge there, so keel sets bosun's local enforcement
//! (`bosun enforcement --set local`, committed on the work branch) and skips the steps whose
//! only effect is a GitHub-side gate or an unprotected environment secret, saying why.
use super::repo;
use crate::ctx::Ctx;
use crate::error::KeelError;
use crate::step::{Check, Step};
use crate::tools::{bosun, git};

/// `bosun enforcement --set local`, committed.
pub struct Enforcement;

const FILE: &str = ".bosun/bosun.toml";

impl Step for Enforcement {
    fn id(&self) -> &'static str {
        "enforcement"
    }

    fn check(&self, cx: &mut Ctx) -> Result<Check, KeelError> {
        Ok(match bosun::enforcement(cx.runner, &cx.dir, false) {
            Ok(e) if e.mode == "local" => Check::Done(format!(
                "free-private path: bosun enforcement is local ({FILE})"
            )),
            Ok(_) => Check::Todo("free-private path: bosun enforcement --set local".into()),
            Err(e) => Check::Failed(e),
        })
    }

    fn apply(&self, cx: &mut Ctx) -> Result<Check, KeelError> {
        let e = match bosun::enforcement(cx.runner, &cx.dir, true) {
            Ok(e) => e,
            Err(e) => return Ok(Check::Failed(e)),
        };
        if e.changed {
            let repo = repo(cx)?;
            let default = match crate::tools::gh::default_branch(cx.runner, &repo) {
                Ok(b) => b,
                Err(e) => return Ok(Check::Failed(e)),
            };
            if let Err(e) =
                git::ensure_branch(cx.runner, &cx.dir, &default, cx.manifest.branch_name())
                    .and_then(|_| {
                        git::commit_paths(
                            cx.runner,
                            &cx.dir,
                            &[FILE.to_string()],
                            "chore: bosun enforcement = local (free private repo, D-032)",
                        )
                    })
            {
                return Ok(Check::Failed(e));
            }
        }
        self.check(cx)
    }
}

/// A step that is not run on this path: reported done with the reason, never an error.
pub struct Skipped {
    pub id: &'static str,
    pub reason: &'static str,
}

impl Step for Skipped {
    fn id(&self) -> &'static str {
        self.id
    }

    fn check(&self, _: &mut Ctx) -> Result<Check, KeelError> {
        Ok(Check::Done(format!(
            "skipped on a free private repo: {}",
            self.reason
        )))
    }

    fn apply(&self, cx: &mut Ctx) -> Result<Check, KeelError> {
        self.check(cx)
    }
}

/// The steps of the free-private path: `steps` with enforcement set after `governance` (or after
/// `preflight` when there is none) and the steps that need GitHub-side protection skipped.
pub fn adapt(steps: Vec<Box<dyn Step>>) -> Vec<Box<dyn Step>> {
    let mut out: Vec<Box<dyn Step>> = Vec::new();
    let mut placed = false;
    let has_gov = steps.iter().any(|s| s.id() == "governance");
    for s in steps {
        let id = s.id();
        let skip = match id {
            "token" => Some(
                "the update bot's token would be an environment secret, and environments are unprotected on GitHub Free; keep secrets in sops (D-010) or local",
            ),
            "deploy" => Some(
                "the deploy token would be an environment secret, and environments are unprotected on GitHub Free; keep secrets in sops (D-010) or local",
            ),
            _ => None,
        };
        match skip {
            Some(reason) => out.push(Box::new(Skipped { id, reason })),
            None => out.push(s),
        }
        if !placed && (id == "governance" || (!has_gov && id == "preflight")) {
            out.push(Box::new(Enforcement));
            placed = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;
    use crate::ctx::Opts;
    use crate::exec::{FakeRunner, Out};

    fn cx_of(r: &FakeRunner) -> Ctx<'_> {
        ctx(
            r,
            ".".into(),
            manifest("rust"),
            PINS,
            Opts::default(),
            &no_sleep,
            &no_stdin,
        )
    }

    fn env(mode: &str, changed: bool) -> Out {
        Out::ok(&format!(
            r#"{{"ok":true,"data":{{"enforcement":"{mode}","changed":{changed},"file":".bosun/bosun.toml"}}}}"#
        ))
    }

    #[test]
    fn check_reads_the_mode_and_apply_sets_local_and_commits_the_file() {
        let r = FakeRunner::new().on(&["bosun", "--json", "enforcement"], env("github", false));
        assert!(matches!(
            Enforcement.check(&mut cx_of(&r)).unwrap(),
            Check::Todo(_)
        ));
        let r = FakeRunner::new().on(&["bosun", "--json", "enforcement"], env("local", false));
        assert!(matches!(
            Enforcement.check(&mut cx_of(&r)).unwrap(),
            Check::Done(m) if m.contains("local")
        ));
        let r = FakeRunner::new()
            .on(&["bosun", "--json", "enforcement"], env("local", false))
            .on(
                &["bosun", "--json", "enforcement", "--set", "local"],
                env("local", true),
            )
            .on(
                &["gh", "api", "repos/owner/name"],
                Out::ok(r#"{"default_branch":"main"}"#),
            )
            .on(
                &["git", "rev-parse", "--abbrev-ref", "HEAD"],
                Out::ok("keel/bootstrap\n"),
            )
            .on(
                &["git", "status", "--porcelain"],
                Out::ok(" M .bosun/bosun.toml\n"),
            )
            .on(&["git", "add"], Out::ok(""))
            .on(&["git", "commit"], Out::ok(""));
        let c = Enforcement.apply(&mut cx_of(&r)).unwrap();
        assert!(matches!(c, Check::Done(_)), "{c:?}");
        let lines: Vec<String> = r.calls().iter().map(|c| c.line()).collect();
        assert!(
            lines
                .iter()
                .any(|l| l == "bosun --json enforcement --set local"),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("git add -- .bosun/bosun.toml")),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("push")), "{lines:?}");
    }

    #[test]
    fn an_old_bosun_without_the_command_is_a_failed_step_naming_the_fix() {
        let r = FakeRunner::new().on(
            &["bosun", "--json", "enforcement"],
            Out::with(2, "", "unrecognized subcommand 'enforcement'"),
        );
        let c = Enforcement.check(&mut cx_of(&r)).unwrap();
        let Check::Failed(m) = c else { panic!("{c:?}") };
        assert!(m.contains("enforcement"), "{m}");
    }

    #[test]
    fn adapt_skips_secret_steps_with_a_reason_and_sets_enforcement_after_governance() {
        let ids = |v: &[Box<dyn Step>]| v.iter().map(|s| s.id()).collect::<Vec<_>>();
        let steps = adapt(super::super::all_steps());
        let got = ids(&steps);
        let at = got.iter().position(|i| *i == "governance").unwrap();
        assert_eq!(got[at + 1], "enforcement");
        let r = FakeRunner::new();
        for s in steps
            .iter()
            .filter(|s| matches!(s.id(), "token" | "deploy"))
        {
            let Check::Done(m) = s.check(&mut cx_of(&r)).unwrap() else {
                panic!()
            };
            assert!(m.contains("skipped") && m.contains("sops"), "{m}");
        }
        assert!(r.calls().is_empty(), "skipped steps run nothing");
        // Existing repo (preflight, settings): enforcement comes right after preflight.
        let ex = adapt(vec![
            Box::new(super::super::preflight::ExistingPreflight) as Box<dyn Step>,
            Box::new(super::super::settings::SettingsAll),
        ]);
        assert_eq!(ids(&ex), ["preflight", "enforcement", "settings"]);
    }
}
