//! `bosun status`: sessions, leases, tasks by state, halt, main-red, process-red and budget.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use super::budget::{feature_levels, knob_from_default};
use crate::app::{
    App, MAIN_RED_LABEL, Result, active_issues, halt_reason, limits_from_default,
    open_issues_grouped, trusted_notes,
};
use crate::core::handoff::{children_of, finished_children};
use crate::core::lease::{live_leases, members, orchestrator_of};
use crate::core::mode::BudgetFeature;
use crate::core::records::{Note, spend_total_today};
use crate::core::state::State;
use crate::gates::integrity::reduced_reason;
use crate::github::{Github, IssueState};
use crate::output::{CmdResult, Outcome};
use crate::registry;
use crate::time::{Timestamp, parse_rfc3339};

pub const PROCESS_RED_LABEL: &str = "bosun:process-red";

/// The number of an open issue labelled `bosun:process-red` (a blocking lesson carries it).
pub fn process_red(gh: &dyn Github) -> Result<Option<u64>> {
    Ok(gh
        .list_issues(&[PROCESS_RED_LABEL], IssueState::Open)?
        .first()
        .map(|i| i.number))
}

/// Open issues in `ready` for at least this many days count as stale (`status` and `inbox`).
pub(crate) const STALE_READY_DAYS: i64 = 1;

/// Labels of the issues bosun files itself; `status` counts them with their age.
pub(crate) const BOT_LABELS: [&str; 3] = ["bosun:process-fix", "bosun:fix-task", "bosun:lesson"];

pub(crate) fn has(issue: &crate::github::Issue, label: &str) -> bool {
    issue.labels.iter().any(|l| l == label)
}

/// Whole days since each issue was opened (`created_at`; `updated_at` when GitHub sent no
/// creation time, so a comment never makes an old issue look fresh). No time counts as 0.
pub(crate) fn ages_days<'a>(
    issues: impl Iterator<Item = &'a crate::github::Issue>,
    now: Timestamp,
) -> Vec<i64> {
    issues
        .map(|i| {
            let at = if i.created_at.is_empty() {
                &i.updated_at
            } else {
                &i.created_at
            };
            parse_rfc3339(at).map_or(0, |t| (now.0 - t.0).max(0) / 86_400)
        })
        .collect()
}

/// The open PRs of the approve board: how many wait for the owner's approval, how many wait on
/// something else (as `bosun inbox` lists them), and how many could not be read.
fn pr_counts(app: &App) -> serde_json::Value {
    match super::approve::board(app.gh.as_ref(), &app.ctx, true) {
        Ok(b) => json!({"ready": b.ready.len(), "waiting": b.waiting.len(),
            "skipped": b.skipped.len()}),
        Err(_) => json!({"ready": 0, "waiting": 0, "skipped": 1}),
    }
}

pub fn run(dir: Option<&Path>) -> CmdResult {
    let app = App::load(dir)?;
    let (gh, ctx) = (app.gh.as_ref(), &app.ctx);
    let now = ctx.now;

    // An unreadable kill switch halts work commands, so it shows as halted.
    let halted = !matches!(halt_reason(gh), Ok(None));
    // One paged read of the open issues serves the state counts, the leases, main-red,
    // process-red and the bot counts (the halt read above stays its own).
    let open = open_issues_grouped(gh)?;
    let process_red = open.with_label(PROCESS_RED_LABEL).map(|i| i.number);

    let (mut sessions, mut spend) = (Vec::new(), 0.0);
    if let Some((_, notes)) = registry::load(gh)? {
        for m in members(&notes).into_iter().filter(|m| m.expires > now) {
            sessions.push(
                json!({"session": m.session, "origin": m.origin, "area": m.area,
                "depth": m.depth, "expires": m.expires.to_string()}),
            );
        }
        spend = spend_total_today(&registry::trusted_spend_notes(gh)?, now.day_start());
    }

    // Any active state label holds a lease, also next to an inactive one (`ready` + `building`);
    // `by_state` files an issue under its first state only, so it serves the counts alone.
    let mut active: Vec<&crate::github::Issue> = open
        .all
        .iter()
        .filter(|i| {
            State::ALL
                .iter()
                .any(|s| s.is_active() && has(i, &s.label()))
        })
        .collect();
    active.sort_by_key(|i| i.number);
    let mut held = Vec::new();
    for i in active {
        held.push((i.number, trusted_notes(gh, i.number)?));
    }
    let leases: Vec<_> = live_leases(&held, now)
        .into_iter()
        .map(|l| {
            json!({"issue": l.issue, "session": l.session,
            "expires": l.expires.to_string(), "touch": l.touch})
        })
        .collect();

    let mut by_state = BTreeMap::new();
    for (st, group) in &open.by_state {
        if !group.is_empty() {
            by_state.insert(st.name(), group.len());
        }
    }
    let bot_issues: Vec<_> = BOT_LABELS
        .iter()
        .filter_map(|label| {
            let ages = ages_days(open.all.iter().filter(|i| has(i, label)), now);
            (!ages.is_empty()).then(|| {
                json!({"label": label, "count": ages.len(),
                "oldest_days": ages.iter().max().copied().unwrap_or(0)})
            })
        })
        .collect();
    let ready: Vec<i64> = ages_days(
        open.by_state
            .iter()
            .filter(|(st, _)| *st == State::Ready)
            .flat_map(|(_, g)| g),
        now,
    )
    .into_iter()
    .filter(|d| *d >= STALE_READY_DAYS)
    .collect();

    let daily = limits_from_default(gh, ctx)?.budget.daily_usd;
    let pct = if daily > 0.0 {
        spend / daily * 100.0
    } else {
        0.0
    };
    // Reduced when a stack's profile uses a generic adapter (spec §7), read from the local files.
    let reduced = reduced_reason(&ctx.dir, &ctx.config.stack);
    let mut data = json!({
        "session": ctx.session,
        "origin": ctx.origin.as_str(),
        "repo": ctx.repo.to_string(),
        "halted": halted,
        "main_red": open.with_label(MAIN_RED_LABEL).map(|i| i.number),
        "process_red": process_red,
        "live_sessions": sessions,
        "leases": leases,
        "issues_by_state": by_state,
        "bot_issues": bot_issues,
        "stale_ready": {"count": ready.len(), "oldest_days": ready.iter().max().copied().unwrap_or(0)},
        "spend_today_usd": spend,
        "daily_usd": daily,
        "budget_pct": pct,
        "integrity": if reduced.is_some() { "reduced" } else { "full" },
        "prs": pr_counts(&app),
    });
    if let Some(why) = reduced {
        data["integrity_reason"] = json!(why);
    }
    // Status is the recovery path: the budget part is best effort.
    let budget = knob_from_default(gh).and_then(|k| match k {
        BudgetFeature::Off => Ok(None),
        _ => feature_levels(&app).map(Some),
    });
    match budget {
        Ok(Some((levels, skipped))) => {
            data["budget_feature"] = json!(levels);
            if !skipped.is_empty() {
                data["budget_skipped"] = json!(skipped);
            }
        }
        Ok(None) => {}
        Err(e) => data["budget_skipped"] = json!([{"epic": null, "error": e.message}]),
    }
    with_archive_children(gh, &ctx.session, &[], now, Outcome::data(data))
}

/// Adds `archive_session` to `next` for each child of the caller's orchestrator whose newest
/// result is final and that is not working again (spec §5). `extra_issues` are epics closed in
/// this run. A failure is reported as `data.archive_error`, never as an error. bosun only
/// returns the call (D29).
pub fn with_archive_children(
    gh: &dyn Github,
    me: &str,
    extra_issues: &[u64],
    now: Timestamp,
    mut out: Outcome,
) -> CmdResult {
    match archive_children(gh, me, extra_issues, now) {
        Ok(children) => {
            for c in children {
                out = out.with_next("archive_session", json!({"session_id": c}));
            }
        }
        Err(e) => {
            eprintln!("bosun: archive check failed: {e}");
            out.data["archive_error"] = json!(e.to_string());
        }
    }
    Ok(out)
}

fn archive_children(
    gh: &dyn Github,
    me: &str,
    extra_issues: &[u64],
    now: Timestamp,
) -> Result<Vec<String>> {
    let Some((reg_issue, reg)) = registry::load(gh)? else {
        return Ok(Vec::new());
    };
    // No child, no GitHub reads: the common case costs only the registry.
    let parent = orchestrator_of(me);
    if children_of(&reg, parent).is_empty() {
        return Ok(Vec::new());
    }
    let mut numbers: Vec<u64> = gh
        .list_issues(&[], IssueState::Open)?
        .iter()
        .filter(|i| i.number != reg_issue)
        .map(|i| i.number)
        .collect();
    for n in extra_issues {
        if !numbers.contains(n) {
            numbers.push(*n);
        }
    }
    let mut results: Vec<Note> = Vec::new();
    for number in numbers {
        results.extend(trusted_notes(gh, number)?);
    }
    // Leases are read only when some child has finished.
    if finished_children(&reg, parent, &results, &[]).is_empty() {
        return Ok(Vec::new());
    }
    let held: Vec<_> = active_issues(gh)?
        .into_iter()
        .map(|(i, notes)| (i.number, notes))
        .collect();
    Ok(finished_children(
        &reg,
        parent,
        &results,
        &live_leases(&held, now),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(created: &str, updated: &str) -> crate::github::Issue {
        serde_json::from_value(json!({"number": 1, "title": "t", "state": "open",
            "created_at": created, "updated_at": updated}))
        .unwrap()
    }

    #[test]
    fn age_counts_from_creation_not_from_the_last_comment() {
        let now = parse_rfc3339("2026-10-22T10:00:00Z").unwrap();
        let old = issue("2026-10-12T10:00:00Z", "2026-10-22T09:00:00Z");
        assert_eq!(ages_days([&old].into_iter(), now), vec![10]);
        let unsaid = issue("", "2026-10-20T10:00:00Z");
        assert_eq!(ages_days([&unsaid].into_iter(), now), vec![2]);
    }
}
