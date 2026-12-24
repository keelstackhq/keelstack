//! `bosun review-loop <pr> [--max N]` / `--report`: the PR author owns the review loop (spec §7).
//! Rounds come from the verdict comments of the PR; the command returns the one next step.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use super::ReviewLoopArgs;
use super::risk_check::{unattended_flow, unattended_short};
use super::verdict::{
    blocks_on_head, ci_verdict_on, record_of, require_all_chunks, trusted_config,
};
use crate::app::{App, default_branch, kill_switch};
use crate::config::{Config, ReviewMode};
use crate::core::records::Record;
use crate::core::review_loop::{Loop, Seen, Step, plan};
use crate::core::risk::is_ci_session;
use crate::core::verdict::{
    Finding, Verdict, closes_issue, comment_chunks, comment_json, comment_model,
    comment_relayed_by, comment_session, effective,
};
use crate::github::{Github, IssueState, Pull};
use crate::output::{BosunError, CmdResult, Outcome};

pub fn run(dir: Option<&Path>, args: &ReviewLoopArgs) -> CmdResult {
    let app = App::load(dir)?;
    let gh = app.gh.as_ref();
    kill_switch(gh)?;
    // The limit and the bot list come from the default branch, never the checkout; `--max`
    // can only lower the limit. Past it the owner raises `[mode] review_rounds` (an R-gov PR).
    let (cfg, _) = trusted_config(gh, &format!("issues/{}", args.pr.unwrap_or_default()))?;
    let limit = cfg.mode_effective().knobs.review_rounds.value;
    let max = args.max.map_or(limit, |m| m.min(limit));
    if max == 0 {
        return Err(BosunError::usage(
            "--max must be at least 1",
            "pass a round limit of 1 or more",
        ));
    }
    let repo = app.ctx.repo.to_string();
    if args.report {
        let mut rows = Vec::new();
        for pull in gh.list_pulls(None, IssueState::Open)? {
            let (l, separate) = judge(gh, &repo, &pull, &cfg, max)?;
            if l.step != Step::Ready {
                rows.push(row(&pull, &l, separate.as_deref()));
            }
        }
        return Ok(Outcome::data(json!({"max": max, "prs": rows})));
    }
    let n = args.pr.unwrap_or_default();
    let pull = gh.get_pull(n)?.ok_or_else(|| {
        BosunError::error(format!("PR #{n} does not exist"), "check the PR number")
    })?;
    let (l, separate) = judge(gh, &repo, &pull, &cfg, max)?;
    let mut data = row(&pull, &l, separate.as_deref());
    data["max"] = json!(max);
    match &l.step {
        Step::AskOwner(why) => Err(BosunError::needs_human(
            format!("PR #{n}: {why}"),
            match closes_issue(&pull.body) {
                Some(t) => format!("ask the owner with `bosun ask {t} \"<why the review loop stops>\"`; after the answer, run again with a higher --max"),
                None => "tell the orchestrator; after the owner answers, run again with a higher --max".into(),
            },
        )
        .with_data(data)),
        Step::SpawnReviewer if separate.is_some() => Ok(Outcome::data(data).with_next(
            "create_session",
            json!({"title": format!("review PR #{n}"),
                "prompt": format!("{} {SEPARATE}", reviewer_prompt(n, &pull.head_sha)),
                "source_url": format!("https://github.com/{repo}"),
                "source_revision": default_branch(gh)?}),
        )),
        Step::SpawnReviewer => Ok(Outcome::data(data).with_next(
            "Agent",
            json!({"subagent_type": "general-purpose", "description": format!("review PR #{n}"),
                "prompt": reviewer_prompt(n, &pull.head_sha)}),
        )),
        Step::Fix => Ok(Outcome::data(data).with_next(
            "Agent",
            json!({"subagent_type": "general-purpose", "description": format!("fix review of PR #{n}"),
                "prompt": format!("Fix these review findings on the branch of PR #{n} (head {}), locally; push once when all gates pass. Findings: {}. Why the verdict does not approve: {}",
                    pull.head_sha, serde_json::to_string(&l.findings).unwrap_or_default(), l.reasons.join("; "))}),
        )),
        Step::Ready => {
            let cmd = match closes_issue(&pull.body) {
                Some(t) => format!("bosun pr {t} --ready"),
                None => format!("bosun pr --pr {n} --ready"),
            };
            Ok(Outcome::data(data).with_next("Bash", json!({"command": cmd})))
        }
    }
}

/// What the reviewer of a PR under the unattended policy must know.
const SEPARATE: &str = "Review in a session of your own: under the unattended policy (D-033) a verdict of the PR author's session, or of a subagent of it, does not count, nor does one under confidence 0.9.";

/// The loop of `pull`, and why its next reviewer must be a separate session (unattended policy
/// only). There the PR is ready only if the gate goes green on the verdicts it has.
fn judge(
    gh: &dyn Github,
    repo: &str,
    pull: &Pull,
    cfg: &Config,
    max: u32,
) -> Result<(Loop, Option<String>), BosunError> {
    let bots = cfg.approvals.verdict_bots.as_deref().unwrap_or_default();
    let read = seen(gh, repo, pull, bots)?;
    let mut l = plan(&pull.head_sha, &read.seen, max);
    let Some(flow) = unattended_flow(gh, pull)? else {
        return Ok((l, None));
    };
    if l.step == Step::Ready {
        let blocks = blocks_on_head(gh, repo, pull)?;
        let (short, _) = unattended_short(gh, pull, flow, &read.records)?;
        l = l.gated(blocks, short, read.judged, max);
    }
    let separate = (l.step == Step::SpawnReviewer).then(|| {
        let mut why = "the reviewer must be a separate session: the PR author's session does not count (unattended, D-033). Start it yourself with the call in `next`, and again after every push; wait for no person. Without a create_session tool, send its prompt to your coordinator or orchestrator, which starts the session".to_string();
        if cfg.review.mode == ReviewMode::Ci && !read.ci {
            why.push_str(". CI review (.github/workflows/review.yml) runs by itself on every push when its API key is set: while its run for this head is queued or running, wait for that verdict instead; start the session when the run has ended without one (its job `post` is skipped when there is no key)");
        }
        why
    });
    Ok((l, separate))
}

fn row(pull: &Pull, l: &Loop, separate: Option<&str>) -> Value {
    json!({"pr": pull.number, "head_sha": pull.head_sha, "step": l.step.name(),
        "rounds": l.rounds, "findings": l.findings, "reasons": l.reasons,
        "reason": match &l.step { Step::AskOwner(w) => json!(w), _ => json!(separate) }})
}

fn reviewer_prompt(n: u64, head: &str) -> String {
    format!(
        "Review PR #{n} at head {head}. Read `bosun review-pack {n}` and follow its instructions. A read-only \
reviewer cannot write statuses: save the verdict JSON to a file in your scratchpad first (it survives a \
restart), then post it with `bosun verdict comment --from -` (JSON on stdin) or `--from <file>` (without CI add `--sign-key <reviewer.pem>`)."
    )
}

/// The verdicts of a PR.
struct Read {
    seen: Vec<Seen>,
    /// Every verdict comment on the head that counts, the replaced ones too, and `review-ci`'s.
    judged: u32,
    /// Whether `review-ci` has a verdict on the head.
    ci: bool,
    /// The records `verdict apply` writes for the comments on the head, by comment id.
    records: Vec<(u64, Record)>,
}

/// The verdict comments of the PR that `verdict apply` would accept: unedited, on this PR, by a
/// writer (or a bot). A newer comment of the same reviewer session (a bot: the same login) for
/// the same head replaces an older one. A bot verdict is never independent. The verdict of
/// `review-ci` on the head has no such comment: it is read from its trusted record.
fn seen(gh: &dyn Github, repo: &str, pull: &Pull, bots: &[String]) -> Result<Read, BosunError> {
    let n = pull.number;
    let mut writers: HashMap<String, bool> = HashMap::new();
    let mut out: Vec<(String, Seen)> = Vec::new();
    let (mut judged, mut records) = (0, Vec::new());
    for c in gh.list_comments(n)? {
        let Some(text) = comment_json(&c.body) else {
            continue;
        };
        // What `verdict apply` refuses never counts, a counted approval too.
        let Some(mut verdict) = Verdict::parse(text)
            .ok()
            .filter(|v| !super::verdict::counted_approval(v, text))
        else {
            continue;
        };
        if verdict.chunks_reviewed.is_empty() {
            verdict.chunks_reviewed = comment_chunks(&c.body);
        }
        if !c.unedited() || verdict.pr != n || !c.issue_url.ends_with(&format!("/issues/{n}")) {
            continue;
        }
        let bot = c.user_type == "Bot" || bots.iter().any(|b| b.eq_ignore_ascii_case(&c.user));
        if !bot && !writers.contains_key(&c.user) {
            let ok = matches!(gh.permission(&c.user)?.as_deref(), Some("admin" | "write"));
            writers.insert(c.user.clone(), ok);
        }
        if !bot && (!writers[&c.user] || comment_session(&c.body).is_some_and(is_ci_session)) {
            continue;
        }
        // As `verdict apply`: an approval of the head must list every chunk of the pack.
        if !bot
            && verdict.head_sha == pull.head_sha
            && require_all_chunks(gh, repo, &verdict).is_err()
        {
            continue;
        }
        let who = if bot {
            format!("bot:{}", c.user.to_lowercase())
        } else {
            comment_session(&c.body).unwrap_or("unknown").to_string()
        };
        if !bot && verdict.head_sha == pull.head_sha {
            judged += 1;
            let approved = effective(&verdict).approve && !verdict.escalate_risk;
            let (model, by) = (comment_model(&c.body), comment_relayed_by(&c.body));
            records.push((c.id, record_of(&verdict, approved, &who, model, by)));
        }
        let key = format!("{who}@{}", verdict.head_sha);
        out.retain(|(k, _)| *k != key);
        out.push((key, Seen { bot, verdict }));
    }
    let mut out: Vec<Seen> = out.into_iter().map(|(_, s)| s).collect();
    let ci = ci_verdict_on(gh, n, &pull.head_sha)?;
    if let Some((approves, confidence)) = ci {
        judged += 1;
        let finding = Finding {
            severity: "major".into(),
            file: "(PR comment)".into(),
            line: None,
            claim: "review-ci does not approve this head".into(),
            evidence: format!(
                "its findings are in the PR comment `bosun review-ci findings for {}`",
                pull.head_sha
            ),
        };
        out.push(Seen {
            bot: false,
            verdict: Verdict {
                pr: n,
                head_sha: pull.head_sha.clone(),
                verdict: if approves {
                    "approve"
                } else {
                    "request-changes"
                }
                .into(),
                confidence,
                findings: if approves { vec![] } else { vec![finding] },
                lessons_hit: vec![],
                escalate_risk: false,
                chunks_reviewed: vec![],
            },
        });
    }
    Ok(Read {
        seen: out,
        judged,
        ci: ci.is_some(),
        records,
    })
}
