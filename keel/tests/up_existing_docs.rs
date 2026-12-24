//! `keel up` on a repo that already has README.md, AGENTS.md and a docs/ folder (committed, with a
//! remote), against the REAL `splice` built from this workspace and a local template shaped like
//! hull's base (README/AGENTS/docs index are `seed`, `docs/agents/guard.md` is `owned`). `gh`,
//! `node`, `bosun`, `hoist` and the rest are stubs. The user's files must survive, the template's
//! new files must land on the work branch, and nothing but the render's own paths is committed.

mod common;

use assert_cmd::Command;
use serde_json::Value;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const STUB: &str = r#"#!/bin/sh
name=$(basename "$0")
echo "$name $*" >> "$KEEL_LOG/calls.log"
case "$name $*" in
  "gh secret set"*) cat >> "$KEEL_LOG/stdin.log"; : > "$KEEL_LOG/secret_set"; exit 0;;
esac
env() { printf '{"version":1,"command":"x","ok":true,"exit_code":0,"data":%s,"error":null,"next":[]}\n' "$1"; }
case "$name $*" in
  "node --version") echo v24.1.0;;
  "gh auth status"*) ;;
  "gh api user --jq .login") echo octo;;
  "gh api user/installations --paginate"*)
    echo '{"id":1,"app_slug":"claude","repository_selection":"all"}'
    [ "$KEEL_SCENARIO" = fresh ] || echo '{"id":2,"app_slug":"renovate","repository_selection":"all"}';;
  "gh api repos/owner/name/environments/production/secrets/"*)
    [ "$KEEL_SCENARIO" = done ] || [ -f "$KEEL_LOG/fly_setup" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; };;
  "gh api repos/owner/name/environments/"*)
    [ "$KEEL_SCENARIO" = deploy ] && exit 0;
    [ "$KEEL_SCENARIO" = done ] || [ -f "$KEEL_LOG/secret_set" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; };;
  "gh api repos/owner/name")
    if [ "$KEEL_SCENARIO" = freeprivate ]; then
      echo '{"default_branch":"main","full_name":"owner/name","private":true,"owner":{"login":"owner","type":"Organization"},"permissions":{"admin":true}}'
    else echo '{"default_branch":"main","full_name":"owner/name"}'; fi;;
  "gh api orgs/owner") echo '{"plan":{"name":"free"}}';;
  "bosun --json enforcement"*)
    if [ -f "$KEEL_LOG/enforcement_local" ] || echo "$*" | grep -q -- "--set local"; then
      : > "$KEEL_LOG/enforcement_local"
      env '{"enforcement":"local","changed":true,"file":".bosun/bosun.toml"}'
    else env '{"enforcement":"github","changed":false,"file":".bosun/bosun.toml"}'; fi;;
  "gh api repos/owner/name/pulls?"*)
    st=open; ma=null; { [ "$KEEL_SCENARIO" = done ] || [ -f "$KEEL_LOG/merged" ]; } && { st=closed; ma='"2026-01-01T00:00:00Z"'; }
    echo '[{"number":7,"html_url":"https://github.com/owner/name/pull/7","state":"'$st'","merged_at":'$ma',"head":{"sha":"abc123"},"merge_commit_sha":"c0ffee1"}]';;
  "bosun --version") echo "bosun 0.28.0";;
  "bosun --json init"*) env '{"labels":[]}';;
  "bosun --json plan import"*) env '{"epics":[],"tasks":[]}';;
  "bosun --json setup-snippet") env '{"script":"echo SNIPPET"}';;
  "bosun --json doctor"*)
    if [ "$KEEL_SCENARIO" = offline ]; then
      printf '{"ok":false,"exit_code":5,"data":{"offline":true,"missing":0},"error":null}\n'; exit 5
    fi
    env '{"items":[],"missing":0}';;
  "fly auth whoami"*) echo '{"email":"a@b.c"}';;
  "fly status"*|"fly certs list"*)
    [ "$KEEL_SCENARIO" = done ] || [ -f "$KEEL_LOG/fly_setup" ] || { echo "Error: app not found" >&2; exit 1; }
    echo '[{"Hostname":"app.example.com"}]';;
  "fly ips list"*) echo '[{"Address":"1.2.3.4","Type":"v4"},{"Address":"2a09::1","Type":"v6"}]';;
  "gh run list"*) echo '[{"status":"completed","conclusion":"success","url":"https://github.com/owner/name/actions/runs/1","headSha":"c0ffee1"}]';;
  curl*) printf 200;;
  "hoist --version") echo "hoist 0.28.0";;
  "hoist --json system check"*)
    if [ "$KEEL_SCENARIO" = oldhoist ]; then
      echo "error: unrecognized subcommand 'system'" >&2; exit 3
    fi
    echo '{"ok":true,"exit_code":0,"items":[],"human_steps":[]}';;
  "hoist --json check --area cloudflare"*) echo '{"ok":true,"exit_code":0,"items":[{"kind":"dns_record","key":"k","action":"ok"},{"kind":"r2_bucket","key":"b","action":"ok"},{"kind":"r2_lifecycle","key":"l","action":"ok"},{"kind":"r2_token","key":"t","action":"ok"}],"human_steps":[]}';;
  "hoist --json "*) echo '{"ok":true,"exit_code":0,"items":[],"human_steps":[]}';;
  "berth --version") echo "berth 0.2.1";;
esac
exit 0
"#;

const TOOLS: [&str; 7] = ["gh", "node", "npm", "bosun", "hoist", "berth", "curl"];

fn splice_bin() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args([
            "build",
            "-p",
            "keel-splice",
            "--locked",
            "--message-format=json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo build -p keel-splice");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-artifact" && v["target"]["name"] == "splice")
        .filter_map(|v| v["executable"].as_str().map(PathBuf::from))
        .next_back()
        .expect("the splice executable")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

const USER_README: &str = "# my project\n\nhand written\n";
const USER_AGENTS: &str = "# AGENTS\n\nour own rules\n";
const USER_INDEX: &str = "# docs index\n\nour own index\n";
const USER_GUIDE: &str = "# guide\n\nnot in the template\n";

/// A template with seed README/AGENTS/docs index and an owned guard doc, tagged v1.0.0.
fn template(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    write(
        dir,
        "splice.toml",
        "format = 1\nname = \"t\"\nmin_splice = \"0.2.0\"\nbase = \"base\"\n",
    );
    write(
        dir,
        "pieces/base/piece.toml",
        "id = \"base\"\ndescription = \"b\"\nmultiple = false\n\n[files]\nowned = [\"docs/agents/guard.md\"]\nseed = [\"README.md\", \"AGENTS.md\", \"docs/agents/index.md\"]\n",
    );
    for (p, t) in [
        ("README.md", "# template readme\n"),
        ("AGENTS.md", "# template agents\n"),
        ("docs/agents/index.md", "# template index\n"),
        ("docs/agents/guard.md", "# guard\n"),
    ] {
        write(dir, &format!("pieces/base/files/{p}"), t);
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "one"]);
    git(dir, &["tag", "v1.0.0"]);
}

struct Env {
    root: tempfile::TempDir,
    stubs: PathBuf,
    repo: PathBuf,
    tpl: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = tempfile::tempdir().unwrap();
        let mk = |n: &str| {
            let d = root.path().join(n);
            std::fs::create_dir(&d).unwrap();
            d
        };
        let (stubs, _log, repo, tpl, remote) = (
            mk("stubs"),
            mk("log"),
            mk("repo"),
            mk("tpl"),
            mk("remote.git"),
        );
        let script = stubs.join("stub.sh");
        std::fs::write(&script, STUB).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        for t in TOOLS {
            symlink(&script, stubs.join(t)).unwrap();
        }
        symlink(splice_bin(), stubs.join("splice")).unwrap();
        std::fs::write(root.path().join("pins.toml"), "[pins]\n").unwrap();
        template(&tpl);
        git(&remote, &["init", "-q", "--bare", "-b", "main"]);
        git(&repo, &["init", "-q", "-b", "main"]);
        git(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        write(&repo, "README.md", USER_README);
        write(&repo, "AGENTS.md", USER_AGENTS);
        write(&repo, "docs/agents/index.md", USER_INDEX);
        write(&repo, "docs/guide.md", USER_GUIDE);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        git(&repo, &["push", "-q", "-u", "origin", "main"]);
        // keel reads the repo from `origin`; pushes still go to the bare remote.
        git(
            &repo,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/owner/name.git",
            ],
        );
        git(
            &repo,
            &[
                "remote",
                "set-url",
                "--push",
                "origin",
                remote.to_str().unwrap(),
            ],
        );
        Env {
            root,
            stubs,
            repo,
            tpl,
        }
    }

    fn up(&self) -> (i32, Value, String) {
        let o = Command::cargo_bin("keel")
            .unwrap()
            .env_clear()
            .env("PATH", common::hermetic_path(&self.stubs))
            .env("HOME", self.root.path().join("home"))
            .env("TMPDIR", self.root.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("KEEL_LOG", self.root.path().join("log"))
            .env("KEEL_SCENARIO", "ok")
            .env("KEEL_PINS", self.root.path().join("pins.toml"))
            .env("KEEL_POLL_SECS", "1")
            .arg("-C")
            .arg(&self.repo)
            .args(["--json", "up", "--repo", "owner/name", "--template"])
            .arg(&self.tpl)
            .args(["--template-ref", "v1.0.0", "--wait=0"])
            .output()
            .unwrap();
        let out = String::from_utf8(o.stdout).unwrap();
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        let v = serde_json::from_str(out.trim())
            .unwrap_or_else(|e| panic!("one JSON object: {e}: {out}\n{err}"));
        (o.status.code().unwrap(), v, err)
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.repo.join(rel)).unwrap()
    }
}

#[test]
fn up_keeps_existing_readme_agents_and_docs_and_commits_only_the_render() {
    let env = Env::new();
    let (code, v, err) = env.up();
    // The render step finishes; later steps (governance needs a real bosun) are out of scope.
    let _ = (code, &err);
    let render = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "render")
        .unwrap_or_else(|| panic!("no render step: {v}"));
    assert_eq!(render["action"], "done", "{v}\n{err}");

    // The user's files are untouched (seed class), including the docs the template never names.
    assert_eq!(env.read("README.md"), USER_README);
    assert_eq!(env.read("AGENTS.md"), USER_AGENTS);
    assert_eq!(env.read("docs/agents/index.md"), USER_INDEX);
    assert_eq!(env.read("docs/guide.md"), USER_GUIDE);
    // The template's new file landed, and everything is committed on the work branch.
    assert_eq!(env.read("docs/agents/guard.md"), "# guard\n");
    assert!(env.repo.join(".splice/lock.toml").is_file());
    assert_eq!(
        git(&env.repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "keel/bootstrap"
    );
    let tracked = git(&env.repo, &["ls-files"]);
    for f in [
        "docs/agents/guard.md",
        ".splice/lock.toml",
        "docs/guide.md",
        "README.md",
    ] {
        assert!(
            tracked.lines().any(|l| l == f),
            "{f} not tracked: {tracked}"
        );
    }
    // Nothing the user wrote was committed over: the render commit does not touch their files.
    let changed = git(&env.repo, &["diff", "--name-only", "main", "HEAD"]);
    for f in [
        "README.md",
        "AGENTS.md",
        "docs/agents/index.md",
        "docs/guide.md",
    ] {
        assert!(
            !changed.lines().any(|l| l == f),
            "{f} changed on the branch: {changed}"
        );
    }
    assert!(
        git(&env.repo, &["status", "--porcelain"])
            .lines()
            .all(|l| l.contains(".keel")),
        "dirty tree"
    );
}
