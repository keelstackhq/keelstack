//! `bosun gate --set a,b,c` runs the gates in order, stops at the first failure and skips a gate
//! whose stamp is valid for the working tree (not in CI, not with `--base` or `--all`).
//! Unix only: the fake `cargo` is a shell script.
#![cfg(unix)]

mod common;

use common::{bosun, one_object};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    log: PathBuf,
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A one-package workspace on branch `work` (base `main`, also `origin/main`) with a changed
/// source file, plus a fake `cargo` (and `cargo-fmt`, `cargo-deny`) that logs its argv.
fn repo() -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("repo");
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    write(&root, "Cargo.toml", "[workspace]\nmembers = [\"a\"]\n");
    write(&root, "a/Cargo.toml", "[package]\nname = \"a\"\n");
    write(&root, "a/src/lib.rs", "");
    write(
        &root,
        "tests/t.rs",
        "#[test]\nfn t() {\n    assert!(true);\n}\n",
    );
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&root, &["checkout", "-q", "-b", "work"]);
    write(&root, "a/src/lib.rs", "// changed\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "change"]);
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let log = tmp.path().join("cargo.log");
    // `FAKE_FAIL` names a subcommand (fmt, clippy, test) that exits 7.
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> {log}\n\
         if [ \"$1\" = metadata ]; then\n\
         printf '{{\"packages\":[{{\"name\":\"a\",\"manifest_path\":\"{root}/a/Cargo.toml\",\"targets\":[{{\"kind\":[\"lib\"]}}]}}]}}'\n\
         exit 0\nfi\n\
         [ \"$1\" = \"$FAKE_FAIL\" ] && exit 7\nexit 0\n",
        log = log.display(),
        root = root.display()
    );
    let put = |name: &str, text: &str| {
        let path = bin.join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    put("cargo", &script);
    for (name, sub) in [("cargo-fmt", "fmt"), ("cargo-deny", "deny")] {
        put(
            name,
            &script.replacen('\n', &format!("\nset -- {sub} \"$@\"\n"), 1),
        );
    }
    Repo {
        _tmp: tmp,
        root,
        bin,
        log,
    }
}

impl Repo {
    fn bosun(&self, env: &[(&str, &str)], args: &[&str]) -> (i32, Value) {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = bosun();
        cmd.env("PATH", path).env_remove("GITHUB_BASE_REF");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd
            .arg("-C")
            .arg(&self.root)
            .arg("gate")
            .args(args)
            .output()
            .unwrap();
        (out.status.code().unwrap(), one_object(&out.stdout))
    }

    fn run(&self, set: &str, env: &[(&str, &str)], extra: &[&str]) -> (i32, Value) {
        let mut args = vec!["--set", set];
        args.extend_from_slice(extra);
        self.bosun(env, &args)
    }

    /// Logged cargo calls other than `metadata`.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with("metadata"))
            .map(String::from)
            .collect()
    }

    fn tree(&self) -> String {
        git(&self.root, &["write-tree"])
    }
}

/// `(gate, pass, skipped)` of each `data.gates` entry.
fn entries(v: &Value) -> Vec<(String, bool, bool)> {
    v["data"]["gates"]
        .as_array()
        .unwrap_or_else(|| panic!("no data.gates: {v}"))
        .iter()
        .map(|g| {
            assert!(g["seconds"].is_number(), "{g}");
            (
                g["gate"].as_str().unwrap().to_string(),
                g["pass"].as_bool().unwrap(),
                g["skipped"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn gate_names(v: &Value) -> Vec<String> {
    entries(v).into_iter().map(|e| e.0).collect()
}

fn skips(v: &Value) -> Vec<bool> {
    entries(v).iter().map(|e| e.2).collect()
}

#[test]
fn a_set_runs_each_gate_in_order() {
    let r = repo();
    let (code, v) = r.run("fmt,lint,test", &[], &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(gate_names(&v), ["fmt", "lint", "test"]);
    assert!(entries(&v).iter().all(|e| e.1 && !e.2), "{v}");
    let calls = r.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[0].starts_with("fmt"), "{calls:?}");
    assert!(calls[1].starts_with("clippy"), "{calls:?}");
    assert!(calls[2].starts_with("test"), "{calls:?}");
}

#[test]
fn a_second_run_on_the_same_tree_skips_by_stamp() {
    let r = repo();
    assert_eq!(r.run("fmt,lint,test", &[], &[]).0, 0);
    let before = r.calls().len();
    let (code, v) = r.run("fmt,lint,test", &[], &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(skips(&v), vec![true; 3], "{v}");
    assert!(entries(&v).iter().all(|e| e.1));
    assert_eq!(r.calls().len(), before, "no gate ran again");
}

#[test]
fn a_tree_change_invalidates_the_stamps() {
    let r = repo();
    assert_eq!(r.run("fmt,lint,test", &[], &[]).0, 0);
    write(&r.root, "a/src/lib.rs", "// changed again\n");
    let (code, v) = r.run("fmt,lint,test", &[], &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(skips(&v), vec![false; 3], "{v}");
    assert_eq!(r.calls().len(), 6);
}

#[test]
fn ci_base_and_all_never_skip() {
    let r = repo();
    assert_eq!(r.run("fmt,lint,test", &[], &[]).0, 0);
    let mut runs = 3;
    type Case<'a> = (Vec<(&'a str, &'a str)>, Vec<&'a str>);
    let cases: [Case; 3] = [
        (vec![("CI", "true")], vec![]),
        (vec![], vec!["--base", "main"]),
        (vec![], vec!["--all"]),
    ];
    for (env, extra) in cases {
        let (code, v) = r.run("fmt,lint,test", &env, &extra);
        assert_eq!(code, 0, "{env:?} {extra:?}: {v}");
        assert_eq!(skips(&v), vec![false; 3], "{env:?} {extra:?}: {v}");
        runs += 3;
        assert_eq!(r.calls().len(), runs, "{env:?} {extra:?}");
    }
}

#[test]
fn the_log_lives_in_the_git_dir_and_leaves_the_tree_alone() {
    let r = repo();
    let before = r.tree();
    let (code, v) = r.run("fmt,lint", &[], &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(r.tree(), before);
    assert_eq!(git(&r.root, &["status", "--porcelain"]), "");
    let common = git(
        &r.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let log = PathBuf::from(v["data"]["log"].as_str().expect("data.log"));
    assert!(log.starts_with(&common), "{log:?} not under {common}");
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("fmt") && text.contains("lint"), "{text}");
}

#[test]
fn the_first_failure_stops_the_set_with_its_exit_code() {
    let r = repo();
    let (code, v) = r.run("fmt,lint,test", &[("FAKE_FAIL", "clippy")], &[]);
    assert_ne!(code, 0, "{v}");
    assert_eq!(r.calls().len(), 2, "test never ran: {:?}", r.calls());
    // The same exit code as the failing gate run alone.
    let alone = repo().bosun(&[("FAKE_FAIL", "clippy")], &["lint"]);
    assert_eq!(code, alone.0);
    assert_eq!(v["error"]["message"], alone.1["error"]["message"]);
}

#[test]
fn ready_expands_to_the_ready_gates() {
    let r = repo();
    let (code, v) = r.run("ready", &[], &[]);
    assert_eq!(code, 0, "{v}");
    // READY_GATES in run order, limited to the gates the stack's profile has (no `types` for rust).
    assert_eq!(
        gate_names(&v),
        [
            "test-integrity",
            "ci-minutes",
            "fmt",
            "lint",
            "test",
            "deps"
        ]
    );
}
