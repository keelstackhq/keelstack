//! Unix only: the fake `pnpm` is a shell script and PATH uses `:` (CI only compile-checks tests for Windows).
#![cfg(unix)]

//! A channel's `[[post]]` commands run in the channel's `only` root and are skipped, never
//! failed, when the manifest they need is missing there (UC-S2-1). Offline fixtures.

mod common;

use common::*;
use std::path::Path;
use tempfile::TempDir;

const DATE: &str = "2026-01-01T00:00:00+00:00";

/// A git repo with `channel/` holding one base piece `p` whose file is `x<n>` and whose post
/// command is `run` (when add + update); tagged v1.0.0 and, with `v2`, v2.0.0 (new file).
fn channel_with_post(run: &str, v2: bool) -> TempDir {
    channel_with_post_at(run, v2, "apps/site/rig.txt")
}

fn channel_with_post_at(run: &str, v2: bool, rig: &str) -> TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), DATE, &["init", "-q", "-b", "main"]);
    let versions: &[(&str, &str)] = if v2 {
        &[("one", "v1.0.0"), ("two", "v2.0.0")]
    } else {
        &[("one", "v1.0.0")]
    };
    for (i, (content, tag)) in versions.iter().enumerate() {
        let tpl = inline_template(&[(
            "p",
            &format!(
                "id = \"p\"\ndescription = \"p\"\n\n[files]\nowned = [\"{rig}\"]\n\n\
                 [[post]]\nrun = \"{run}\"\nwhen = [\"add\", \"update\"]\n"
            ),
            &[(rig, content)],
        )]);
        let sub = repo.path().join("channel");
        if sub.exists() {
            std::fs::remove_dir_all(&sub).unwrap();
        }
        copy(tpl.path(), &sub);
        stage_all(repo.path(), DATE);
        git(repo.path(), DATE, &["commit", "-q", "-m", &format!("v{i}")]);
        git(repo.path(), DATE, &["tag", tag]);
    }
    repo
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// A directory holding a fake `pnpm` (first on PATH): it touches `ran.txt` where it runs, when
/// `package.json` is there.
fn fake_pnpm() -> &'static Path {
    static D: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    D.get_or_init(|| {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("pnpm");
        std::fs::write(&p, "#!/bin/sh\ntest -f package.json && touch ran.txt\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        d
    })
    .path()
}

fn run(repo: &Path, cache: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    let path = format!(
        "{}:{}",
        fake_pnpm().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    splice_cmd()
        .env("PATH", path)
        .env("SPLICE_CACHE_DIR", cache)
        .arg("-C")
        .arg(repo)
        .args(["--yes", "--json"])
        .args(args)
        .assert()
}

fn stderr(a: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&a.get_output().stderr).into_owned()
}

fn add_channel(repo: &Path, cache: &Path, src: &Path, only: &str) {
    let spec = format!("{}//channel", src.display());
    let a = run(
        repo,
        cache,
        &["channel", "add", &spec, "--ref", "v1.0.0", "--only", only],
    );
    a.success();
    commit_all(repo);
}

#[test]
fn update_without_root_package_json_skips_pnpm_and_exits_0() {
    let ch = channel_with_post("pnpm install", true);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    // The `only` root exists but has no package.json; the repo root has none either.
    std::fs::create_dir_all(repo.path().join("apps/site")).unwrap();
    std::fs::write(repo.path().join("apps/site/.keep"), "").unwrap();
    commit_all(repo.path());
    add_channel(repo.path(), cache.path(), ch.path(), "apps/site/**");

    let a = run(repo.path(), cache.path(), &["update", "--channel", "t"]);
    let a = a.success();
    let err = stderr(&a);
    assert!(
        err.contains("skipped") && err.contains("apps/site"),
        "{err}"
    );
}

#[test]
fn install_runs_in_the_only_root() {
    let ch = channel_with_post("pnpm install", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(repo.path().join("apps/site")).unwrap();
    std::fs::write(repo.path().join("apps/site/package.json"), "{}\n").unwrap();
    commit_all(repo.path());
    add_channel(repo.path(), cache.path(), ch.path(), "apps/site/**");
    assert!(repo.path().join("apps/site/ran.txt").exists());
    assert!(!repo.path().join("ran.txt").exists());
}

#[test]
fn missing_only_root_skips_the_command() {
    let ch = channel_with_post("pnpm install", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    let spec = format!("{}//channel", ch.path().display());
    let a = run(
        repo.path(),
        cache.path(),
        &[
            "channel",
            "add",
            &spec,
            "--ref",
            "v1.0.0",
            "--only",
            "nowhere/**",
        ],
    );
    let a = a.success();
    assert!(stderr(&a).contains("skipped"), "{}", stderr(&a));
    assert!(!repo.path().join("ran.txt").exists());
}

#[test]
fn pnpm_runs_where_package_json_exists() {
    let ch = channel_with_post("pnpm install --frozen-lockfile", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(repo.path().join("apps/site")).unwrap();
    std::fs::write(repo.path().join("apps/site/package.json"), "{}\n").unwrap();
    commit_all(repo.path());
    add_channel(repo.path(), cache.path(), ch.path(), "apps/site/**");
    assert!(repo.path().join("apps/site/ran.txt").exists());
}

#[test]
fn post_without_only_root_still_fails_without_package_json() {
    let ch = channel_with_post("pnpm install", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    let spec = format!("{}//channel", ch.path().display());
    // No `only`: the command runs from the repo root (no package.json) and fails as before.
    let a = run(
        repo.path(),
        cache.path(),
        &["channel", "add", &spec, "--ref", "v1.0.0"],
    );
    let a = a.code(3);
    assert!(!stderr(&a).contains("skipped"), "{}", stderr(&a));
}

#[test]
fn non_install_command_runs_at_the_repo_root_with_an_only_root_channel() {
    // Like the hull base piece's `node scripts/agents-index.mjs`: needs the repo root.
    let ch = channel_with_post("test -f scripts/idx.sh && touch ran.txt", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(repo.path().join("scripts")).unwrap();
    std::fs::write(repo.path().join("scripts/idx.sh"), "").unwrap();
    std::fs::create_dir_all(repo.path().join("apps/site")).unwrap();
    std::fs::write(repo.path().join("apps/site/package.json"), "{}\n").unwrap();
    commit_all(repo.path());
    add_channel(repo.path(), cache.path(), ch.path(), "apps/site/**");
    assert!(repo.path().join("ran.txt").exists());
    assert!(!repo.path().join("apps/site/ran.txt").exists());
}

#[test]
fn channel_tracking_no_files_runs_no_post_commands() {
    let ch = channel_with_post("touch ran.txt", false);
    let repo = bare_repo();
    let cache = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(repo.path().join("apps/site")).unwrap();
    std::fs::write(repo.path().join("apps/site/.keep"), "").unwrap();
    commit_all(repo.path());
    // `only` matches nothing the channel renders (apps/site/rig.txt): the lock tracks no files.
    add_channel(repo.path(), cache.path(), ch.path(), "apps/site/nomatch/**");
    assert!(!repo.path().join("ran.txt").exists());
    assert!(!repo.path().join("apps/site/ran.txt").exists());
}
