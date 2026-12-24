//! `bosun verdict post|comment|apply`: record the reviewer's verdict as the `review-verdict`
//! status, directly or through a verdict comment that the verdict workflow applies (spec §7).

use crate::github::gate::GateWriter;
use std::io::Read;
use std::path::Path;

use serde_json::json;

use super::review_ci::flat;
use super::risk_check::{unattended_flow, unattended_short};
use super::{CommentArgs, FromArg, VerdictCmd};
use crate::app::default_branch;
use crate::app::{App, kill_switch, set_state};
use crate::config::{CONFIG_FILE, Config};
use crate::core::meta::linked_issues;
use crate::core::mode::ModeName;
use crate::core::records::Record;
use crate::core::risk::{BOT_SESSION, CI_SESSION, ci_verdict, is_ci_session};
use crate::core::state::{State, state_of, transition_allowed};
use crate::core::verdict::{
    COMMENT_MARKER, Verdict, bot_verdict_json, comment_chunks, comment_json, comment_model,
    comment_relayed_by, comment_session, effective, relayed_comment_body, valid_model,
};
use crate::github::{Comment, Github, IssuePatch, IssueState, Pull};
use crate::output::{BosunError, CmdResult, Outcome};

pub const CONTEXT: &str = "review-verdict";
/// The description prefix of an escalated verdict; risk-check clears it on an owner approval.
pub const ESCALATED: &str = "escalated to the owner";
/// The description prefix of an escalation that would otherwise approve (judged unrounded);
/// only this form is cleared. Older releases wrote `escalated to the owner; ` for every one.
pub const APPROVABLE: &str = "escalated to the owner (approvable): ";

fn read_input(from: &str) -> Result<String, BosunError> {
    let mut text = String::new();
    let res = if from == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(from).map(|t| text = t)
    };
    res.map_err(|e| {
        BosunError::usage(
            format!("cannot read the verdict from {from}: {e}"),
            "pass the reviewer's JSON on stdin or with --from FILE",
        )
    })?;
    Ok(text)
}

pub fn run(dir: Option<&Path>, cmd: &VerdictCmd) -> CmdResult {
    crate::ctx::trusted_identity()?;
    let app = App::load(dir)?;
    let gh = app.gh.as_ref();
    kill_switch(gh)?;
    match cmd {
        VerdictCmd::Post(FromArg { from }) => {
            if crate::github::gate::checks_mode() {
                // A session's token cannot write the gate App's check run (spec §15).
                return Err(BosunError::error(
                    "`bosun verdict post` cannot post review-verdict in [checks] mode \"checks\"",
                    "post the verdict with `bosun verdict comment --from <file>`; the verdict workflow applies it",
                ));
            }
            refuse_ci_session(&app.ctx.session)?;
            let verdict = parse(&read_input(from)?)?;
            let pull = current_pull(gh, &verdict)?;
            require_all_chunks(gh, &app.ctx.repo.to_string(), &verdict)?;
            record(
                &app,
                &pull,
                &verdict,
                &app.ctx.session,
                env_model().as_deref(),
                (None, None),
            )
        }
        VerdictCmd::Comment(CommentArgs {
            from: FromArg { from },
            sign_key,
        }) => {
            // A verdict comment body relayed by another session keeps its reviewer and model.
            let text = read_input(from)?;
            let me = app.ctx.session.as_str();
            // JSON input stays JSON even when a string in it holds the marker.
            let body = (!text.trim_start().starts_with('{')).then_some(text.as_str());
            let relay = body.and_then(comment_json);
            let (json, reviewer, model) = match relay {
                Some(j) => (
                    j,
                    comment_session(&text).unwrap_or(me),
                    comment_model(&text),
                ),
                None => (text.as_str(), me, None),
            };
            refuse_ci_session(reviewer)?;
            let mut verdict = parse(json)?;
            // The chunks line belongs to a comment body; plain JSON lists its own.
            if relay.is_some() && verdict.chunks_reviewed.is_empty() {
                verdict.chunks_reviewed = comment_chunks(&text);
            }
            current_pull(gh, &verdict)?;
            require_all_chunks(gh, &app.ctx.repo.to_string(), &verdict)?;
            let relayed_by = (reviewer != me).then_some(me);
            // A key signs only its holder's own review: a relay never launders another's.
            if relayed_by.is_some() && sign_key.is_some() {
                return Err(BosunError::usage(
                    format!(
                        "--sign-key signs only this session's own verdict; this body is {reviewer}'s"
                    ),
                    "relay without --sign-key, or have the reviewer sign its own verdict with `bosun verdict comment --sign-key`",
                ));
            }
            // A relay keeps the body's model only: the relaying session's env is not the reviewer's.
            let model = match relayed_by {
                Some(_) => model.map(str::to_string),
                None => model.map(str::to_string).or_else(env_model),
            };
            let mut body = relayed_comment_body(&verdict, reviewer, model.as_deref(), relayed_by);
            if let Some(path) = sign_key {
                body = signed(&app, &verdict, body, path)?;
            }
            let c = gh.add_comment(verdict.pr, &body)?;
            let mut data = json!({"pr": verdict.pr, "head_sha": verdict.head_sha,
                "comment_id": c.id, "applied_by": "the verdict workflow", "reviewer": reviewer,
                "signed": sign_key.is_some()});
            if let Some(r) = relayed_by {
                data["relayed_by"] = json!(r);
            }
            Ok(Outcome::data(data))
        }
        VerdictCmd::Apply(a) => apply(&app, a.comment_id, (a.check, a.require)),
    }
}

/// Exit 2 for a session name only `bosun review-ci` records may carry.
fn refuse_ci_session(session: &str) -> Result<(), BosunError> {
    if !is_ci_session(session) {
        return Ok(());
    }
    Err(BosunError::usage(
        format!("{RESERVED}: {session}"),
        "set BOSUN_SESSION to the reviewer's own session id",
    ))
}

const RESERVED: &str = "the session name review-ci is reserved for `bosun review-ci`";

/// `body` plus the `bosun-sig` line of the enrolled key at `path` (spec §4, no-CI trust).
fn signed(app: &App, v: &Verdict, body: String, path: &Path) -> Result<String, BosunError> {
    use crate::github::b64;
    let pair = super::approve::read_key(path)?;
    let public = b64::encode(ring::signature::KeyPair::public_key(&pair).as_ref());
    let keys = super::risk_check::enrolled_keys(app.gh.as_ref()).map_err(|why| {
        BosunError::error(
            format!("signed verdicts are off: {why}"),
            "enroll the key in .bosun/approvers.toml on the default branch",
        )
    })?;
    let key = (keys.iter())
        .find(|k| b64::decode(&k.ed25519).map(|b| b64::encode(&b)) == Some(public.clone()))
        .ok_or_else(|| {
            BosunError::error(
                "this key is not enrolled in .bosun/approvers.toml on the default branch",
                "sign with an enrolled key",
            )
        })?;
    if !matches!(key.role, crate::core::approve::Role::Reviewer) {
        return Err(BosunError::error(
            format!(
                "key {} is a {} key: only reviewer keys sign verdicts",
                key.id,
                key.role.name()
            ),
            "sign with a reviewer key (never the orchestrator's owner key) enrolled in .bosun/approvers.toml",
        ));
    }
    let r = &app.ctx.repo;
    let msg = crate::core::verdict::signed_message(&r.owner, &r.name, v.pr, &v.head_sha, &body);
    let sig = b64::encode(pair.sign(msg.as_bytes()).as_ref());
    Ok(format!("{body}\nbosun-sig ed25519 {} {sig}", key.id))
}

/// The reviewer model this session declares: `BOSUN_MODEL`, else `ANTHROPIC_MODEL` (as the
/// commit trailers do).
fn env_model() -> Option<String> {
    ["BOSUN_MODEL", "ANTHROPIC_MODEL"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| valid_model(v).is_some()))
}

fn parse(text: &str) -> Result<Verdict, BosunError> {
    let v = Verdict::parse(text).map_err(|m| {
        BosunError::usage(
            format!("invalid verdict: {m}"),
            "return the JSON shape in spec §7 (see `bosun review-pack` instructions)",
        )
    })?;
    if counted_approval(&v, text) {
        return Err(BosunError::usage(COUNTED, COUNTED_FIX));
    }
    Ok(v)
}

/// An approval whose `chunks_reviewed` is a count (`chunk_count`) claims every chunk unread:
/// post, comment, apply and review-loop refuse it; it must list each chunk it reviewed.
pub(crate) fn counted_approval(v: &Verdict, text: &str) -> bool {
    let raw: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    v.verdict == "approve" && raw["chunks_reviewed"].is_number()
}

const COUNTED: &str =
    "an approving verdict lists the chunks it reviewed: `chunks_reviewed` is a count";
const COUNTED_FIX: &str =
    "review each chunk of `bosun review-pack <pr>` and add its number to \"chunks_reviewed\"";

/// The verdict's PR; exit 3 when the verdict is for another head than the current one.
pub(crate) fn current_pull(gh: &dyn Github, verdict: &Verdict) -> Result<Pull, BosunError> {
    pull_at(gh, verdict.pr, &verdict.head_sha)
}

/// PR `n`, exit 3 unless `head` is its head.
pub(crate) fn pull_at(gh: &dyn Github, n: u64, head: &str) -> Result<Pull, BosunError> {
    let pull = gh.get_pull(n)?.ok_or_else(|| {
        BosunError::error(
            format!("PR #{n} does not exist"),
            "check the number in the verdict",
        )
    })?;
    if pull.head_sha != head {
        return Err(BosunError::conflict(
            format!(
                "stale verdict for {head}; PR #{n} is now at {}",
                pull.head_sha
            ),
            format!("review the new head: run `bosun review-pack {n}` again"),
        ));
    }
    Ok(pull)
}

/// Check a verdict comment (unedited, by a member, on its own PR, for the current head) and
/// record its verdict.
pub(crate) fn apply(app: &App, id: u64, (check, require): (bool, bool)) -> CmdResult {
    let gh = app.gh.as_ref();
    let refuse = |why: String| {
        BosunError::error(
            format!("verdict comment {id} is refused: {why}"),
            "post the verdict again with `bosun verdict comment --from -`, unedited, on the PR",
        )
    };
    let c = gh
        .get_comment(id)?
        .ok_or_else(|| refuse("it does not exist".into()))?;
    if !c.unedited() {
        return Err(refuse("it was edited".into()));
    }
    let bot = c.user_type == "Bot";
    let Derived {
        why,
        text,
        bot_verdict,
        cfg,
        session: recorded,
    } = derive(gh, &c, false)?;
    if let Some(why) = why {
        eprintln!("bosun: verdict apply: comment {id} is refused: {why}");
        // `--require`: the step that writes the record must not succeed without one.
        if require {
            return Err(refuse(why));
        }
        return Ok(Outcome::data(
            json!({"comment_id": id, "author": c.user, "refused": why, "status": null,
                "accepted": false}),
        ));
    }
    let text = text.ok_or_else(|| refuse(format!("no {COMMENT_MARKER}")))?;
    let mut verdict = Verdict::parse(text).map_err(|m| refuse(format!("invalid verdict: {m}")))?;
    if counted_approval(&verdict, text) {
        return Err(BosunError::error(COUNTED, COUNTED_FIX));
    }
    if verdict.chunks_reviewed.is_empty() {
        verdict.chunks_reviewed = comment_chunks(&c.body);
    }
    if !c.issue_url.ends_with(&format!("/issues/{}", verdict.pr)) {
        return Err(refuse(format!("it is not on PR #{}", verdict.pr)));
    }
    let pull = current_pull(gh, &verdict)?;
    // Comments apply in order: a newer verdict comment of the same reviewer session for the
    // same head replaces this one. Another session's is a second verdict (two-verdict
    // approval), not a replacement; a comment without a session counts as "unknown".
    let session = comment_session(&c.body).unwrap_or("unknown");
    // Only the same bot's newer comment for the head replaces a bot verdict, whatever marker
    // either carries; another author's never does.
    let same = |o: &Comment| {
        if bot_verdict {
            o.user.eq_ignore_ascii_case(&c.user)
        } else {
            comment_session(&o.body).unwrap_or("unknown") == session
        }
    };
    let newer = gh.list_comments(verdict.pr)?.into_iter().any(|o| {
        o.id > c.id
            && same(&o)
            && comment_json(&o.body)
                .or_else(|| {
                    (bot_verdict && bot)
                        .then(|| bot_verdict_json(&o.body))
                        .flatten()
                })
                .and_then(|t| Verdict::parse(t).ok())
                .is_some_and(|v| v.head_sha == verdict.head_sha)
    });
    if newer {
        return Err(refuse(format!(
            "a newer verdict comment for {} replaces it",
            verdict.head_sha
        )));
    }
    require_all_chunks(gh, &app.ctx.repo.to_string(), &verdict)?;
    if check {
        // Nothing is written: the workflow runs the recording step only for an accepted comment.
        return Ok(Outcome::data(
            json!({"comment_id": id, "author": c.user, "accepted": true}),
        ));
    }
    let relayed_by = comment_relayed_by(&c.body);
    let mut out = record(
        app,
        &pull,
        &verdict,
        &recorded,
        comment_model(&c.body),
        (relayed_by, Some(c.id)),
    )?;
    if let Some(r) = relayed_by {
        out.data["relayed_by"] = json!(r);
    }
    if verdict.verdict == "request-changes" && cfg.mode_effective().mode == ModeName::Autonomous {
        // The verdict is recorded: a failed write is reported, never an error.
        out.data["fix_task"] = match fix_task(gh, &verdict) {
            Ok(n) => json!(n),
            Err(e) => json!({"error": e.message, "fix": "open the fix task by hand"}),
        };
    }
    Ok(out)
}

/// What `verdict apply` derives from a comment before it looks at the PR's current state: the
/// neutral refusal, the verdict text, whether it is a bot verdict, the trusted config and the
/// session the record is written under. The reader of records (`verdict_run`) calls this too, so
/// that a record counts only if apply would write exactly it.
pub(crate) struct Derived<'c> {
    pub why: Option<String>,
    pub text: Option<&'c str>,
    pub bot_verdict: bool,
    pub cfg: Config,
    pub session: String,
}

///
/// `reader`: a reader behind the cloud proxy cannot ask a login's permission (`unknown`); the
/// workflow that wrote the record could, and refused every non-writer. The reader then trusts a
/// human account's comment (never a Bot's: its comment is a bot verdict, which never counts).
pub(crate) fn derive<'c>(
    gh: &dyn Github,
    c: &'c Comment,
    reader: bool,
) -> Result<Derived<'c>, BosunError> {
    let (why, text, bot_verdict, cfg) = neutral_refusal_as(gh, c, reader)?;
    // A bot names any session it likes: all its verdicts are one session, so it is one vote.
    let session = if bot_verdict {
        format!("{BOT_SESSION}{}", c.user)
    } else {
        comment_session(&c.body).unwrap_or("unknown").to_string()
    };
    Ok(Derived {
        why,
        text,
        bot_verdict,
        cfg,
        session,
    })
}

/// What `neutral_refusal` finds: why the comment is refused neutrally (if it is), its verdict
/// text, whether it is a bot verdict, and the trusted config.
pub(crate) type Neutral<'c> = (Option<String>, Option<&'c str>, bool, Config);

/// Whether verdict comment `c` is refused neutrally, as verdict.yml ignores it: a bot verdict
/// (no writer, or a Bot's marker-less ```json verdict) not by a listed Bot with a valid verdict
/// for the head on a PR into the default branch. Its text is read as `verdict apply` reads it.
pub(crate) fn neutral_refusal<'c>(
    gh: &dyn Github,
    c: &'c Comment,
) -> Result<Neutral<'c>, BosunError> {
    neutral_refusal_as(gh, c, false)
}

fn neutral_refusal_as<'c>(
    gh: &dyn Github,
    c: &'c Comment,
    reader: bool,
) -> Result<Neutral<'c>, BosunError> {
    // author_association is no proof: a workflow token sees an org member as CONTRIBUTOR.
    let permission = gh.permission(&c.user)?.unwrap_or_else(|| "none".into());
    let (cfg, on_default) = trusted_config(gh, &c.issue_url)?;
    let bot = c.user_type == "Bot";
    let writer = matches!(permission.as_str(), "admin" | "write")
        || (reader && !bot && permission == crate::github::UNKNOWN_PERMISSION);
    // A bot's comment needs no markers: its one top-level ```json verdict counts (spec §7).
    // A marker-less comment of a Bot account is a bot verdict even with write access.
    let marked = comment_json(&c.body);
    let bot_verdict = !writer || (bot && marked.is_none());
    let text = marked.or_else(|| bot.then(|| bot_verdict_json(&c.body)).flatten());
    if !bot_verdict {
        // The comment names its session freely; the workflow would write that name in a trusted
        // record. (A bot verdict is recorded under `bot:<login>`, whatever it names.)
        let ci = comment_session(&c.body).is_some_and(is_ci_session);
        return Ok((ci.then(|| RESERVED.to_string()), text, bot_verdict, cfg));
    }
    let bots = cfg.approvals.verdict_bots.as_deref().unwrap_or_default();
    let listed = bots.iter().any(|b| b.eq_ignore_ascii_case(&c.user));
    // A bot verdict that cannot apply is neutral too: nothing written, no failed workflow.
    let head = |text| match Verdict::parse(text) {
        Err(_) => "an invalid bot verdict".to_string(),
        Ok(n) => match gh.get_pull(n.pr) {
            Ok(Some(p)) if p.head_sha == n.head_sha => String::new(),
            _ => format!("a bot verdict for {}, not the head", n.head_sha),
        },
    };
    let why = if !listed || !bot {
        format!("{} has {permission} access, not write", c.user)
    } else if !on_default {
        "a bot verdict counts only on a PR into the default branch".into()
    } else if let Some(text) = text {
        head(text)
    } else {
        "no single verdict in the comment".into()
    };
    Ok(((!why.is_empty()).then_some(why), text, bot_verdict, cfg))
}

/// `.bosun/bosun.toml` on the default branch (as signed keys and owners), and whether the PR the
/// comment sits on targets it. Defaults when missing or unparsable (fail closed: no bots, no
/// autonomous mode).
pub(crate) fn trusted_config(
    gh: &dyn Github,
    issue_url: &str,
) -> Result<(Config, bool), BosunError> {
    let branch = default_branch(gh)?;
    let pr = issue_url.rsplit('/').next().and_then(|n| n.parse().ok());
    let pull = pr.map(|n| gh.get_pull(n)).transpose()?.flatten();
    let on_default = pull.is_some_and(|p| p.base_ref == branch);
    let text = gh
        .file_at(CONFIG_FILE, &format!("refs/heads/{branch}"))?
        .unwrap_or_default();
    let cfg = Config::parse(&text, CONFIG_FILE).or_else(|_| Config::parse("", CONFIG_FILE))?;
    Ok((cfg, on_default))
}

const FIX_LABEL: &str = "bosun:fix-task";

/// Open, or update, the one fix task of the PR with the findings (autonomous mode, spec §7).
fn fix_task(gh: &dyn Github, v: &Verdict) -> Result<u64, BosunError> {
    let marker = format!("<!-- bosun:fix-task #{} -->", v.pr);
    let findings: Vec<String> = (v.findings.iter())
        .map(|f| {
            let line = f.line.map_or("?".into(), |l| l.to_string());
            format!(
                "- [{}] {}:{line} {}\n  evidence: {}",
                flat(&f.severity, 20),
                flat(&f.file, 200),
                flat(&f.claim, 300),
                flat(&f.evidence, 300)
            )
        })
        .collect();
    let body = format!(
        "The review of PR #{} at {} requests changes ({}). Fix these findings on the PR's branch:\n\n```text\n{}\n```\n\n{marker}",
        v.pr,
        flat(&v.head_sha, 64),
        v.summary(),
        findings.join("\n")
    );
    gh.ensure_label(
        FIX_LABEL,
        "d93f0b",
        "review findings to fix (bosun verdict apply)",
    )?;
    let open = gh.list_issues(&[FIX_LABEL], IssueState::Open)?;
    if let Some(i) = open.iter().find(|i| i.body_text().contains(&marker)) {
        let patch = IssuePatch {
            body: Some(body),
            ..Default::default()
        };
        gh.update_issue(i.number, patch)?;
        return Ok(i.number);
    }
    let title = format!("fix: review findings on PR #{}", v.pr);
    Ok(gh.create_issue(&title, &body, &[FIX_LABEL])?.number)
}

/// A review of a PR with several chunks must list every chunk (1-based, as in the pack).
/// Only an approval needs it: a request-changes verdict never turns green, and may stop at the
/// first blocker.
pub(crate) fn require_all_chunks(
    gh: &dyn Github,
    repo: &str,
    verdict: &Verdict,
) -> Result<(), BosunError> {
    if verdict.verdict != "approve" {
        return Ok(());
    }
    let pack = super::review_pack::build(gh, repo, verdict.pr, false)?;
    let count = pack["chunks"].as_array().map_or(0, Vec::len);
    if count <= 1 {
        return Ok(());
    }
    let missing: Vec<usize> = (1..=count)
        .filter(|k| !verdict.chunks_reviewed.iter().any(|c| *c as usize == *k))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    const ADD: &str = "add each one you reviewed to \"chunks_reviewed\", then post again";
    let n = verdict.pr;
    if missing.len() == count {
        // No list to paste: nothing was reviewed, so no chunk is named.
        return Err(BosunError::error(
            format!("verdict reviews no chunks ({count} chunks)"),
            format!("review the {count} chunks of `bosun review-pack {n}` (its `chunks`), {ADD}"),
        ));
    }
    // At most `SHOWN` missing chunks are named, then "and K more".
    const SHOWN: usize = 5;
    let mut names = format!("{:?}", &missing[..missing.len().min(SHOWN)]);
    if missing.len() > SHOWN {
        names.push_str(&format!(" and {} more", missing.len() - SHOWN));
    }
    let mut listed = verdict.chunks_reviewed.clone();
    listed.sort_unstable();
    Err(BosunError::error(
        format!("verdict lists chunks {listed:?} of {count}; missing {names}"),
        format!(
            "review chunks {names} of the {count} in `bosun review-pack {n}` (its `chunks`), {ADD}"
        ),
    ))
}

/// Post the review-verdict status and the verdict record, and move the linked task.
pub(crate) fn record(
    app: &App,
    pull: &Pull,
    verdict: &Verdict,
    session: &str,
    model: Option<&str>,
    (relayed_by, applied): (Option<&str>, Option<u64>),
) -> CmdResult {
    let gh = app.gh.as_ref();
    let n = verdict.pr;
    let mut eff = effective(verdict);
    if verdict.escalate_risk {
        // An escalation is for the owner: never a green verdict.
        eff.approve = false;
        eff.reasons.push("escalated to the owner".into());
    }
    // #52: the status aggregates the latest verdict of every reviewer session on this head,
    // bound to a reviewer session or not. It is informational: merge approval (risk-check) counts
    // only records bound to a reviewer session. Green
    // when one session approves at the threshold and no session's latest verdict blocks (a
    // request-changes, a blocker, an escalation); a low-confidence approve with no
    // findings neither counts nor blocks. Posting order does not matter.
    let others = other_sessions(
        gh,
        &app.ctx.repo.to_string(),
        pull,
        &verdict.head_sha,
        session,
    )?;
    let blocks_self = blocks(verdict);
    let agreed = (eff.approve || others.approve) && !blocks_self && others.blocks.is_empty();
    // Only the escalation keeps this one from approving: the owner can clear it (risk-check).
    let clearable = verdict.escalate_risk && eff.reasons.len() == 1 && others.blocks.is_empty();
    let approved = eff.approve || clearable;
    let mut record = record_of(verdict, approved, session, model, relayed_by);
    // D-033: the unattended policy also wants enough clean independent verdicts.
    let hold = (agreed || clearable)
        .then(|| super::risk_check::unattended_hold(gh, n, &record))
        .flatten();
    if let Record::Verdict { approved, .. } = &mut record {
        *approved = eff.approve;
    }
    let aggregate = agreed && hold.is_none();
    let state = if aggregate { "success" } else { "failure" };
    // Only an otherwise approving escalation reads [`APPROVABLE`]: the owner can
    // clear that one (risk-check); a failing one stays red.
    let description = if clearable && hold.is_none() {
        format!("{APPROVABLE}{}", verdict.summary())
    } else if verdict.escalate_risk {
        format!("{ESCALATED} (not approving): {}", verdict.summary())
    } else if let Some(why) = &hold {
        format!("{why}: {}", verdict.summary())
    } else if aggregate && !eff.approve {
        format!(
            "approved by another session; this one: {}",
            verdict.summary()
        )
    } else if !others.blocks.is_empty() && !blocks_self {
        format!(
            "{} blocks; this one: {}",
            others.blocks[0],
            verdict.summary()
        )
    } else {
        verdict.summary()
    };
    let w = GateWriter::for_ctx(gh, &app.ctx);
    let human = format!("Review verdict: {}.", verdict.summary());
    let line = format!("{human}\n\n{}", bound_line(&record, applied));
    // A newer push cancels the review workflow at any point: its record comes first, so a cut run
    // leaves no green status without one. (`risk-check` withdraws a failed `apply`.)
    let ci = session == CI_SESSION;
    if ci {
        w.add_record(n, &line)?;
    }
    w.post(&verdict.head_sha, CONTEXT, state, &description)?;
    if !ci {
        w.add_record(n, &line)?;
    }

    let target = if verdict.escalate_risk {
        Some(State::NeedsHuman)
    } else if !agreed {
        Some(State::Fixing)
    } else {
        None
    };
    eff.reasons.extend(hold);
    // A bundle: every linked task moves with the PR, not only the first.
    let mut task_state = None;
    let mut moved = Vec::new();
    if let Some(to) = target {
        // The first link moves as it always did; the others when they are open bosun tasks.
        for (k, issue_no) in linked_issues(&pull.body).into_iter().enumerate() {
            if k > 0 && issue_no == n {
                continue;
            }
            if let Some(issue) = gh.get_issue(issue_no)?
                && (k == 0
                    || (!issue.pull_request
                        && issue.state == "open"
                        && crate::core::meta::parse_task_meta(issue.body_text()).is_some()))
                && state_of(&issue.labels).is_none_or(|from| transition_allowed(from, to))
            {
                set_state(gh, issue_no, &issue, to)?;
                task_state = Some(to.name());
                moved.push(issue_no);
            }
        }
    }
    let mut data = json!({
        "pr": n, "head_sha": verdict.head_sha, "approved": eff.approve,
        "reasons": eff.reasons, "status": state, "task_state": task_state,
    });
    if moved.len() > 1 {
        data["tasks_moved"] = json!(moved);
    }
    if !others.sessions.is_empty() {
        data["sessions"] = json!(others.sessions);
    }
    if w.checks_skipped() {
        data["checks_skipped"] = json!(true);
    }
    Ok(Outcome::data(data))
}

/// The verdict record of `v` by `session`.
pub(crate) fn record_of(
    v: &Verdict,
    approved: bool,
    session: &str,
    model: Option<&str>,
    relayed_by: Option<&str>,
) -> Record {
    Record::Verdict {
        session: session.to_string(),
        head_sha: v.head_sha.clone(),
        approved,
        confidence: Some(v.confidence),
        major: Some(v.count("major") as u32),
        model: model.map(str::to_string),
        relayed_by: relayed_by.map(str::to_string),
    }
}

/// Whether the verdicts on the head of `pull` keep `review-verdict` green with no new one, by the
/// rules of [`record`]. Only under the unattended policy; what cannot be read is a no.
pub(crate) fn stands(gh: &dyn Github, repo: &str, pull: &Pull) -> bool {
    let judge = || -> Result<bool, BosunError> {
        let Some(flow) = unattended_flow(gh, pull)? else {
            return Ok(false);
        };
        Ok(blocks_on_head(gh, repo, pull)?.is_empty()
            && unattended_short(gh, pull, flow, &[])?.0.is_none())
    };
    judge().unwrap_or_else(|e| {
        eprintln!(
            "bosun: cannot judge the verdicts on the head: {}",
            e.message
        );
        false
    })
}

/// Why each session, listed bot or `review-ci` verdict on the head of `pull` blocks the gate.
pub(crate) fn blocks_on_head(
    gh: &dyn Github,
    repo: &str,
    pull: &Pull,
) -> Result<Vec<String>, BosunError> {
    Ok(other_sessions(gh, repo, pull, &pull.head_sha, "")?.blocks)
}

/// The record line with the verdict workflow run that wrote it and the verdict comment it applied
/// (`"run"`, `"attempt"`, `"applied"` from `BOSUN_RUN_ID`, `BOSUN_RUN_ATTEMPT` and the comment id,
/// spec section 8): readers count a record only if that run is the verdict workflow's and the
/// comment it names yields this record. A `review-ci` record names no comment. Without the
/// variables the record names no run and never counts.
fn bound_line(record: &Record, applied: Option<u64>) -> String {
    let line = record.to_line();
    let num = |k: &str| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    match (
        num("BOSUN_RUN_ID"),
        num("BOSUN_RUN_ATTEMPT"),
        line.strip_suffix('}'),
    ) {
        (Some(run), Some(attempt), Some(head)) => {
            let applied = applied.map_or(String::new(), |a| format!(r#","applied":{a}"#));
            format!(r#"{head},"run":{run},"attempt":{attempt}{applied}}}"#)
        }
        _ => line,
    }
}

/// Whether a verdict blocks the aggregate status (#52): anything but an approve, a blocker, or an
/// escalation. A major alone does not, as for a single verdict ([`effective`]); risk-check's
/// two-verdict and quorum rules still refuse an approval with one. A low-confidence approve
/// with no blocker neither counts nor blocks.
fn blocks(v: &Verdict) -> bool {
    v.verdict != "approve" || v.count("blocker") > 0 || v.escalate_risk
}

/// What `review-ci` says about `head` of PR `n`, read from its trusted records ([`ci_verdict`]).
pub(crate) fn ci_verdict_on(
    gh: &dyn Github,
    n: u64,
    head: &str,
) -> Result<Option<(bool, f64)>, BosunError> {
    let (comments, _) = super::risk_check::verdict_inputs(gh, n, &[])?;
    let all = (comments.iter()).map(|c| (c.user.as_str(), c.body.as_str(), c.unedited()));
    Ok(ci_verdict(all, head))
}

/// The other reviewer sessions' latest verdicts on `head` (#52).
#[derive(Debug, Default)]
struct Others {
    /// One of them approves at the threshold without blocking.
    approve: bool,
    /// Why each blocking session blocks (`session X: summary`).
    blocks: Vec<String>,
    /// Every other session with a verdict on the head.
    sessions: Vec<String>,
}

/// Every other session's latest verdict comment on the PR for `head`, read as `verdict apply`
/// reads one: unedited, not refused by [`neutral_refusal`], keyed by its session (a bot's verdicts
/// are one session), and the `review-ci` verdict on it, which has no comment, only its record.
/// `session` is the verdict being recorded, which replaces its own earlier ones; only an earlier
/// rejection by `review-ci` stands against its own later verdict of the head too.
fn other_sessions(
    gh: &dyn Github,
    repo: &str,
    pull: &Pull,
    head: &str,
    session: &str,
) -> Result<Others, BosunError> {
    let mut latest: std::collections::BTreeMap<String, (u64, Verdict)> = Default::default();
    for c in gh.list_comments(pull.number)? {
        if !c.unedited()
            || (!c.body.contains(COMMENT_MARKER) && bot_verdict_json(&c.body).is_none())
        {
            continue;
        }
        let (why, text, bot_verdict, _) = neutral_refusal(gh, &c)?;
        let (None, Some(text)) = (why, text) else {
            continue;
        };
        let Ok(mut v) = Verdict::parse(text) else {
            continue;
        };
        if v.head_sha != head || v.pr != pull.number || counted_approval(&v, text) {
            continue;
        }
        // Read as `verdict apply` reads it: an approval that does not cover every chunk of the
        // pack is refused there, so it is no approval here either (it still may block).
        if v.chunks_reviewed.is_empty() {
            v.chunks_reviewed = comment_chunks(&c.body);
        }
        if v.verdict == "approve" && require_all_chunks(gh, repo, &v).is_err() {
            continue;
        }
        let key = if bot_verdict {
            format!("{BOT_SESSION}{}", c.user)
        } else {
            comment_session(&c.body).unwrap_or("unknown").to_string()
        };
        if key == session {
            continue;
        }
        if latest.get(&key).is_none_or(|(id, _)| c.id > *id) {
            latest.insert(key, (c.id, v));
        }
    }
    let mut out = Others::default();
    if let Some((approves, confidence)) = ci_verdict_on(gh, pull.number, head)? {
        let own = session == CI_SESSION;
        if !approves {
            out.blocks
                .push(format!("{CI_SESSION} (no approval, {confidence:.2})"));
        } else if !own {
            out.approve = true;
        }
        if !own {
            out.sessions.push(CI_SESSION.to_string());
        }
    }
    for (key, (_, v)) in latest {
        if blocks(&v) {
            out.blocks.push(format!("session {key}: {}", v.summary()));
        } else if effective(&v).approve {
            out.approve = true;
        }
        out.sessions.push(key);
    }
    Ok(out)
}
