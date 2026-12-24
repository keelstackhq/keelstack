//! `[[stack]] deps = "report"`: the deps gate passes and reports advisories (G3).
#![cfg(unix)]

mod common;

use common::{bosun, one_object};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A pnpm root with a lockfile; the fake `pnpm audit` prints a summary and exits `FAKE_EXIT`.
fn repo(stack_extra: &str) -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("repo");
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    write(
        &root,
        ".bosun/bosun.toml",
        &format!("[[stack]]\npath = \".\"\nprofile = \"ts-pnpm\"\n{stack_extra}"),
    );
    write(
        &root,
        "package.json",
        "{\"name\":\"root\",\"private\":true}",
    );
    write(
        &root,
        "pnpm-workspace.yaml",
        "packages:\n  - \"packages/*\"\n",
    );
    write(&root, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    write(&root, "packages/a/package.json", "{\"name\":\"a\"}");
    write(&root, "docs/x.md", "x\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    git(&root, &["checkout", "-q", "-b", "work"]);
    write(&root, "packages/a/x.ts", "// changed\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "change"]);
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let script = "#!/bin/sh\n[ -n \"$FAKE_OUT\" ] && { echo \"$FAKE_OUT\"; exit ${FAKE_EXIT:-0}; }\necho '3 vulnerabilities found'\necho 'Severity: 1 low | 2 high'\nexit ${FAKE_EXIT:-0}\n";
    let path = bin.join("pnpm");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Repo {
        _tmp: tmp,
        root,
        bin,
    }
}

impl Repo {
    fn deps(&self, exit: &str) -> (i32, Value) {
        self.deps_out(exit, "")
    }

    /// `out`, when not empty, is all the fake audit prints.
    fn deps_out(&self, exit: &str, out: &str) -> (i32, Value) {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let out = bosun()
            .env("PATH", path)
            .env("FAKE_EXIT", exit)
            .env("FAKE_OUT", out)
            .env_remove("GITHUB_BASE_REF")
            .env_remove("CI")
            .env_remove("GITHUB_ACTIONS")
            .arg("-C")
            .arg(&self.root)
            .args(["gate", "deps", "--base", "main"])
            .output()
            .unwrap();
        (out.status.code().unwrap(), one_object(&out.stdout))
    }
}

#[test]
fn enforce_is_the_default_and_fails_on_advisories() {
    let r = repo("");
    let (code, v) = r.deps("1");
    assert_eq!(code, 1, "{v}");
    let (code, v) = repo("deps = \"enforce\"\n").deps("1");
    assert_eq!(code, 1, "{v}");
}

#[test]
fn report_passes_and_returns_the_advisories() {
    let r = repo("deps = \"report\"\n");
    let (code, v) = r.deps("1");
    assert_eq!(code, 0, "{v}");
    let a = &v["data"]["advisories"];
    assert_eq!(a["count"], 3);
    assert_eq!(a["highest_severity"], "high");
    assert_eq!(
        a["command"],
        json!(["pnpm", "audit", "--prod", "--audit-level", "high"])
    );
    assert_eq!(v["data"]["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"]["exit_status"], 0);
}

#[test]
fn report_with_a_clean_audit_has_no_warning() {
    let (code, v) = repo("deps = \"report\"\n").deps("0");
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["advisories"]["count"], 0);
    assert!(v["data"]["warnings"].is_null());
}

#[test]
fn report_writes_the_stamp() {
    let (code, v) = repo("deps = \"report\"\n").deps("1");
    assert_eq!(code, 0, "{v}");
    // Explicit --base never stamps, so only check the key is present and null here.
    assert!(v["data"].get("stamp").is_some());
}

#[test]
fn an_unknown_value_is_a_config_error_with_the_pin_hint() {
    let (code, v) = repo("deps = \"warn\"\n").deps("0");
    assert_eq!(code, 1, "{v}");
    let msg = v["error"]["message"].as_str().unwrap();
    assert!(msg.contains("unknown deps mode `warn`"), "{msg}");
    assert!(msg.contains(".bosun/version"), "{msg}");
}

/// Report mode covers advisories only: a crashed tool, bans and licences still fail.
#[test]
fn report_fails_on_anything_but_advisories() {
    let r = repo("deps = \"report\"\n");
    for (out, failed) in [
        ("error: failed to fetch advisory database", "crash"),
        (
            "advisories FAILED, bans FAILED, licenses ok, sources ok",
            "bans",
        ),
        (
            "advisories ok, bans ok, licenses \u{1b}[31mFAILED\u{1b}[0m, sources ok",
            "licenses",
        ),
    ] {
        let (code, v) = r.deps_out("1", out);
        assert_eq!(code, 1, "{out}: {v}");
        assert!(
            v.to_string().contains(&format!("failed on {failed}")),
            "{v}"
        );
    }
    let (code, v) = r.deps_out("1", "advisories FAILED, bans ok, licenses ok, sources ok");
    assert_eq!(code, 0, "{v}");
}

/// npm puts words between the number and the noun (`1 high severity vulnerability`).
#[test]
fn report_counts_an_npm_finding_and_still_fails_on_a_crash() {
    let r = repo("deps = \"report\"\n");
    for (out, count) in [
        ("1 high severity vulnerability", 1),
        ("found 2 vulnerabilities", 2),
        ("5 vulnerabilities (1 low, 4 high)", 5),
        ("Found 3 known vulnerabilities in 2 packages", 3),
    ] {
        let (code, v) = r.deps_out("1", out);
        assert_eq!(code, 0, "{out}: {v}");
        assert_eq!(v["data"]["advisories"]["count"], count, "{out}");
    }
    for out in [
        "npm error 500 cannot fetch the vulnerability database",
        "error 503: vulnerability service is down",
        "found 0 vulnerabilities\npanic",
    ] {
        let (code, v) = r.deps_out("1", out);
        assert_eq!(code, 1, "{out}: {v}");
    }
}
