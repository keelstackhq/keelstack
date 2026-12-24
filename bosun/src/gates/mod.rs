//! The gate runner (spec §7): `bosun gate <name>` maps a gate to the stack profile's command, narrows
//! it to the affected packages, runs it with its output on stderr, and reports one JSON object.

pub mod adapters;
pub mod ci_env;
pub mod ci_ok;
pub mod integrity;
pub mod main_open;
pub mod packages;
pub mod profile;
pub mod sources;
pub mod ts;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{Value, json};

use crate::config::{DepsMode, Stack};
use crate::output::{BosunError, CmdResult, Outcome};
use packages::Affected;
use profile::{Gate, Profile, WhenNoPackage};

pub struct Request<'a> {
    pub root: &'a Path,
    pub stacks: &'a [Stack],
    pub gate: &'a str,
    pub base: &'a str,
    pub all: bool,
}

/// Set by `bosun merge` (again before each gate): children and git calls then get exactly this environment.
static ISOLATED: Mutex<Option<Vec<(&'static str, String)>>> = Mutex::new(None);

/// A command that, once [`isolate`] ran, sees only the allow-listed environment.
pub(crate) fn cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    if let Some(env) = ISOLATED.lock().ok().and_then(|g| g.clone()) {
        c.env_clear().envs(env);
    }
    c
}

/// From now on children get `PATH`, `LANG`, `TERM`, the proxy and CA variables, the rustup home, a
/// new `HOME`, `CARGO_HOME` and `TMPDIR` under `private` (call again for new ones), no global git config.
pub fn isolate(private: &Path) {
    let env = isolated_env(private, |n| std::env::var(n).ok());
    if let Ok(mut g) = ISOLATED.lock() {
        *g = Some(env);
    }
}

/// Variables copied from the parent into an isolated environment.
const KEEP: &str = "PATH LANG LC_ALL TERM HTTP_PROXY HTTPS_PROXY http_proxy https_proxy NO_PROXY no_proxy ALL_PROXY all_proxy NODE_EXTRA_CA_CERTS CARGO_HTTP_CAINFO SSL_CERT_FILE SSL_CERT_DIR CURL_CA_BUNDLE GIT_SSL_CAINFO REQUESTS_CA_BUNDLE";

/// The isolated environment; `get` reads the parent's variables.
fn isolated_env(
    private: &Path,
    get: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    let home = get("HOME").unwrap_or_default();
    let rustup = get("RUSTUP_HOME").unwrap_or(format!("{home}/.rustup"));
    let mut env = vec![("RUSTUP_HOME", rustup), ("GIT_CONFIG_NOSYSTEM", "1".into())];
    env.push(("GIT_CONFIG_GLOBAL", "/dev/null".into()));
    for n in KEEP.split(' ') {
        env.extend(get(n).map(|v| (n, v)));
    }
    for (k, v) in [("HOME", "home"), ("CARGO_HOME", "cargo"), ("TMPDIR", "tmp")] {
        let _ = std::fs::create_dir_all(private.join(v));
        env.push((k, private.join(v).to_string_lossy().into_owned()));
    }
    env
}

/// Run `git <args>` in `root`; stdout on success.
pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String, BosunError> {
    git_env(root, args, &[])
}

/// [`git`] with extra variables for this one child only; they are in no error text.
pub(crate) fn git_env(
    root: &Path,
    args: &[&str],
    env: &[(&str, String)],
) -> Result<String, BosunError> {
    let out = cmd("git")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .arg("-C")
        .arg(root)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .arg("--no-replace-objects")
        .args(args)
        .output()
        .map_err(|e| {
            BosunError::error(
                format!("cannot run git: {e}"),
                "install git and make sure it is on PATH",
            )
        })?;
    if !out.status.success() {
        return Err(BosunError::error(
            format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            "fetch the base branch (`git fetch origin main`) or pass an existing ref with --base",
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Is `path` in the tree of `rev`? `Some(false)` only when git answered and the path is absent
/// (`git ls-tree` exits 0 with no output); a bad rev or any other git error is `None`, so callers
/// fail closed instead of mistaking a git failure for an absent file.
pub(crate) fn git_has(root: &Path, rev: &str, path: &str) -> Option<bool> {
    let out = git(root, &["ls-tree", "--name-only", rev, "--", path]).ok()?;
    Some(!out.is_empty())
}

/// Is `file` missing in the stack's working tree and at the base too? Also with `--all`: a
/// merge-queue run after a PR deleted the file must still run (and fail), so a file the base had
/// is never "missing".
fn missing_file(req: &Request, stack: &Stack, file: &str) -> bool {
    let rel = stack_rel(&stack.path);
    if req.root.join(rel).join(file).exists() {
        return false;
    }
    let path = Path::new(rel).join(file);
    absent_at_base(git_has(req.root, req.base, &path.to_string_lossy()))
}

/// True only when git answered that the path is absent; an error (`None`) is not absence, so the
/// gate runs instead of being skipped.
fn absent_at_base(has: Option<bool>) -> bool {
    has == Some(false)
}

/// Is none of `files` present at the base commit, in the stack directory or any parent up to the
/// repo root? Only the base counts: a bootstrap PR that adds the config has it at head, and the
/// gate stays neutral until the base has it.
fn missing_in_base(req: &Request, stack: &Stack, files: &[String]) -> bool {
    let mut dir = PathBuf::from(stack_rel(&stack.path));
    loop {
        for f in files {
            // Present, or git failed: the gate runs (fail closed).
            if !absent_at_base(git_has(req.root, req.base, &dir.join(f).to_string_lossy())) {
                return false;
            }
        }
        if !dir.pop() {
            // A true bootstrap has no `.bosun/` in the base either; with one, the gate runs.
            return absent_at_base(git_has(req.root, req.base, ".bosun"));
        }
    }
}

/// The profile's manifest when the stack has none, head or base: a stack that never had one has
/// nothing to check yet.
fn missing_manifest<'a>(req: &Request, stack: &Stack, profile: &'a Profile) -> Option<&'a str> {
    let manifest = profile.manifest.as_deref()?;
    missing_file(req, stack, manifest).then_some(manifest)
}

/// A stack path as a clean relative path; `.` and empty mean the repo root.
pub(crate) fn stack_rel(path: &str) -> &str {
    let p = path.trim_start_matches("./").trim_end_matches('/');
    if p == "." { "" } else { p }
}

/// The changed files that live under the stack, relative to the stack directory.
fn under_stack(path: &str, changed: &[String]) -> Vec<String> {
    let rel = stack_rel(path);
    changed
        .iter()
        .filter_map(|f| {
            if rel.is_empty() {
                Some(f.clone())
            } else {
                Path::new(f)
                    .strip_prefix(rel)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            }
        })
        .collect()
}

/// Files with staged, unstaged or untracked changes, relative to the repo root. A git failure
/// (a repo without HEAD) is noted on stderr and counts as none: the committed diff decides then.
fn uncommitted(root: &Path) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for args in [
        &["diff", "--name-only", "HEAD"][..],
        &["ls-files", "--others", "--exclude-standard", "--full-name"][..],
    ] {
        let out = git(root, args).unwrap_or_else(|e| {
            eprintln!("bosun gate: cannot list uncommitted files ({e}); using the commits only");
            String::new()
        });
        for f in out.lines() {
            if !files.iter().any(|x| x == f) {
                files.push(f.to_string());
            }
        }
    }
    files
}

pub fn run(req: &Request) -> CmdResult {
    let range = format!("{}...HEAD", req.base);
    let mut changed: Vec<String> = git(req.root, &["diff", "--name-only", &range])?
        .lines()
        .map(String::from)
        .collect();
    // Work not yet committed selects the gate too, so a run before the first commit does not
    // report a green skip; `data.uncommitted` tells the caller it ran on such work.
    let dirty: Vec<String> = uncommitted(req.root)
        .into_iter()
        .filter(|f| {
            req.stacks
                .iter()
                .any(|s| !under_stack(&s.path, std::slice::from_ref(f)).is_empty())
        })
        .collect();
    for f in &dirty {
        if !changed.contains(f) {
            changed.push(f.clone());
        }
    }

    let mut plan: Vec<(&Stack, Profile, Vec<String>)> = Vec::new();
    for stack in req.stacks {
        let files = under_stack(&stack.path, &changed);
        if req.all || !files.is_empty() {
            let profile = Profile::load(req.root, &stack.profile)?;
            profile.gate(req.gate)?;
            plan.push((stack, profile, files));
        }
    }
    if plan.is_empty() {
        return Ok(Outcome::data(json!({
            "gate": req.gate, "stack": null, "command": [], "packages": [],
            "exit_status": 0, "secs": 0.0, "over_budget": false, "skipped": true,
            "uncommitted": dirty,
        })));
    }

    let mut runs: Vec<Value> = Vec::new();
    let mut failed: Option<i64> = None;
    let mut no_lock: Option<(String, String)> = None;
    for (stack, profile, files) in &plan {
        let gate = profile.gate(req.gate)?;
        let lacks = gate
            .requires
            .as_deref()
            .filter(|f| missing_file(req, stack, f));
        let bootstrap = (!gate.base_requires.is_empty()
            && missing_in_base(req, stack, &gate.base_requires))
        .then(|| gate.base_requires.join(", "));
        let run = match missing_manifest(req, stack, profile) {
            Some(manifest) => json!({
                "gate": req.gate, "stack": stack.path, "command": [], "packages": [],
                "exit_status": 0, "secs": 0.0, "over_budget": false, "skipped": true,
                "reason": format!("no {manifest} in {}", stack.path),
            }),
            None if bootstrap.is_some() => json!({
                "gate": req.gate, "stack": stack.path, "command": [], "packages": [],
                "exit_status": 0, "secs": 0.0, "over_budget": false, "skipped": true,
                "reason": format!(
                    "no {} in base: bootstrap PR, gate neutral",
                    bootstrap.unwrap_or_default()
                ),
            }),
            None => match lacks {
                Some(file) => json!({
                    "gate": req.gate, "stack": stack.path, "command": [], "packages": [],
                    "exit_status": 0, "secs": 0.0, "over_budget": false, "skipped": true,
                    "reason": format!("no {file}"),
                }),
                None => execute(req, stack, &profile.adapters.packages, gate, files)?,
            },
        };
        let status = run["exit_status"].as_i64().unwrap_or(0);
        if status != 0
            && gate.is_locked()
            && let Some(lock) = profile.lockfile.as_deref()
            && !lockfile_exists(req.root, stack_rel(&stack.path), lock)
        {
            let at = match stack_rel(&stack.path) {
                "" => String::new(),
                rel => format!(" in {rel}"),
            };
            no_lock = Some((
                format!(
                    "gate {} failed (exit {status}): no {lock}{at} or in a parent up to the repo root, and the gate runs with `--locked`",
                    req.gate
                ),
                format!(
                    "run `cargo generate-lockfile` and commit {lock}, then rerun `bosun gate {}`",
                    req.gate
                ),
            ));
        }
        runs.push(run);
        if status != 0 {
            failed = Some(status);
            break;
        }
    }
    let mut data = runs.last().cloned().unwrap_or_else(|| json!({}));
    if runs.len() > 1 {
        data["runs"] = Value::Array(runs);
    }
    data["uncommitted"] = json!(dirty);
    match failed {
        None => Ok(Outcome::data(data)),
        Some(code) => {
            let (message, fix) = no_lock.unwrap_or_else(|| {
                (
                    format!("gate {} failed (exit {code})", req.gate),
                    format!(
                        "fix the failures above, then rerun `bosun gate {}`",
                        req.gate
                    ),
                )
            });
            Err(BosunError::error(message, fix).with_data(data))
        }
    }
}

/// Whether `lock` exists in the stack dir or a parent up to the repo root (a workspace member's
/// lockfile sits at the workspace root).
fn lockfile_exists(root: &Path, rel: &str, lock: &str) -> bool {
    let mut dir = root.join(rel);
    loop {
        if dir.join(lock).exists() {
            return true;
        }
        if dir == root || !dir.pop() {
            return false;
        }
    }
}

fn execute(
    req: &Request,
    stack: &Stack,
    adapter: &str,
    gate: &Gate,
    files: &[String],
) -> Result<Value, BosunError> {
    let dir: PathBuf = req.root.join(stack_rel(&stack.path));
    let (names, extra): (Vec<String>, Vec<String>) = if gate.is_per_package() {
        let pkgs = packages::load(adapter, &dir)?;
        let affected = if req.all {
            Affected::All
        } else {
            packages::affected(adapter, &dir, files, &pkgs)
        };
        match affected {
            Affected::None if gate.when_no_package == WhenNoPackage::Skip => {
                return Ok(json!({
                    "gate": req.gate, "stack": stack.path, "command": [], "packages": [],
                    "exit_status": 0, "secs": 0.0, "over_budget": false, "skipped": true,
                }));
            }
            Affected::Some(names) => {
                let args = gate.package_args(&names);
                (names, args)
            }
            Affected::All | Affected::None => (
                pkgs.iter().map(|p| p.name.clone()).collect(),
                gate.all.clone(),
            ),
        }
    } else {
        (Vec::new(), Vec::new())
    };

    let diff = if gate.needs_diff() {
        let path = std::env::temp_dir().join(format!("bosun-gate-{}.diff", std::process::id()));
        // The files on disk against the merge base, with untracked files as new files:
        // `cargo mutants --in-diff` reads the diff against the working tree.
        let merge_base = git(req.root, &["merge-base", req.base, "HEAD"])?;
        let mut text = git(req.root, &["diff", merge_base.trim()])?;
        for f in git(
            req.root,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )?
        .split('\0')
        .filter(|f| !f.is_empty())
        {
            let out = cmd("git")
                .arg("-C")
                .arg(req.root)
                .args(["diff", "--no-index", "--", "/dev/null", f])
                .output()
                .map_err(|e| BosunError::error(format!("cannot run git: {e}"), "install git"))?;
            // `--no-index` exits 1 when the files differ, which is the expected case here.
            if !matches!(out.status.code(), Some(0 | 1)) {
                return Err(BosunError::error(
                    format!(
                        "git diff --no-index {f} failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    "check that the untracked file is readable, or remove it",
                ));
            }
            text.push_str(&String::from_utf8_lossy(&out.stdout));
        }
        std::fs::write(&path, text).map_err(|e| {
            BosunError::error(
                format!("cannot write {}: {e}", path.display()),
                "make the temp directory writable (TMPDIR)",
            )
        })?;
        Some(path)
    } else {
        None
    };
    let diff_str = diff.as_ref().map(|d| d.to_string_lossy().into_owned());
    let argv = gate.expand_packages(gate.expand_cmd(files, diff_str.as_deref()), extra);

    // Only the built-in test command: a repo's own `cargo test ...` override stays as written.
    let builtin_test = gate.cmd == ["cargo", "test", "--locked"];
    let swapped = builtin_test && nextest_installed();
    let argv = if swapped {
        profile::with_nextest(argv)
    } else {
        argv
    };

    let report = req.gate == "deps" && stack.deps == DepsMode::Report;
    let mut captured = String::new();
    let mut result = if report {
        spawn_capture(&argv, &dir).map(|(s, secs, out)| {
            captured = out;
            (s, secs)
        })
    } else {
        spawn(&argv, &dir)
    };
    // nextest never runs doctests: `cargo test --doc` closes that gap, for the affected packages
    // that have a library target (`--doc` exits 101 on a bin-only package).
    if swapped && matches!(result, Ok((0, _))) {
        let libs = lib_packages(&dir);
        let pkgs: Vec<&String> = libs
            .iter()
            .filter(|l| names.is_empty() || names.contains(l))
            .collect();
        if !pkgs.is_empty() {
            let mut doc: Vec<String> = ["cargo", "test", "--doc", "--locked"]
                .map(String::from)
                .to_vec();
            for p in pkgs {
                doc.extend(["-p".to_string(), p.clone()]);
            }
            result =
                spawn(&doc, &dir).map(|(s, secs)| (s, secs + result.as_ref().map_or(0.0, |r| r.1)));
        }
    }
    if let Some(d) = &diff {
        let _ = std::fs::remove_file(d);
    }
    let (status, secs) = result?;
    let mut run = json!({
        "gate": req.gate,
        "stack": stack.path,
        "command": argv,
        "packages": names,
        "exit_status": status,
        "secs": secs,
        "over_budget": secs > gate.budget() as f64,
        "skipped": false,
    });
    if report {
        let failed = if status == 0 {
            Vec::new()
        } else {
            non_advisory_failures(&captured)
        };
        if !failed.is_empty() {
            // Report mode covers advisories only: the gate keeps its exit status.
            run["warnings"] = json!([format!(
                "deps gate in report mode: `{}` exited {status} and failed on {}, which report mode does not cover",
                argv.join(" "),
                failed.join(", ")
            )]);
            return Ok(run);
        }
        let count = if status == 0 {
            0
        } else {
            advisory_count(&captured)
        };
        let highest = if count == 0 {
            Value::Null
        } else {
            json!(highest_severity(&captured))
        };
        run["advisories"] = json!({
            "count": count,
            "highest_severity": highest,
            "command": argv,
            "exit_status": status,
        });
        if status != 0 {
            run["exit_status"] = json!(0);
            run["warnings"] = json!([format!(
                "deps gate in report mode: `{}` exited {status} ({count} advisories); not enforced for stack {}, fix them or set deps = \"enforce\"",
                argv.join(" "),
                stack.path
            )]);
        }
    }
    Ok(run)
}

/// Workspace packages with a library target (`lib`, `rlib` or `proc-macro`).
fn lib_packages(dir: &Path) -> Vec<String> {
    let Ok(out) = cmd("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(dir)
        .output()
    else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) else {
        return Vec::new();
    };
    let is_lib = |k: &Value| matches!(k.as_str(), Some("lib" | "rlib" | "proc-macro"));
    let has_lib = |p: &Value| {
        p["targets"].as_array().is_some_and(|ts| {
            ts.iter()
                .any(|t| t["kind"].as_array().is_some_and(|k| k.iter().any(is_lib)))
        })
    };
    v["packages"]
        .as_array()
        .map(|ps| {
            ps.iter()
                .filter(|p| has_lib(p))
                .filter_map(|p| p["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `cargo nextest` runs here (BOSUN_NO_NEXTEST=1 forces plain `cargo test`).
fn nextest_installed() -> bool {
    std::env::var_os("BOSUN_NO_NEXTEST").is_none()
        && cmd("cargo")
            .args(["nextest", "--version"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// Run `argv` in `dir` with stdout and stderr both on bosun's stderr; (exit status, seconds).
fn spawn(argv: &[String], dir: &Path) -> Result<(i64, f64), BosunError> {
    let program = argv.first().ok_or_else(|| {
        BosunError::error(
            "the gate command is empty",
            "set `cmd` in the profile gate to a program and its arguments",
        )
    })?;
    let start = Instant::now();
    let status = cmd(program)
        .args(&argv[1..])
        .current_dir(dir)
        // A repo's test command is repo code: it never sees the GitHub token.
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()))
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| {
            BosunError::error(
                format!("cannot run `{program}`: {e}"),
                format!("install `{program}` and make sure it is on PATH"),
            )
        })?;
    let secs = (start.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    Ok((status.code().map_or(-1, i64::from), secs))
}

/// Like [`spawn`], but the output is also captured (and still echoed to stderr).
fn spawn_capture(argv: &[String], dir: &Path) -> Result<(i64, f64, String), BosunError> {
    let program = argv.first().ok_or_else(|| {
        BosunError::error(
            "the gate command is empty",
            "set `cmd` in the profile gate to a program and its arguments",
        )
    })?;
    let start = Instant::now();
    let out = cmd(program)
        .args(&argv[1..])
        .current_dir(dir)
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            BosunError::error(
                format!("cannot run `{program}`: {e}"),
                format!("install `{program}` and make sure it is on PATH"),
            )
        })?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    eprint!("{text}");
    let secs = (start.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    Ok((out.status.code().map_or(-1, i64::from), secs, text))
}

/// The advisory findings an audit names: a number above 0 before `vulnerabilit..` with only
/// words of severity between them (`3 vulnerabilities found`, npm's `1 high severity
/// vulnerability`), so `error 500: vulnerability database down` is none.
fn findings(out: &str) -> Option<u64> {
    const BETWEEN: &[&str] = &[
        "critical", "high", "moderate", "medium", "low", "info", "severity", "known", "security",
    ];
    out.lines().find_map(|line| {
        let mut n = None;
        for w in line.split_whitespace() {
            if w.starts_with("vulnerabilit") && n.is_some() {
                return n;
            }
            match w.parse::<u64>() {
                Ok(k) => n = (k > 0).then_some(k),
                Err(_) if BETWEEN.contains(&w.to_ascii_lowercase().as_str()) => {}
                Err(_) => n = None,
            }
        }
        None
    })
}

/// Advisories in an audit's output: its [`findings`] (pnpm, npm), else the number of
/// `error[...]` lines (cargo-deny), else 1 (the command failed).
fn advisory_count(out: &str) -> u64 {
    let lines = || out.lines().filter(|l| l.starts_with("error[")).count() as u64;
    findings(&strip_ansi(out)).unwrap_or_else(lines).max(1)
}

/// What a failed audit failed on besides advisories: the cargo-deny checks its summary line
/// (`advisories ok, bans FAILED, ...`) names, or `crash` when the output shows neither such a
/// check nor an advisory finding (the tool did not get as far as judging). Empty: advisories only.
fn non_advisory_failures(out: &str) -> Vec<&'static str> {
    let text = strip_ansi(out);
    let failed: Vec<&str> = ["bans", "licenses", "sources"]
        .into_iter()
        .filter(|c| text.contains(&format!("{c} FAILED")))
        .collect();
    if !failed.is_empty() {
        return failed;
    }
    if findings(&text).is_some() || text.contains("advisories FAILED") {
        Vec::new()
    } else {
        vec!["crash"]
    }
}

/// `out` without ANSI colour codes (`CARGO_TERM_COLOR=always` colours cargo-deny's output).
fn strip_ansi(out: &str) -> String {
    let mut parts = out.split('\u{1b}');
    let mut text = parts.next().unwrap_or_default().to_string();
    for p in parts {
        text.push_str(p.split_once('m').map_or(p, |(_, rest)| rest));
    }
    text
}

/// The highest severity word in the output (the `Severity:` summary line when there is one).
fn highest_severity(out: &str) -> &'static str {
    let scope = out
        .lines()
        .find(|l| l.trim_start().starts_with("Severity:"))
        .unwrap_or(out)
        .to_lowercase();
    ["critical", "high", "moderate", "medium", "low"]
        .into_iter()
        .find(|s| {
            scope
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| w == *s)
        })
        .unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_output_is_summarised() {
        let o = "3 vulnerabilities found\nSeverity: 1 low | 2 high\n";
        assert_eq!(advisory_count(o), 3);
        assert_eq!(highest_severity(o), "high");
        assert_eq!(advisory_count("boom"), 1);
        assert_eq!(highest_severity("boom"), "unknown");
        assert_eq!(highest_severity("allow below"), "unknown");
        assert_eq!(highest_severity("1 Low."), "low");
    }

    #[test]
    fn stack_paths_are_normalised() {
        assert_eq!(stack_rel("."), "");
        assert_eq!(stack_rel("./web/"), "web");
        let changed = vec!["web/a.ts".to_string(), "src/b.rs".to_string()];
        assert_eq!(under_stack("web/", &changed), vec!["a.ts"]);
        assert_eq!(under_stack(".", &changed).len(), 2);
    }

    /// A `refs/replace` object must not change what `git_has` sees at a rev.
    #[test]
    fn git_has_ignores_replace_objects() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let run = |args: &[&str]| {
            let o = Command::new("git")
                .arg("-C")
                .arg(r)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}: {o:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        run(&["init", "-q"]);
        std::fs::write(r.join("a"), "1").unwrap();
        run(&["add", "a"]);
        run(&["commit", "-qm", "one"]);
        let one = run(&["rev-parse", "HEAD"]);
        std::fs::write(r.join("b"), "2").unwrap();
        run(&["add", "b"]);
        run(&["commit", "-qm", "two"]);
        let two = run(&["rev-parse", "HEAD"]);
        run(&["replace", &one, &two]);
        // With replacement honoured, `one` would show `b` too.
        assert_eq!(git_has(r, &one, "b"), Some(false));
        assert_eq!(git_has(r, &one, "a"), Some(true));
    }

    /// The helper calls must go through `cmd`, or `bosun merge`'s isolated environment misses them.
    #[test]
    fn helper_git_and_cargo_calls_use_the_isolated_cmd() {
        let files = [
            ("gates/mod.rs", include_str!("mod.rs")),
            ("gates/integrity.rs", include_str!("integrity.rs")),
            ("gates/packages.rs", include_str!("packages.rs")),
            ("cli/stamps.rs", include_str!("../cli/stamps.rs")),
            ("cli/gate.rs", include_str!("../cli/gate.rs")),
        ];
        for (name, src) in files {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            let plain = code.matches("Command::new(\"git\")").count()
                + code.matches("Command::new(\"cargo\")").count();
            // `cmd` itself is the one `Command::new(program)`.
            assert_eq!(plain, 0, "{name} runs git or cargo outside gates::cmd");
        }
    }

    #[test]
    fn isolated_env_keeps_proxy_and_ca_variables_only() {
        let tmp = tempfile::tempdir().unwrap();
        let names = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "http_proxy",
            "https_proxy",
            "NO_PROXY",
            "no_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NODE_EXTRA_CA_CERTS",
            "CARGO_HTTP_CAINFO",
            "SSL_CERT_FILE",
        ];
        let env = isolated_env(tmp.path(), |n| {
            (names.contains(&n) || n == "SECRET_TOKEN").then(|| format!("v-{n}"))
        });
        for n in names {
            assert!(env.contains(&(n, format!("v-{n}"))), "{n} is kept");
        }
        assert!(env.iter().all(|(k, _)| *k != "SECRET_TOKEN"));
    }

    #[test]
    fn a_git_error_is_not_absence() {
        assert!(absent_at_base(Some(false)));
        assert!(!absent_at_base(Some(true)));
        assert!(!absent_at_base(None));
    }

    #[test]
    fn git_has_tells_absent_from_a_git_error() {
        let tmp = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(tmp.path())
                .args(args)
                .stdout(Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::create_dir(tmp.path().join(".bosun")).unwrap();
        std::fs::write(tmp.path().join(".bosun/a"), "x").unwrap();
        run(&["add", "."]);
        run(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            "c",
        ]);
        assert_eq!(git_has(tmp.path(), "HEAD", ".bosun"), Some(true));
        assert_eq!(git_has(tmp.path(), "HEAD", ".bosun/a"), Some(true));
        assert_eq!(git_has(tmp.path(), "HEAD", "nope"), Some(false));
        // A bad rev is an error, never "absent".
        assert_eq!(git_has(tmp.path(), "no-such-rev", ".bosun"), None);
        // A directory that is no repository too.
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(git_has(plain.path(), "HEAD", ".bosun"), None);
    }
}
