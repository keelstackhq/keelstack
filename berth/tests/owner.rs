//! Who owns a `creating` or `removing` entry, and what others may do to it.

mod common;

use common::{Fixture, write};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Output;

fn wt(fx: &Fixture, task: &str) -> PathBuf {
    berth::sys::canonicalize(fx.root.path())
        .unwrap()
        .join("repo.berth")
        .join(task)
}

fn berth(fx: &Fixture, args: &[&str]) -> Output {
    fx.berth().args(args).output().expect("run berth")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn manifest(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(fx.repo.join(".agents/worktrees.json")).unwrap()).unwrap()
}

/// Give the only entry to this live test process; `started` as given, or absent.
fn own(fx: &Fixture, state: &str, started: Option<&str>) {
    let mut m = manifest(fx);
    let e = &mut m["worktrees"][0];
    e["state"] = state.into();
    e["owner"] = serde_json::json!({
        "pid": std::process::id(), "host": berth::sys::hostname()
    });
    if let Some(s) = started {
        e["owner"]["started"] = s.into();
    }
    let path = fx.repo.join(".agents/worktrees.json");
    fs::write(path, serde_json::to_vec_pretty(&m).unwrap()).unwrap();
}

fn world(rest: &str) -> Fixture {
    let fx = Fixture::new();
    fx.config(&fx.repo, "", rest);
    let out = berth(&fx, &["up", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    fx
}

// Unix-only: Windows has no cheap start time, there the pid alone decides
#[cfg(unix)]
#[test]
fn a_reused_pid_is_not_alive() {
    let fx = world("");
    assert!(manifest(&fx)["worktrees"][0]["owner"]["started"].is_string());
    own(&fx, "creating", Some("another process"));
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn the_same_process_or_an_old_manifest_is_alive() {
    let me = berth::sys::process_started(std::process::id());
    for started in [me.as_deref(), None] {
        let fx = world("");
        own(&fx, "creating", started);
        let out = berth(&fx, &["down", "a", "--force"]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(wt(&fx, "a").exists());
    }
}

#[test]
fn a_live_down_is_not_raced() {
    let fx = world("");
    own(&fx, "removing", None);
    for args in [
        &["down", "a", "--json"][..],
        &["down", "a", "--force", "--json"],
    ] {
        let out = berth(&fx, args);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let reason = v["items"][0]["reason"].as_str().unwrap();
        assert!(reason.contains("being removed by pid"), "{reason}");
        assert!(wt(&fx, "a").exists());
    }
}

/// The entry changes hands while the teardown hook runs without the lock.
#[test]
fn down_stops_when_it_lost_the_entry() {
    let fx = Fixture::new();
    let m = common::sh_path(&fx.repo.join(".agents/worktrees.json"));
    let hook = format!(
        "[teardown]\nrun = '''sed 's/\"pid\": [0-9]*/\"pid\": 1/' '{m}' > '{m}.new' && mv '{m}.new' '{m}' '''"
    );
    fx.config(&fx.repo, "", &hook);
    let out = berth(&fx, &["up", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    write(&wt(&fx, "a"), "work.txt", "of the new owner");
    let out = berth(&fx, &["down", "a", "--force", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(wt(&fx, "a").join("work.txt").exists());
    assert_eq!(manifest(&fx)["worktrees"][0]["owner"]["pid"], 1);
}

/// Hand the only entry to a process of another host.
fn abroad(fx: &Fixture, state: &str) {
    own(fx, state, None);
    let mut m = manifest(fx);
    m["worktrees"][0]["owner"]["host"] = "elsewhere.invalid".into();
    let path = fx.repo.join(".agents/worktrees.json");
    fs::write(path, serde_json::to_vec_pretty(&m).unwrap()).unwrap();
}

/// A `down` that died on another host: plain `down` finishes it, after its own work checks.
#[test]
fn down_takes_over_a_removing_task_of_another_host() {
    let fx = world("");
    abroad(&fx, "removing");
    write(&wt(&fx, "a"), "work.txt", "unsaved");
    let out = berth(&fx, &["down", "a", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let v = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(v.contains("uncommitted changes"), "{v}");
    assert!(wt(&fx, "a").join("work.txt").exists());
    fs::remove_file(wt(&fx, "a").join("work.txt")).unwrap();
    let out = berth(&fx, &["down", "a"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!wt(&fx, "a").exists());
}

/// `--force` skips the work check, so whoever names it says what it would discard.
#[test]
fn advice_to_force_a_task_of_another_host_names_the_work() {
    let fx = world("");
    abroad(&fx, "creating");
    for (work, want) in [(false, "no work at risk"), (true, "uncommitted changes")] {
        if work {
            write(&wt(&fx, "a"), "work.txt", "unsaved");
        }
        for args in [
            &["down", "a", "--json"][..],
            &["doctor", "--json"],
            &["doctor", "--fix", "--json"],
        ] {
            let out = berth(&fx, args);
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            let advice: Vec<&str> = v["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|i| i["reason"].as_str())
                .filter(|r| r.contains("--force"))
                .collect();
            assert!(!advice.is_empty(), "{args:?}: {v}");
            assert!(advice.iter().all(|r| r.contains(want)), "{args:?}: {v}");
        }
    }
    // A dead `down` needs no --force at all.
    abroad(&fx, "removing");
    let out = berth(&fx, &["doctor", "--fix", "--json"]);
    let v = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        v.contains("cannot verify") && v.contains("run berth down a"),
        "{v}"
    );
    assert!(!v.contains("--force"), "{v}");
}
