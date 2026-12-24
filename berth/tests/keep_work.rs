//! berth never deletes work without `--force`: every path that removes a worktree, tried against
//! uncommitted files, commits no ref has and half-done git operations.

mod common;

use common::{Fixture, git, write};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Output;

/// Above every pid_max, so never a live process.
const DEAD: u32 = 4_194_999;

fn wt(fx: &Fixture, task: &str) -> PathBuf {
    berth::sys::canonicalize(fx.root.path())
        .unwrap()
        .join("repo.berth")
        .join(task)
}

fn berth(fx: &Fixture, args: &[&str]) -> Output {
    fx.berth().args(args).output().expect("run berth")
}

fn up(fx: &Fixture, task: &str) {
    let out = berth(fx, &["up", task]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", stderr(out)))
}

/// The `(action, reason)` of the worktree item for `task`.
fn item(v: &Value, task: &str) -> (String, String) {
    let i = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "worktree" && i["key"] == task)
        .unwrap_or_else(|| panic!("no worktree item for {task}: {v}"));
    (
        i["action"].as_str().unwrap().into(),
        i["reason"].as_str().unwrap().into(),
    )
}

/// Leave every task in `state`, owned by a dead process of this host.
fn interrupt(fx: &Fixture, state: &str) {
    let path = fx.repo.join(".agents/worktrees.json");
    let mut m: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for e in m["worktrees"].as_array_mut().unwrap() {
        e["state"] = state.into();
        e["owner"]["pid"] = DEAD.into();
    }
    fs::write(&path, serde_json::to_vec_pretty(&m).unwrap()).unwrap();
}

fn world() -> Fixture {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", "");
    up(&fx, "a");
    fx
}

#[test]
fn up_keeps_a_dirty_interrupted_worktree() {
    let fx = world();
    write(&wt(&fx, "a"), "work.txt", "unsaved");
    interrupt(&fx, "creating");
    let out = berth(&fx, &["up", "a", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(1), "{v}");
    assert_eq!(v["command"], "up");
    let (action, reason) = item(&v, "a");
    assert_eq!(action, "refused");
    assert!(
        reason.contains(&wt(&fx, "a").display().to_string())
            && reason.contains("berth down --force a"),
        "{reason}"
    );
    assert!(wt(&fx, "a").join("work.txt").exists(), "work deleted");
    // The way out: commit, then `up` heals and the commit is still on the branch.
    git(&wt(&fx, "a"), &["add", "."]);
    git(&wt(&fx, "a"), &["commit", "-q", "-m", "work"]);
    up(&fx, "a");
    assert!(wt(&fx, "a").join("work.txt").exists());
}

#[test]
fn doctor_fix_keeps_dirty_worktrees_and_heals_clean_ones() {
    for state in ["creating", "removing"] {
        let fx = world();
        up(&fx, "b");
        // A change to a tracked file, not only an untracked one.
        write(&wt(&fx, "a"), ".gitignore", "changed\n");
        interrupt(&fx, state);
        let out = berth(&fx, &["doctor", "--fix", "--json"]);
        let v = json(&out);
        assert_eq!(out.status.code(), Some(1), "{v}");
        let (action, reason) = item(&v, "a");
        assert_eq!(action, "drift", "{v}");
        assert!(reason.contains("berth down --force a"), "{reason}");
        assert_eq!(
            fs::read_to_string(wt(&fx, "a").join(".gitignore")).unwrap(),
            "changed\n"
        );
        assert_eq!(item(&v, "b").0, "remove", "{v}");
        assert!(!wt(&fx, "b").exists());
    }
}

/// `status.showUntrackedFiles = no` also blinds git's own check in `git worktree remove`.
#[test]
fn hidden_untracked_files_still_count() {
    let fx = world();
    git(&fx.repo, &["config", "status.showUntrackedFiles", "no"]);
    write(&wt(&fx, "a"), "work.txt", "unsaved");
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(wt(&fx, "a").join("work.txt").exists());
}

/// Files that appear while a repair's teardown runs are kept too.
#[test]
fn repair_never_forces_git() {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", "[teardown]\nrun = \"echo x > late.txt\"");
    git(&fx.repo, &["config", "status.showUntrackedFiles", "no"]);
    up(&fx, "a");
    interrupt(&fx, "creating");
    let out = berth(&fx, &["doctor", "--fix", "--json"]);
    let v = json(&out);
    assert_eq!(item(&v, "a").0, "drift", "{v}");
    assert!(wt(&fx, "a").join("late.txt").exists());
}

/// `b` was broken when `doctor` listed it and is healthy when its turn comes.
#[test]
fn repair_rechecks_under_the_lock() {
    let fx = Fixture::new();
    fx.config(
        &fx.repo,
        "",
        "[teardown]\nrun = 'case \"$PWD\" in */a) mv ../b.away ../b;; esac'",
    );
    up(&fx, "a");
    interrupt(&fx, "creating");
    up(&fx, "b");
    fs::rename(wt(&fx, "b"), wt(&fx, "b.away")).unwrap();
    let out = berth(&fx, &["doctor", "--fix", "--json"]);
    let v = json(&out);
    assert_eq!(item(&v, "a").0, "remove", "{v}");
    assert_eq!(item(&v, "b").0, "drift", "{v}");
    assert!(wt(&fx, "b").exists(), "a healthy worktree was deleted");
}

/// Commit `file` in the worktree of `task`; returns the new HEAD.
fn commit(fx: &Fixture, task: &str, file: &str) -> String {
    let dir = wt(fx, task);
    write(&dir, file, file);
    git(&dir, &["add", file]);
    git(&dir, &["commit", "-q", "-m", file]);
    git(&dir, &["rev-parse", "HEAD"]).trim().to_string()
}

/// `a` with one commit, merged into main, then one more commit on a detached HEAD.
fn detached_after_merge() -> (Fixture, String) {
    let fx = world();
    commit(&fx, "a", "one.txt");
    git(&fx.repo, &["merge", "-q", "--ff-only", "berth/a"]);
    git(&wt(&fx, "a"), &["checkout", "-q", "--detach"]);
    let head = commit(&fx, "a", "two.txt");
    (fx, head)
}

#[test]
fn down_and_gc_keep_a_commit_no_ref_has() {
    let (fx, head) = detached_after_merge();
    let out = berth(&fx, &["gc", "--delete-branch", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(0), "{v}");
    let (action, reason) = item(&v, "a");
    assert_eq!(action, "skipped", "{v}");
    assert!(
        reason.starts_with("kept: ") && reason.contains(&head[..12]),
        "{reason}"
    );
    let out = berth(&fx, &["down", "a", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(1), "{v}");
    let (action, reason) = item(&v, "a");
    assert_eq!(action, "refused");
    assert!(
        reason.contains(&format!("git branch <name> {}", &head[..12])),
        "{reason}"
    );
    assert!(wt(&fx, "a").exists());
    // The way out works.
    git(&fx.repo, &["branch", "rescued", &head]);
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn a_detached_head_that_a_ref_has_is_fine() {
    let fx = world();
    commit(&fx, "a", "one.txt");
    git(&wt(&fx, "a"), &["checkout", "-q", "--detach"]);
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn force_names_the_commit_it_drops() {
    let (fx, head) = detached_after_merge();
    let out = berth(&fx, &["down", "a", "--force"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains(&head), "{}", stderr(&out));
}

#[test]
fn repair_keeps_a_commit_no_ref_has() {
    for cmd in [["up", "a", "--json"], ["doctor", "--fix", "--json"]] {
        let (fx, _) = detached_after_merge();
        interrupt(&fx, "creating");
        let out = berth(&fx, &cmd);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        let reason = item(&json(&out), "a").1;
        assert!(reason.contains("on no branch or tag"), "{reason}");
        assert!(wt(&fx, "a").join("two.txt").exists());
    }
}

/// The directory is gone (an unmounted disk, `rm -rf`), but git still knows its HEAD.
#[test]
fn a_lost_directory_still_protects_its_head() {
    let (fx, head) = detached_after_merge();
    fs::remove_dir_all(wt(&fx, "a")).unwrap();
    for cmd in [["down", "a", "--json"], ["doctor", "--fix", "--json"]] {
        let out = berth(&fx, &cmd);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            git(&fx.repo, &["worktree", "list", "--porcelain"]).contains(&head),
            "{cmd:?} dropped the last pointer to {head}"
        );
    }
}

/// `git worktree prune` drops every worktree whose directory is away, berth's or not.
#[test]
fn down_leaves_other_worktrees_registered() {
    let fx = world();
    let other = fx.root.path().join("other");
    git(
        &fx.repo,
        &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
    );
    write(&other, "o.txt", "o");
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "o"]);
    let head = git(&other, &["rev-parse", "HEAD"]);
    fs::rename(&other, fx.root.path().join("unmounted")).unwrap();
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(git(&fx.repo, &["worktree", "list", "--porcelain"]).contains(head.trim()));
}

/// Run git where a conflict or a stop (exit 1) is the point.
fn git_stops(fx: &Fixture, args: &[&str]) {
    let _ = std::process::Command::new("git")
        .current_dir(wt(fx, "a"))
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "sequence.editor=sed -i.bak s/^pick/edit/",
        ])
        .args(args)
        .output()
        .unwrap();
}

#[test]
fn a_git_operation_in_progress_is_kept() {
    let ops: [(&str, &[&str]); 5] = [
        ("rebase", &["rebase", "-i", "HEAD~1"]),
        ("merge", &["merge", "--no-commit", "--no-ff", "side"]),
        ("cherry-pick", &["cherry-pick", "side"]),
        ("revert", &["revert", "--no-edit", "HEAD~1"]),
        ("bisect", &["bisect", "start"]),
    ];
    for (name, args) in ops {
        let fx = world();
        commit(&fx, "a", "one.txt");
        write(&wt(&fx, "a"), "one.txt", "two");
        git(&wt(&fx, "a"), &["commit", "-q", "-am", "two"]);
        git(&fx.repo, &["merge", "-q", "--ff-only", "berth/a"]);
        // `side` conflicts with `berth/a` for the cherry-pick; merges run with --no-commit.
        git(&fx.repo, &["branch", "side", "HEAD~2"]);
        let tmp = fx.root.path().join("side");
        git(
            &fx.repo,
            &["worktree", "add", "-q", tmp.to_str().unwrap(), "side"],
        );
        let file = if name == "cherry-pick" {
            "one.txt"
        } else {
            "s.txt"
        };
        write(&tmp, file, "side");
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "side"]);
        git_stops(&fx, args);

        let v = json(&berth(&fx, &["gc", "--json"]));
        let (action, reason) = item(&v, "a");
        assert_eq!(action, "skipped", "{name}: {v}");
        assert!(reason.contains(&format!("{name} in progress")), "{reason}");
        let out = berth(&fx, &["down", "a", "--json"]);
        let v = json(&out);
        assert_eq!(out.status.code(), Some(1), "{name}: {v}");
        let reason = item(&v, "a").1;
        assert!(reason.contains(&format!("{name} in progress")), "{reason}");
        assert!(wt(&fx, "a").exists(), "{name}");
    }
}

/// A commit the teardown hook makes on a detached HEAD.
#[test]
fn commits_made_during_teardown_are_kept() {
    let fx = Fixture::new();
    fx.config(
        &fx.repo,
        "",
        "[teardown]\nrun = \"git checkout -q --detach && git commit -q --allow-empty -m late\"",
    );
    up(&fx, "a");
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(stderr(&out).contains("on no branch or tag"));
    assert!(wt(&fx, "a").exists());
}

/// The rollback of a failed `up` may drop setup's files, not commits.
#[test]
fn rollback_keeps_commits_no_ref_has() {
    let fx = Fixture::new();
    fx.config(
        &fx.repo,
        "",
        "[setup]\nrun = \"git checkout -q --detach && git commit -q --allow-empty -m x && exit 1\"",
    );
    let out = berth(&fx, &["up", "a"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(wt(&fx, "a").exists());
    let v = json(&berth(&fx, &["ls", "--json"]));
    assert_eq!(v["worktrees"][0]["state"], "failed", "{v}");
}

/// A half-deleted worktree (no `.git`) inside the main checkout: git would answer for main.
#[test]
fn a_worktree_without_its_git_file_is_not_judged_by_the_main_checkout() {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", "[worktree]\nroot = \".worktrees\"");
    write(
        &fx.repo,
        ".git/info/exclude",
        "/.worktrees/\n/berth.toml\n/.agents/\n",
    );
    up(&fx, "a");
    let dir = fx.repo.join(".worktrees/a");
    write(&dir, "work.txt", "unsaved");
    fs::remove_file(dir.join(".git")).unwrap();
    let out = berth(&fx, &["down", "a", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(1), "{v}");
    assert!(item(&v, "a").1.contains(".git"), "{v}");
    assert!(dir.join("work.txt").exists());
}

/// `git update-index --skip-worktree` and `--assume-unchanged` hide edits from `git status`.
#[test]
fn edits_hidden_by_index_flags_are_kept() {
    for flag in ["skip-worktree", "assume-unchanged"] {
        let fx = world();
        let dir = wt(&fx, "a");
        let mark = format!("--{flag}");
        git(&dir, &["update-index", &mark, ".gitignore"]);
        let v = json(&berth(&fx, &["ls", "--json"]));
        assert!(item(&v, "a").1.contains("clean"), "{v}");
        write(&dir, ".gitignore", ".env\nmine\n");
        let v = json(&berth(&fx, &["ls", "--json"]));
        assert!(item(&v, "a").1.contains("dirty"), "{v}");
        let out = berth(&fx, &["down", "a", "--json"]);
        let v = json(&out);
        assert_eq!(out.status.code(), Some(1), "{flag}: {v}");
        let reason = item(&v, "a").1;
        let undo = format!("git update-index --no-{flag} .gitignore");
        assert!(reason.contains(&undo), "{reason}");
        assert!(dir.join(".gitignore").exists());
        // The way out: the same content as the index is no edit, flagged or not.
        write(&dir, ".gitignore", ".env\n");
        let out = berth(&fx, &["down", "a"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
}

/// Paths `git hash-object --stdin-paths` needs quoted, and a file replaced by a directory.
// Unix-only: Windows forbids these file names.
#[cfg(unix)]
#[test]
fn hidden_edits_are_found_under_odd_names() {
    let names = ["\"quoted\"", "new\nline", "back\\slash", "caf\u{e9}"];
    for edited in names {
        let fx = world();
        let dir = wt(&fx, "a");
        for name in names {
            write(&dir, name, "x");
            git(&dir, &["add", "--", name]);
        }
        git(&dir, &["commit", "-q", "-m", "names"]);
        for name in names {
            git(&dir, &["update-index", "--skip-worktree", "--", name]);
        }
        let dirty = || berth::git::hidden_edit(&dir).unwrap().is_some();
        assert!(!dirty(), "{edited:?}");
        write(&dir, edited, "y");
        assert!(dirty(), "{edited:?}");
        fs::remove_file(dir.join(edited)).unwrap();
        assert!(!dirty(), "a missing file is no work");
        write(&dir, &format!("{edited}/f"), "y");
        assert!(dirty(), "{edited:?} as a directory");
    }
}

/// Outside the cone every file is skip-worktree and absent: no work.
#[test]
fn a_sparse_checkout_is_clean() {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", "");
    write(&fx.repo, "in/a.txt", "a");
    write(&fx.repo, "out/b.txt", "b");
    git(&fx.repo, &["add", "in", "out"]);
    git(&fx.repo, &["commit", "-q", "-m", "dirs"]);
    up(&fx, "a");
    git(
        &wt(&fx, "a"),
        &["sparse-checkout", "set", "--cone", "--sparse-index", "in"],
    );
    assert!(!wt(&fx, "a").join("out").exists());
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

/// "delete the directory" is only right for a `.git` that is gone; otherwise git knows better.
#[test]
fn an_unreadable_git_file_shows_the_error_of_git() {
    let fx = world();
    let dir = wt(&fx, "a");
    let old = fs::read_to_string(dir.join(".git")).unwrap();
    fs::write(dir.join(".git"), "gitdir: /nowhere/at/all\n").unwrap();
    let out = berth(&fx, &["down", "a", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(1), "{v}");
    let reason = item(&v, "a").1;
    // git's own words: older versions name the target, newer ones (2.56) the `.git` file.
    let file = dir.join(".git").display().to_string();
    assert!(reason.contains("fatal: "), "{reason}");
    assert!(
        reason.contains("/nowhere/at/all") || reason.contains(&file),
        "{reason}"
    );
    assert!(!reason.contains("delete the directory"), "{reason}");
    fs::write(dir.join(".git"), old).unwrap();
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

/// `berth up a` whose setup runs `setup` and fails, with `teardown` as the teardown hook.
fn failed_up(setup: &str, teardown: &str) -> (Fixture, String) {
    let fx = Fixture::new();
    let hooks = format!("[setup]\nrun = '''{setup}; exit 1'''\n[teardown]\nrun = '''{teardown}'''");
    fx.config(&fx.repo, "", &hooks);
    let out = berth(&fx, &["up", "a"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let err = stderr(&out);
    (fx, err)
}

fn assert_kept_as_failed(fx: &Fixture, err: &str, why: &str) {
    assert!(wt(fx, "a").exists(), "{err}");
    let v = json(&berth(fx, &["ls", "--json"]));
    assert_eq!(v["worktrees"][0]["state"], "failed", "{v}");
    assert!(
        err.contains("not rolled back") && err.contains(why),
        "{err}"
    );
}

/// The teardown hook of a rollback may commit as well.
#[test]
fn rollback_keeps_commits_its_teardown_made() {
    let (fx, err) = failed_up(
        "true",
        "git checkout -q --detach && git commit -q --allow-empty -m late",
    );
    assert_kept_as_failed(&fx, &err, "on no branch or tag");
}

/// Setup's own files go; edits to tracked files may be someone's work.
#[test]
fn rollback_keeps_edits_to_tracked_files() {
    let (fx, err) = failed_up("echo mine >> .gitignore", "true");
    assert_kept_as_failed(&fx, &err, "changes to tracked files");
    let (fx, err) = failed_up(
        "git update-index --skip-worktree .gitignore; echo mine >> .gitignore",
        "true",
    );
    assert_kept_as_failed(&fx, &err, "git status hides");
    let (fx, _) = failed_up("echo x > untracked.txt", "echo y > late.txt");
    assert!(!wt(&fx, "a").exists());
}

/// What git cannot check is not known to be safe.
#[test]
fn rollback_keeps_what_it_cannot_check() {
    let (fx, err) = failed_up("echo 'gitdir: /nowhere' > .git", "true");
    assert_kept_as_failed(&fx, &err, "/nowhere");
    // Every step of the check fails when git cannot list the worktrees.
    let (fx, err) = failed_up(
        "echo [ > \"$(git rev-parse --git-common-dir)/config\"",
        "true",
    );
    assert!(
        wt(&fx, "a").exists() && err.contains("not rolled back"),
        "{err}"
    );
    let m = fs::read_to_string(fx.repo.join(".agents/worktrees.json")).unwrap();
    assert!(m.contains("\"failed\""), "{m}");
}

/// A setup that deleted its own worktree left nothing to keep.
#[test]
fn rollback_without_a_directory_still_cleans_up() {
    let (fx, err) = failed_up("d=$PWD; cd ..; rm -rf \"$d\"", "true");
    let v = json(&berth(&fx, &["ls", "--json"]));
    assert_eq!(v["worktrees"].as_array().unwrap().len(), 0, "{v} {err}");
}

fn admin_dir(fx: &Fixture, task: &str) -> PathBuf {
    let dir = git(&wt(fx, task), &["rev-parse", "--absolute-git-dir"]);
    PathBuf::from(dir.trim())
}

/// `kill -9` during `git worktree add` leaves git's own lock behind.
#[test]
fn force_removes_a_half_added_worktree() {
    let fx = world();
    write(&admin_dir(&fx, "a"), "locked", "initializing\n");
    interrupt(&fx, "creating");
    let out = berth(&fx, &["down", "a", "--force"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!wt(&fx, "a").exists());
}

/// A lock the user set is theirs: even `--force` keeps it and says how to clear it.
#[test]
fn force_respects_a_lock_of_the_user() {
    for force in [false, true] {
        let fx = world();
        let path = wt(&fx, "a").display().to_string();
        git(&fx.repo, &["worktree", "lock", "--reason", "mine", &path]);
        let mut args = vec!["down", "a"];
        if force {
            args.push("--force");
        }
        let out = berth(&fx, &args);
        assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
        let err = stderr(&out);
        assert!(
            err.contains(&format!("git worktree unlock {path}")),
            "{err}"
        );
        assert!(wt(&fx, "a").exists());
        git(&fx.repo, &["worktree", "unlock", &path]);
        let out = berth(&fx, &["down", "a"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
}

/// `a` with an initialised submodule at `mod`; teardown leaves a mark in the main checkout.
fn with_submodule() -> Fixture {
    let fx = Fixture::new();
    fx.config(
        &fx.repo,
        "",
        "[teardown]\nrun = \"touch $BERTH_ROOT/../torn\"",
    );
    let sub = fx.add_repo("sub");
    let sub = common::sh_path(&sub);
    let allow = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "add", "-q", &sub, "mod"];
    git(&fx.repo, &[&allow[..], &add[..]].concat());
    git(&fx.repo, &["commit", "-q", "-m", "submodule"]);
    up(&fx, "a");
    let init = ["submodule", "update", "-q", "--init"];
    git(&wt(&fx, "a"), &[&allow[..], &init[..]].concat());
    fx
}

#[test]
fn a_clean_submodule_does_not_stop_down_or_repair() {
    for (state, args) in [
        ("creating", &["up", "a"][..]),
        ("creating", &["doctor", "--fix"]),
        ("removing", &["doctor", "--fix"]),
        ("ready", &["down", "a"]),
    ] {
        let fx = with_submodule();
        interrupt(&fx, state);
        let out = berth(&fx, args);
        assert_eq!(out.status.code(), Some(0), "{args:?} {}", stderr(&out));
        assert!(!wt(&fx, "a").join("mod/.git").exists(), "{args:?}");
    }
}

/// The clone of a submodule goes with the worktree, so what only it has is work.
#[test]
fn work_in_a_submodule_is_kept() {
    let commit = &["commit", "-q", "--allow-empty", "-m", "x"][..];
    let cases: [(&str, &[&[&str]]); 5] = [
        // On a branch, with the recorded commit checked out again: git status is clean.
        (
            "on no remote branch",
            &[
                &["checkout", "-q", "-b", "side"],
                commit,
                &["checkout", "-q", "--detach", "origin/main"],
            ],
        ),
        (
            "on no remote branch",
            &[
                &["checkout", "-q", "--detach"],
                commit,
                &["tag", "only-a-tag"],
                &["checkout", "-q", "--detach", "origin/main"],
            ],
        ),
        ("bisect in progress", &[&["bisect", "start"]]),
        (
            "git status hides",
            &[&["update-index", "--skip-worktree", ".gitignore"]],
        ),
        ("uncommitted changes", &[]),
    ];
    for (n, (want, steps)) in cases.into_iter().enumerate() {
        let fx = with_submodule();
        let sub = wt(&fx, "a").join("mod");
        for step in steps {
            git(&sub, step);
        }
        if n >= 3 {
            write(&sub, ".gitignore", "changed\n");
        }
        interrupt(&fx, "creating");
        for args in [&["doctor", "--fix", "--json"][..], &["up", "a", "--json"]] {
            let out = berth(&fx, args);
            let v = json(&out);
            assert_eq!(out.status.code(), Some(1), "{want}: {v}");
            let reason = item(&v, "a").1;
            assert!(reason.contains(want), "{want}: {reason}");
            assert!(reason.contains("berth down --force a"), "{reason}");
            assert!(sub.join(".git").exists());
        }
        assert!(!fx.root.path().join("torn").exists(), "teardown ran first");
        // The advice works.
        let out = berth(&fx, &["down", "--force", "a"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
}

/// `with_submodule`, cloned with `init`, of an upstream with the tag `rel` on a commit no branch
/// has and with `main` one commit past the recorded one.
fn with_released_submodule(setup: &str, init: &[&str]) -> Fixture {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", &format!("[setup]\nrun = '''{setup}'''"));
    let sub = fx.add_repo("sub");
    let url = common::sh_path(&sub);
    // `--depth` needs a URL.
    let url = format!(
        "file://{}{url}",
        if url.starts_with('/') { "" } else { "/" }
    );
    let add = ["submodule", "add", "-q", &url, "mod"];
    git(&fx.repo, &[&ALLOW[..], &add[..]].concat());
    git(&fx.repo, &["commit", "-q", "-m", "submodule"]);
    let commit = ["commit", "-q", "--allow-empty", "-m"];
    git(&sub, &["checkout", "-q", "--detach"]);
    git(&sub, &[&commit[..], &["release"]].concat());
    git(&sub, &["tag", "-a", "-m", "rel", "rel"]);
    git(&sub, &["checkout", "-q", "main"]);
    git(&sub, &[&commit[..], &["later"]].concat());
    if !init.is_empty() {
        up(&fx, "a");
        git(&wt(&fx, "a"), &[&ALLOW[..], &UPDATE[..], init].concat());
    }
    fx
}

const ALLOW: [&str; 2] = ["-c", "protocol.file.allow=always"];
const UPDATE: [&str; 3] = ["submodule", "update", "-q"];

/// Commits that came from the remote are no work, also when none of its branches has them.
#[test]
fn an_untouched_submodule_is_no_work() {
    for init in [&["--init"][..], &["--init", "--depth", "1"]] {
        let fx = with_released_submodule("true", init);
        let sub = wt(&fx, "a").join("mod");
        let odd = git(&sub, &["rev-list", "--all", "--not", "--remotes"]);
        assert!(!odd.is_empty(), "{init:?}: the fixture shows nothing");
        let out = berth(&fx, &["down", "a"]);
        assert_eq!(out.status.code(), Some(0), "{init:?} {}", stderr(&out));
        assert!(!wt(&fx, "a").exists());
    }
}

/// The commit a submodule records for one nested in it came from the remote as well.
#[test]
fn an_untouched_nested_submodule_is_no_work() {
    let fx = with_released_submodule("true", &[]);
    let (sub, deep) = (fx.root.path().join("sub"), fx.add_repo("deep"));
    let url = git(
        &fx.repo,
        &["config", "-f", ".gitmodules", "submodule.mod.url"],
    );
    let url = url.trim().replace("/sub", "/deep");
    let add = ["submodule", "add", "-q", &url, "nested"];
    git(&sub, &[&ALLOW[..], &add[..]].concat());
    git(&sub, &["commit", "-q", "-m", "nested"]);
    git(&deep, &["commit", "-q", "--allow-empty", "-m", "later"]);
    let remote = ["submodule", "update", "-q", "--init", "--remote"];
    git(&fx.repo, &[&ALLOW[..], &remote[..]].concat());
    git(&fx.repo, &["commit", "-q", "-am", "bump"]);
    git(
        &sub,
        &["commit", "-q", "--allow-empty", "-m", "later still"],
    );
    up(&fx, "a");
    let init = ["--init", "--recursive", "--depth", "1"];
    git(
        &wt(&fx, "a"),
        &[&ALLOW[..], &UPDATE[..], &init[..]].concat(),
    );

    let nested = wt(&fx, "a").join("mod/nested");
    let odd = git(&nested, &["rev-list", "--all", "--not", "--remotes"]);
    assert!(!odd.is_empty(), "the fixture shows nothing");
    git(&nested, &["checkout", "-q", "-b", "side"]);
    git(&nested, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&nested, &["checkout", "-q", "--detach", "HEAD~1"]);
    let v = json(&berth(&fx, &["down", "a", "--json"]));
    assert!(item(&v, "a").1.contains("on no remote branch"), "{v}");
    git(&nested, &["branch", "-q", "-D", "side"]);
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

/// What tells commits of the remote from local ones never hides a local one.
#[test]
fn local_commits_beside_upstream_ones_are_kept() {
    let commit = &["commit", "-q", "--allow-empty", "-m", "x"][..];
    let back = &["checkout", "-q", "--detach", "HEAD@{1}"][..];
    let cases: [&[&[&str]]; 5] = [
        // Recorded in the task branch only.
        &[commit, &["-C", "..", "commit", "-q", "-am", "bump"]],
        &[commit, &["tag", "mine"], &["pack-refs", "--all"], back],
        &[commit, &["tag", "-f", "rel"], back],
        // Without a reflog nobody knows who made a tagged commit.
        &[
            &["config", "core.logAllRefUpdates", "false"],
            commit,
            &["tag", "mine"],
            &["reflog", "expire", "--expire=all", "--all"],
            &["pack-refs", "--all"],
            &["checkout", "-q", "--detach", "HEAD~1"],
        ],
        &[commit, &["update-ref", "refs/stash", "HEAD"], back],
    ];
    for (n, steps) in cases.into_iter().enumerate() {
        for init in [&["--init"][..], &["--init", "--depth", "1"]] {
            let fx = with_released_submodule("true", init);
            let sub = wt(&fx, "a").join("mod");
            for step in steps {
                git(&sub, step);
            }
            let out = berth(&fx, &["down", "a", "--json"]);
            let v = json(&out);
            assert_eq!(out.status.code(), Some(1), "case {n} {init:?}: {v}");
            assert!(item(&v, "a").1.contains("on no remote branch"), "{v}");
            assert!(sub.join(".git").exists());
        }
    }
}

/// A tag made without HEAD ever being there: the reflog does not know its commit.
#[test]
fn a_tag_the_clone_did_not_bring_is_kept() {
    let fx = with_released_submodule("true", &["--init"]);
    let sub = wt(&fx, "a").join("mod");
    let tree = ["commit-tree", "-p", "HEAD", "-m", "x", "HEAD^{tree}"];
    let sha = git(&sub, &tree);
    git(&sub, &["tag", "mine", sha.trim()]);
    let v = json(&berth(&fx, &["down", "a", "--json"]));
    let reason = item(&v, "a").1;
    assert!(reason.contains(&sha[..12]), "{reason}");
}

/// The rollback of a failed `up` deletes the clones too: setup's own go, commits stay.
#[test]
fn rollback_keeps_commits_in_a_submodule() {
    let init = "git -c protocol.file.allow=always submodule update -q --init";
    let side = "git -C mod checkout -q -b side && git -C mod commit -q --allow-empty -m x \
                && git -C mod checkout -q --detach HEAD~1";
    for (setup, kept) in [
        (format!("{init} --depth 1; touch mod/built; exit 1"), false),
        (format!("{init}; {side}; exit 1"), true),
        (
            format!("{init}; {side}; git submodule deinit -q mod; exit 1"),
            true,
        ),
    ] {
        let fx = with_released_submodule(&setup, &[]);
        let out = berth(&fx, &["up", "a"]);
        let err = stderr(&out);
        assert_eq!(out.status.code(), Some(3), "{err}");
        if kept {
            assert_kept_as_failed(&fx, &err, "on no remote branch");
        } else {
            assert!(!wt(&fx, "a").exists(), "{setup}: {err}");
        }
    }
}

/// `git submodule deinit` keeps the clone; files in a submodule nobody initialised are invisible.
#[test]
fn work_beside_a_submodule_checkout_is_kept() {
    let fx = with_submodule();
    let sub = wt(&fx, "a").join("mod");
    git(&sub, &["checkout", "-q", "-b", "side"]);
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&sub, &["checkout", "-q", "--detach", "origin/main"]);
    git(&wt(&fx, "a"), &["submodule", "deinit", "-q", "mod"]);
    let v = json(&berth(&fx, &["down", "a", "--json"]));
    assert!(item(&v, "a").1.contains("on no remote branch"), "{v}");

    write(&sub, "loose.txt", "unsaved");
    let v = json(&berth(&fx, &["down", "a", "--json"]));
    assert!(item(&v, "a").1.contains("submodule mod"), "{v}");
    assert!(sub.join("loose.txt").exists());
}

/// The whole worktree root is away: more likely an unmounted disk than a deleted task.
#[test]
fn repair_keeps_tasks_whose_root_is_missing() {
    for state in ["ready", "creating", "removing"] {
        let fx = world();
        interrupt(&fx, state);
        let root = fx.root.path().join("repo.berth");
        let away = fx.root.path().join("unmounted");
        fs::rename(&root, &away).unwrap();
        let out = berth(&fx, &["doctor", "--fix", "--json"]);
        let v = json(&out);
        assert_eq!(out.status.code(), Some(1), "{v}");
        let (action, reason) = item(&v, "a");
        assert_eq!(action, "drift", "{v}");
        assert!(
            reason.contains(&wt(&fx, "a").parent().unwrap().display().to_string())
                && reason.contains("berth down a"),
            "{reason}"
        );
        fs::rename(&away, &root).unwrap();
        git(&wt(&fx, "a"), &["status"]);
        // Really gone: the user says so with a plain `down`.
        fs::remove_dir_all(&root).unwrap();
        let out = berth(&fx, &["down", "a"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
}

/// A kill before `git worktree add` made anything: no root, and nothing git knows about.
#[test]
fn an_up_killed_before_its_worktree_heals() {
    let fx = world();
    let path = wt(&fx, "a").display().to_string();
    git(&fx.repo, &["worktree", "remove", &path]);
    fs::remove_dir(fx.root.path().join("repo.berth")).unwrap();
    interrupt(&fx, "creating");
    up(&fx, "a");
    assert!(wt(&fx, "a").exists());
}

/// Removing one task must not make the others look unmounted.
#[test]
fn down_keeps_the_root_while_other_tasks_have_entries() {
    let fx = world();
    up(&fx, "b");
    fs::remove_dir_all(wt(&fx, "b")).unwrap();
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let out = berth(&fx, &["doctor", "--fix", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(item(&json(&out), "b").0, "remove");
    assert!(!fx.root.path().join("repo.berth").exists());
}
