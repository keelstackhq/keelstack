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
