//! `berth down` (spec §11): remove the worktree of a task, free its ports, drop its entry.
//! The branch stays unless `--delete-branch` and it is merged into `[worktree].base`.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::cache;
use crate::cli::DownArgs;
use crate::config;
use crate::db;
use crate::git::{self, WorktreeInfo};
use crate::hooks::run_hooks;
use crate::manifest::{Entry, Manifest, Owner, State};
use crate::ops::up::{ports_item, repo_lock, unreserve};
use crate::registry;
use crate::report::{Action, Item, Report};
use crate::{BerthError, Ctx, sys};

pub fn down(ctx: &Ctx, args: &DownArgs) -> Result<Report, BerthError> {
    let task = match &args.task {
        Some(task) => task.as_str().to_string(),
        None => crate::ops::env::cwd_entry(ctx, &Manifest::load(&ctx.repo.main)?)?
            .task
            .clone(),
    };
    let mode = if args.force {
        Mode::Force
    } else {
        Mode::Normal
    };
    down_task(ctx, &task, mode, args.delete_branch)
}

/// How far `down_task` goes when something is in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Any problem refuses or fails.
    Normal,
    /// `up` and `doctor --fix` clearing what a crash left: a failed teardown or database drop is
    /// ignored, but nobody asked to delete work, so work in the worktree still refuses.
    Repair,
    /// The user's `--force`: work in the worktree is discarded.
    Force,
}

/// Whether `entry` is what `Mode::Repair` may remove: a dead `up` or `down`, or a lost directory.
fn broken(entry: &Entry) -> bool {
    match entry.state {
        State::Creating | State::Removing => !entry.owner.alive(),
        State::Ready => !entry.path.exists(),
        State::Failed => false,
    }
}

/// Work that would be gone with a worktree, and what saves it.
pub(crate) struct Risk {
    pub what: String,
    pub fix: String,
    /// Whether `--force` helps (git cannot remove a worktree without its `.git`).
    forcible: bool,
}

impl Risk {
    fn new(what: impl Into<String>, fix: impl Into<String>) -> Self {
        Risk {
            what: what.into(),
            fix: fix.into(),
            forcible: true,
        }
    }

    fn advice(&self, mode: Mode, task: &str) -> String {
        let Risk { what, fix, .. } = self;
        match mode {
            _ if !self.forcible => format!("{what}; {fix}"),
            Mode::Repair => {
                format!("{what}; {fix}, or run berth down --force {task} to discard it")
            }
            _ => format!("{what}; {fix} or pass --force"),
        }
    }
}

/// What removing the registered worktree `wt` would lose: a git operation in progress,
/// uncommitted changes, or a HEAD no ref has. Of a missing directory git still knows the HEAD.
/// `base` is the commit the task started from.
pub(crate) fn work_at_risk(
    main: &Path,
    wt: &WorktreeInfo,
    base: &str,
) -> Result<Option<Risk>, BerthError> {
    at_risk(main, wt, base, false)
}

/// `work_at_risk` for the rollback of a failed `up`: the untracked files are setup's output (a
/// failed install leaves plenty), not work.
pub(crate) fn rollback_risk(
    main: &Path,
    path: &Path,
    base: &str,
) -> Result<Option<Risk>, BerthError> {
    match find_worktree(main, path)? {
        Some(wt) => at_risk(main, &wt, base, true),
        None => Ok(None),
    }
}

fn at_risk(
    main: &Path,
    wt: &WorktreeInfo,
    base: &str,
    rollback: bool,
) -> Result<Option<Risk>, BerthError> {
    if wt.path.exists() {
        if let Some(risk) = unreadable(&wt.path) {
            return Ok(Some(risk));
        }
        if let Some(name) = git::operation_in_progress(&wt.path)? {
            return Ok(Some(Risk::new(
                format!("{name} in progress"),
                "finish or abort it",
            )));
        }
        if rollback {
            if git::tracked_changes(&wt.path)? {
                return Ok(Some(Risk::new("changes to tracked files", "commit them")));
            }
        } else if git::dirty(&wt.path)? {
            return Ok(Some(Risk::new("uncommitted changes", "commit them")));
        }
        if let Some(edit) = git::hidden_edit(&wt.path)? {
            return Ok(Some(hidden(&edit)));
        }
        if git::has_submodules(&wt.path)? || !git::submodules(&wt.path)?.is_empty() {
            // Older than the worktree, so what it records was not made in the clones there.
            let base = BTreeSet::from([base.to_string()]);
            let mut upstream = git::gitlinks(&git::git_dir(main)?, &base)?;
            if let Some(risk) = submodule_risk(&wt.path, &mut upstream, rollback)? {
                return Ok(Some(risk));
            }
        }
    }
    lost_head(main, wt)
}

/// Work in the submodules of `wt`. Their clones live in the git dir of the worktree and are
/// deleted with it, so a commit is safe only when a remote has it. `upstream` commits came from one;
/// those they record as nested submodules are added. A rollback looks for commits only.
fn submodule_risk(
    wt: &Path,
    upstream: &mut BTreeSet<String>,
    rollback: bool,
) -> Result<Option<Risk>, BerthError> {
    for sub in git::submodules(wt)? {
        let dir = wt.join(&sub);
        let name = sub.display();
        let inside = |risk: Risk| {
            Ok(Some(Risk::new(
                format!("{} in submodule {name}", risk.what),
                risk.fix,
            )))
        };
        if std::fs::symlink_metadata(dir.join(".git")).is_err() {
            // git status says nothing about files here.
            if !rollback && std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
                return inside(Risk::new(
                    "files without a checkout",
                    "move them out of the worktree",
                ));
            }
            continue;
        }
        if let Some(risk) = unreadable(&dir) {
            return inside(risk);
        }
        if !rollback {
            if let Some(name) = git::operation_in_progress(&dir)? {
                return inside(Risk::new(
                    format!("{name} in progress"),
                    "finish or abort it",
                ));
            }
            if git::dirty(&dir)? {
                return inside(Risk::new("uncommitted changes", "commit and push them"));
            }
            if let Some(edit) = git::hidden_edit(&dir)? {
                return inside(hidden(&edit));
            }
        }
        let clone = git::git_dir(&dir)?;
        upstream.extend(git::gitlinks(&clone, upstream)?);
        if let Some(sha) = git::unpushed(&clone, upstream)? {
            return inside(unpushed(&sha));
        }
        if let Some(risk) = submodule_risk(&dir, upstream, rollback)? {
            return inside(risk);
        }
    }
    // Clones of submodules that are not checked out now (`git submodule deinit`, another branch).
    // A clone comes before those nested in it.
    for dir in git::module_dirs(wt)? {
        upstream.extend(git::gitlinks(&dir, upstream)?);
        if let Some(sha) = git::unpushed(&dir, upstream)? {
            let risk = unpushed(&sha);
            return Ok(Some(Risk::new(
                format!("{} in the submodule clone {}", risk.what, dir.display()),
                risk.fix,
            )));
        }
    }
    Ok(None)
}

fn unpushed(sha: &str) -> Risk {
    let short = sha.get(..12).unwrap_or(sha);
    Risk::new(
        format!("commit {short} is on no remote branch"),
        "push it from there",
    )
}

/// A checkout git cannot judge, so nobody knows what is in it.
fn unreadable(path: &Path) -> Option<Risk> {
    let shown = path.display();
    let (what, fix) = match std::fs::symlink_metadata(path.join(".git")) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            format!("{shown} has no .git"),
            "save what you need from it, delete the directory, then run berth down again",
        ),
        _ => match git::is_toplevel(path) {
            Ok(true) => return None,
            Ok(false) => (
                format!("git does not take {shown}/.git for a repository"),
                "try git worktree repair in the main checkout, then run berth down again",
            ),
            Err(err) => (
                format!(
                    "git cannot read {shown}: {}",
                    err.reason()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                "fix that, then run berth down again",
            ),
        },
    };
    Some(Risk {
        forcible: false,
        ..Risk::new(what, fix)
    })
}

fn hidden(edit: &git::HiddenEdit) -> Risk {
    let git::HiddenEdit { path, clear } = edit;
    Risk::new(
        format!("uncommitted changes that git status hides in {path}"),
        format!("run git update-index {clear} {path} and commit them"),
    )
}

/// `berth down --force <task>` with what it would discard: `--force` skips the work check.
pub(crate) fn force_advice(main: &Path, entry: &Entry) -> String {
    let risk = match find_worktree(main, &entry.path) {
        Ok(Some(wt)) => work_at_risk(main, &wt, &entry.base),
        Ok(None) => Ok(None),
        Err(err) => Err(err),
    };
    let found = match risk {
        Ok(None) => "no work at risk".to_string(),
        Ok(Some(risk)) => format!("at risk: {}", risk.what),
        Err(err) => format!("could not check it for work: {}", err.reason()),
    };
    format!("berth down --force {} ({found})", entry.task)
}

/// The HEAD of `wt` when no branch, tag or other shared ref contains it.
pub(crate) fn lost_head(main: &Path, wt: &WorktreeInfo) -> Result<Option<Risk>, BerthError> {
    // All zeros: a branch without commits.
    if wt.head.bytes().all(|b| b == b'0') || git::on_a_ref(main, &wt.head)? {
        return Ok(None);
    }
    let short = wt.head.get(..12).unwrap_or(&wt.head);
    Ok(Some(Risk::new(
        format!("HEAD {short} is on no branch or tag"),
        format!("keep it with git branch <name> {short}"),
    )))
}

/// `berth down <task>` for a task name already validated (also used by `gc`, `up` and `doctor`).
pub(crate) fn down_task(
    ctx: &Ctx,
    task: &str,
    mode: Mode,
    delete_branch: bool,
) -> Result<Report, BerthError> {
    let force = mode == Mode::Force;
    let lenient = mode != Mode::Normal;
    let repo = &ctx.repo;
    let main = &repo.main;
    let state = registry::state_dir()?;

    // 1. Repo lock. A task without an entry may still own a block a crashed `up` left behind.
    let guard = repo_lock(repo)?;
    let mut manifest = Manifest::load(main)?;
    let Some(entry) = manifest.find(task).cloned() else {
        let freed = unreserve(&state, main, task)?;
        let mut report = Report::new("down");
        report.items.push(if freed > 0 {
            Item::new("ports", task, Action::Remove, "released an orphaned block")
        } else {
            Item::new(
                "worktree",
                task,
                Action::Ok,
                "no such task; nothing to remove (see berth ls)",
            )
        });
        return Ok(report);
    };
    let cfg = config::load(main)?;
    let path = entry.path.clone();

    // 2. Someone is still creating or removing it. A live owner on this host is a real `up` or
    // `down` and always refuses. One on another host cannot be verified: a `removing` task is
    // taken over (the checks below still apply, and the other `down` stops at step 7 once it
    // lost the entry), a `creating` one only with `--force`.
    let busy = match entry.state {
        State::Creating => Some("created"),
        State::Removing => Some("removed"),
        State::Ready | State::Failed => None,
    };
    if let Some(doing) = busy
        && entry.owner.alive()
    {
        let foreign = entry.owner.host != sys::hostname();
        if !(foreign && (force || entry.state == State::Removing)) {
            let reason = if foreign {
                format!(
                    "task is being {doing} by pid {} on another host ({}); cannot verify; \
                     if that up is gone, run {}",
                    entry.owner.pid,
                    entry.owner.host,
                    force_advice(main, &entry)
                )
            } else {
                format!("task is being {doing} by pid {}", entry.owner.pid)
            };
            return Ok(refused(
                vec![Item::new("worktree", task, Action::Refused, reason)],
                &entry,
            ));
        }
    }

    // The caller looked without the lock: another berth may have repaired the task since.
    if mode == Mode::Repair && !broken(&entry) {
        let reason = "no longer interrupted (another berth changed it); run the command again";
        return Ok(refused(
            vec![Item::new("worktree", task, Action::Refused, reason)],
            &entry,
        ));
    }

    // Windows cannot delete a directory that is some process's cwd, ours included.
    leave(main, &path);

    // Only a registered linked worktree is berth's to inspect, run hooks in or remove.
    let worktree = find_worktree(main, &path)?;
    let registered = worktree.is_some();

    // The whole root away looks like an unmounted disk, not a deleted task. An `up` killed before
    // it made the root left nothing git knows of, and still heals.
    if mode == Mode::Repair
        && (registered || entry.state == State::Ready)
        && !path.exists()
        && let Some(root) = path.parent().filter(|root| !root.exists())
    {
        let reason = format!(
            "worktree root {} is missing (an unmounted disk?); bring it back, or run berth down \
             {task} if it is gone for good",
            root.display()
        );
        return Ok(refused(
            vec![Item::new("worktree", task, Action::Refused, reason)],
            &entry,
        ));
    }

    // 3 and 4. Refusals change nothing.
    let mut refusals = Vec::new();
    if !force
        && let Some(wt) = &worktree
        && let Some(risk) = work_at_risk(main, wt, &entry.base)?
    {
        let advice = risk.advice(mode, task);
        let reason = match mode {
            Mode::Repair => format!("{} was interrupted with {advice}", path.display()),
            _ => advice,
        };
        refusals.push(Item::new("worktree", task, Action::Refused, reason));
    }
    let branch_present = git::branch_exists(main, &entry.branch)?;
    if delete_branch && branch_present {
        let base = git::resolve_commit(main, &cfg.worktree.base)?;
        if !git::is_merged(main, &entry.branch, &base)? {
            refusals.push(Item::new(
                "branch",
                &entry.branch,
                Action::Refused,
                "branch has unmerged commits; merge it or delete it with git branch -D",
            ));
        }
    }
    if !refusals.is_empty() {
        return Ok(refused(refusals, &entry));
    }

    // 5. Mark `removing`, then work without the repo lock (the teardown hook may be slow).
    let mut removing = entry.clone();
    removing.state = State::Removing;
    // Owner = this down, so `doctor --fix` can tell it from one that died.
    let me = Owner::me();
    removing.owner = me.clone();
    manifest.upsert(removing);
    manifest.save(main)?;
    drop(guard);

    let mut items = Vec::new();

    // 6. Teardown.
    if !path.exists() {
        items.push(Item::new(
            "teardown",
            task,
            Action::Skipped,
            "worktree directory missing",
        ));
    } else if registered {
        let timeout = Duration::from_secs(cfg.teardown.timeout_secs);
        let hoard = cache::hoard(main, &cfg.cache).filter(|_| !cfg.teardown.run.is_empty());
        let hook_env = cache::hook_env(&entry.env, hoard.as_ref());
        if let Err(err) = run_hooks("teardown", &cfg.teardown.run, &path, &hook_env, timeout) {
            if !lenient {
                return Err(err);
            }
            eprintln!("warning: {err}");
            items.push(Item::new(
                "teardown",
                task,
                Action::Drift,
                "teardown failed (ignored by --force)",
            ));
        }
    }

    // 6b. The database, before its worktree goes (sqlite lives in the worktree and needs nothing).
    if let Some(record) = &entry.db {
        let cwd = if registered && path.exists() {
            &path
        } else {
            main
        };
        let timeout = cfg
            .db
            .as_ref()
            .map_or(Duration::from_secs(300), |d| d.timeout());
        match db::drop(main, cwd, record, lenient, &entry.env, timeout) {
            Ok(item) => items.extend(item),
            Err(err) if lenient => {
                eprintln!("warning: {err}");
                items.push(Item::new(
                    "db",
                    &record.name,
                    Action::Drift,
                    "not dropped (ignored by --force)",
                ));
            }
            Err(err) => {
                return Err(BerthError::Env(format!(
                    "{err}; the entry stays `removing`: fix it and run berth down {task} again, \
                     or pass --force"
                )));
            }
        }
    }

    // 7. Remove the worktree, free the ports, drop the entry, then the branch.
    let _guard = repo_lock(repo)?;
    let mut manifest = Manifest::load(main)?;
    // `berth down --force` on another host may have taken the entry while no lock was held; the
    // worktree at this path can be a new one by now.
    if !manifest
        .find(task)
        .is_some_and(|e| e.state == State::Removing && e.owner == me)
    {
        items.push(Item::new(
            "worktree",
            task,
            Action::Refused,
            "another berth took over this task during teardown; worktree and ports left to it",
        ));
        return Ok(refused(items, &entry));
    }
    if !registered && path.exists() {
        items.push(Item::new(
            "worktree",
            task,
            Action::Skipped,
            format!(
                "{} is not a worktree of this repo; left in place",
                path.display()
            ),
        ));
    } else {
        // Looked up again: the teardown hook, or an agent beside it, may have worked since step 3.
        let found = find_worktree(main, &path)?;
        let locked = found.as_ref().and_then(|wt| wt.locked.clone());
        if let Some(wt) = found {
            let risk = if force {
                lost_head(main, &wt)
            } else {
                work_at_risk(main, &wt, &entry.base)
            };
            match risk {
                Ok(Some(risk)) if !force => {
                    return Err(BerthError::Env(format!(
                        "after teardown: {}; the entry stays `removing`",
                        risk.advice(mode, task)
                    )));
                }
                Ok(Some(_)) => eprintln!(
                    "warning: --force dropped HEAD {}, which no branch or tag has; git branch \
                     <name> <that commit> restores it until git gc prunes it",
                    wt.head
                ),
                Err(err) if !force => return Err(err),
                Ok(None) | Err(_) => {}
            }
        }
        // git's own lock while `git worktree add` runs; a killed one leaves it behind.
        if force && locked.as_deref() == Some("initializing") {
            git::worktree_unlock(main, &path)?;
        }
        if path.exists() {
            // git refuses every worktree with submodules; those were checked just above.
            let git_force = force || git::has_submodules(&path)?;
            git::worktree_remove(main, &path, git_force).map_err(|err| match err {
                BerthError::Git { .. } if locked.as_ref().is_some_and(|r| r != "initializing") => {
                    BerthError::Env(format!(
                        "{err}; the entry stays `removing`: if nobody needs the lock, run git \
                         worktree unlock {}, then berth down {task}",
                        path.display()
                    ))
                }
                BerthError::Git { .. } if !force => {
                    let way_out = match mode {
                        Mode::Repair => format!("run berth down --force {task}"),
                        _ => "pass --force".into(),
                    };
                    BerthError::Env(format!(
                        "{err}; the entry stays `removing`: fix that or {way_out} to remove it anyway"
                    ))
                }
                other => other,
            })?;
        } else if registered {
            // Only this record: `git worktree prune` would also drop the HEAD of any other
            // worktree whose directory is away (an unmounted disk). A locked one stays.
            if let Err(err) = git::worktree_remove(main, &path, force) {
                eprintln!("warning: git keeps its record of {}: {err}", path.display());
            }
        }
        items.push(Item::new(
            "worktree",
            task,
            Action::Remove,
            path.display().to_string(),
        ));
    }
    unreserve(&state, main, task)?;
    items.push(ports_item(&entry.ports, Action::Remove));
    manifest.remove(task);
    manifest.save(main)?;
    if delete_branch && branch_present {
        // The teardown hook may have committed since the check in step 4: never lose commits.
        let merged = git::resolve_commit(main, &cfg.worktree.base)
            .and_then(|base| git::is_merged(main, &entry.branch, &base))
            .map_err(|err| {
                BerthError::Env(format!(
                    "{err}; the worktree and ports were already removed and branch {} was kept; \
                     delete it with git branch -d once it is merged",
                    entry.branch
                ))
            })?;
        if merged {
            git::delete_branch(main, &entry.branch)?;
            items.push(Item::new("branch", &entry.branch, Action::Remove, "merged"));
        } else {
            items.push(Item::new(
                "branch",
                &entry.branch,
                Action::Skipped,
                "branch has unmerged commits (made during teardown); kept",
            ));
        }
    }
    // Kept while another task lives in it: `Mode::Repair` takes a missing root for a lost disk.
    if let Some(root) = path.parent()
        && !manifest
            .worktrees
            .iter()
            .any(|e| e.path.parent() == Some(root))
    {
        // Only succeeds when empty.
        let _ = std::fs::remove_dir(root);
    }

    let mut report = Report::new("down");
    report.items = items;
    Ok(report)
}

fn refused(items: Vec<Item>, entry: &Entry) -> Report {
    let mut report = Report::new("down");
    report.items = items;
    report.exit_code = 1;
    report.worktrees = vec![entry.clone()];
    report
}

/// Move this process out of `worktree` (to the main checkout) so removing it cannot fail on
/// a held cwd. Does nothing when the cwd is elsewhere.
pub fn leave(main: &Path, worktree: &Path) {
    let canon = |p: &Path| sys::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let Ok(cwd) = std::env::current_dir()
        && crate::sys::path_within(&canon(&cwd), &canon(worktree))
    {
        let _ = std::env::set_current_dir(main);
    }
}

/// The linked worktree git knows at `path` (never the main checkout).
pub(crate) fn find_worktree(main: &Path, path: &Path) -> Result<Option<WorktreeInfo>, BerthError> {
    let want = crate::sys::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if crate::sys::path_within(&want, main) && crate::sys::path_within(main, &want) {
        return Ok(None);
    }
    Ok(git::worktree_list(main)?.into_iter().find(|w| {
        let have = crate::sys::canonicalize(&w.path).unwrap_or_else(|_| w.path.clone());
        crate::sys::path_within(&have, &want) && crate::sys::path_within(&want, &have)
    }))
}
