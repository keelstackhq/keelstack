//! `bosun inbox`: one read-only list of what waits on whom (spec §1). Rows are
//! `{who, what, ref, age_hours, why, do}`; `who` is owner, ci, reviewer or agent.
//! Text from GitHub (titles, environment names) goes through `core::text::inert`.

use std::path::Path;

use serde_json::{Value, json};

use super::InboxArgs;
use super::status::{BOT_LABELS, ages_days, has};
use crate::app::{App, MAIN_RED_LABEL, Result, open_issues_grouped, trusted_notes};
use crate::core::approve::{Readiness, Run, Stat, readiness};
use crate::core::lease::leases_of;
use crate::core::state::State;
use crate::core::text::inert;
use crate::github::{Github, IssueState};
use crate::output::{CmdResult, Outcome};
use crate::time::{Timestamp, parse_rfc3339};

/// Open issues in `ready` for at least this many days count as stale.
const STALE_READY_DAYS: i64 = 1;

pub struct Row {
    pub who: &'static str,
    pub what: String,
    pub reference: String,
    pub age_hours: Option<i64>,
    pub why: String,
    pub todo: String,
}

impl Row {
    fn json(&self) -> Value {
        json!({"who": self.who, "what": self.what, "ref": self.reference,
            "age_hours": self.age_hours, "why": self.why, "do": self.todo})
    }
}

fn hours_since(at: Option<&str>, now: Timestamp) -> Option<i64> {
    let t = parse_rfc3339(at?)?;
    Some((now.0 - t.0).max(0) / 3600)
}

/// Who a PR waits on while its gates are not green.
fn who_waits(why: &str) -> &'static str {
    if why.starts_with("review-verdict") {
        "reviewer"
    } else {
        "ci"
    }
}

/// Why a waiting release run waits: the environments it names, or "unknown".
pub fn release_why(envs: Option<&[String]>) -> String {
    match envs {
        None => "unknown".into(),
        Some([]) => "waits, but no environment is listed as pending".into(),
        Some(e) => format!(
            "waits for the tap on environment {}",
            e.iter()
                .map(|n| inert(n, 60))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn cell(t: &str) -> String {
    t.replace('|', "\\|").replace(['\n', '\r'], " ")
}

/// The rows as a markdown table: a header, its rule, one line per row.
pub fn markdown(rows: &[Row]) -> String {
    let mut out = String::from(
        "| who | what | ref | age_h | why | do |\n| --- | --- | --- | --- | --- | --- |",
    );
    for r in rows {
        let age = r.age_hours.map_or(String::new(), |h| h.to_string());
        out.push_str(&format!(
            "\n| {} | {} | {} | {} | {} | {} |",
            r.who,
            cell(&r.what),
            cell(&r.reference),
            age,
            cell(&r.why),
            cell(&r.todo)
        ));
    }
    out
}

fn pr_rows(
    gh: &dyn Github,
    app: &App,
    rows: &mut Vec<Row>,
    skipped: &mut Vec<Value>,
) -> Result<()> {
    let now = app.ctx.now;
    let board = super::approve::board(gh, &app.ctx, true)?;
    for (pr, why) in &board.skipped {
        skipped.push(json!({"pr": pr, "why": inert(why, 200)}));
    }
    // The no-CI path reads PRs from their ready summaries: there are no gates to re-read.
    let no_ci = crate::cli::pr_no_ci::local_default(gh)?;
    let mut pulls = match gh.list_pulls(None, IssueState::Open) {
        Ok(p) => p,
        Err(_) => return Ok(()),
    };
    pulls.sort_by_key(|p| p.number);
    for p in pulls {
        let n = p.number;
        let age = hours_since(p.updated_at.as_deref(), now);
        let what = format!("PR #{n} {}", inert(&p.title, 80));
        if let Some(r) = board.ready.iter().find(|r| r.pr == n) {
            rows.push(Row {
                who: "owner",
                what,
                reference: format!("#{n}"),
                age_hours: age,
                why: format!("approval wanted ({})", inert(&r.risk.join(", "), 80)),
                todo: format!(
                    "comment `/bosun approve {}` on PR #{n}, or run `bosun approve {n}@{}` on your machine",
                    r.head_sha, r.head_sha
                ),
            });
            continue;
        }
        if no_ci || board.skipped.iter().any(|(pr, _)| *pr == Some(n)) {
            continue;
        }
        // Not ready: read its gates the way the board does, to say who it waits on. (The board
        // keeps its waiting list private, and `approve.rs` stays as it is.)
        let Ok(history) = crate::github::gate::gate_history(gh, &p.head_sha) else {
            continue;
        };
        let stats: Vec<Stat> = history
            .into_iter()
            .map(|s| Stat {
                context: s.context,
                state: s.state,
                description: s.description,
                creator: s.creator,
            })
            .collect();
        let Ok(checks) = gh.check_runs(&p.head_sha) else {
            continue;
        };
        let runs: Vec<Run> = checks
            .into_iter()
            .map(|r| Run {
                id: r.id,
                name: r.name,
                conclusion: r.conclusion,
                at: r.completed_at.or(r.started_at).unwrap_or_default(),
                app: r.app,
            })
            .collect();
        match readiness(&stats, &runs) {
            Readiness::NotWaiting => {}
            Readiness::Waiting(why) => rows.push(Row {
                who: who_waits(why),
                what,
                reference: format!("#{n}"),
                age_hours: age,
                why: why.into(),
                todo: format!("wait; `bosun review-loop {n}` says the next step"),
            }),
            // Ready by its statuses but not on the board: an owner's review withdrew it.
            Readiness::Ready(_) => rows.push(Row {
                who: "owner",
                what,
                reference: format!("#{n}"),
                age_hours: age,
                why: "an owner's approval of this head is withdrawn".into(),
                todo: "approve again with a GitHub review; `bosun approve --list` says more".into(),
            }),
        }
    }
    Ok(())
}

fn release_rows(gh: &dyn Github, rows: &mut Vec<Row>) {
    let Ok(runs) = gh.waiting_runs() else {
        rows.push(Row {
            who: "owner",
            what: "release runs that wait for the environment tap".into(),
            reference: "release".into(),
            age_hours: None,
            why: release_why(None),
            todo: "open the Actions tab and approve a waiting release deployment".into(),
        });
        return;
    };
    for run in runs {
        if run.status != "waiting" || !run.path.to_ascii_lowercase().contains("release") {
            continue;
        }
        let envs = gh.pending_deployments(run.id).unwrap_or(None);
        rows.push(Row {
            who: "owner",
            what: format!("release run {} waits for the environment tap", run.id),
            reference: format!("run {}", run.id),
            age_hours: None,
            why: release_why(envs.as_deref()),
            todo: format!(
                "open {} and approve the deployment",
                inert(&run.html_url, 200)
            ),
        });
    }
}

pub fn run(dir: Option<&Path>, args: &InboxArgs) -> CmdResult {
    let app = App::load(dir)?;
    let (gh, ctx) = (app.gh.as_ref(), &app.ctx);
    let now = ctx.now;
    let mut rows: Vec<Row> = Vec::new();
    let mut skipped = Vec::new();

    pr_rows(gh, &app, &mut rows, &mut skipped)?;
    release_rows(gh, &mut rows);

    let open = open_issues_grouped(gh)?;
    if let Some(i) = open.with_label(MAIN_RED_LABEL) {
        rows.push(Row {
            who: "agent",
            what: format!("main is red: issue #{}", i.number),
            reference: format!("#{}", i.number),
            age_hours: hours_since(Some(&i.updated_at), now),
            why: "a red main blocks or warns, by [main_health]".into(),
            todo: format!("fix what #{} names, or run `bosun heal`", i.number),
        });
    }
    for (st, group) in &open.by_state {
        if *st == State::NeedsHuman {
            for i in group {
                rows.push(Row {
                    who: "owner",
                    what: format!("ask on #{} {}", i.number, inert(&i.title, 80)),
                    reference: format!("#{}", i.number),
                    age_hours: hours_since(Some(&i.updated_at), now),
                    why: "an open question waits for an owner's answer".into(),
                    todo: format!(
                        "answer on issue #{} (the Slack or chat form `bosun answer {}`)",
                        i.number, i.number
                    ),
                });
            }
        }
        if st.is_active() {
            for i in group {
                for lease in leases_of(i.number, &trusted_notes(gh, i.number)?) {
                    if lease.session != ctx.session {
                        continue;
                    }
                    let live = lease.is_live(now);
                    rows.push(Row {
                        who: "agent",
                        what: format!("task #{} {}", i.number, inert(&i.title, 80)),
                        reference: format!("#{}", i.number),
                        age_hours: hours_since(Some(&i.updated_at), now),
                        why: if live {
                            "this session holds the lease".into()
                        } else {
                            "this session's lease expired".into()
                        },
                        todo: "bosun resume".into(),
                    });
                }
            }
        }
    }
    for label in BOT_LABELS {
        let ages = ages_days(open.all.iter().filter(|i| has(i, label)), now);
        let Some(oldest) = ages.iter().max() else {
            continue;
        };
        rows.push(Row {
            who: "agent",
            what: format!("{} open `{label}` issues", ages.len()),
            reference: label.to_string(),
            age_hours: Some(oldest * 24),
            why: "bosun filed them for an agent to fix".into(),
            todo: format!("`bosun claim <issue>` for one labelled `{label}`"),
        });
    }
    let ready: Vec<i64> = ages_days(
        open.by_state
            .iter()
            .filter(|(st, _)| *st == State::Ready)
            .flat_map(|(_, g)| g),
        now,
    );
    if let Some(oldest) = ready.iter().max().filter(|d| **d >= STALE_READY_DAYS) {
        rows.push(Row {
            who: "agent",
            what: format!("{} tasks wait in `ready`", ready.len()),
            reference: "bosun:state/ready".into(),
            age_hours: Some(oldest * 24),
            why: "nobody claimed them".into(),
            todo: "`bosun wave plan <epic>`, then `bosun claim <issue>`".into(),
        });
    }

    match args.for_who.as_deref() {
        Some("owner") => rows.retain(|r| r.who == "owner"),
        Some("agent") => rows.retain(|r| r.who != "owner"),
        _ => {}
    }
    let mut data = json!({
        "rows": rows.iter().map(Row::json).collect::<Vec<_>>(),
        "skipped": skipped,
    });
    if args.md {
        data["md"] = json!(markdown(&rows));
    }
    Ok(Outcome::data(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_environment_is_named_and_an_unreadable_one_is_unknown() {
        assert_eq!(release_why(None), "unknown");
        let why = release_why(Some(&["release".to_string()]));
        assert!(why.contains("`release`"), "{why}");
        assert!(release_why(Some(&[])).contains("no environment"));
    }

    #[test]
    fn markdown_has_a_line_per_row_and_escapes_pipes() {
        let row = Row {
            who: "owner",
            what: "a|b".into(),
            reference: "#1".into(),
            age_hours: Some(3),
            why: "w".into(),
            todo: "d".into(),
        };
        let md = markdown(&[row]);
        assert_eq!(md.lines().count(), 3);
        assert!(md.contains("a\\|b"));
    }
}
