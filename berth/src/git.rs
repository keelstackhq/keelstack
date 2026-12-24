//! git through its CLI only. Every child gets piped stdout and stderr (never inherited), no
//! stdin prompt, and is logged as `berth: git <args>` under `-v`.

use crate::{BerthError, vlog};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MIN_VERSION: (u32, u32) = (2, 36);

/// The main checkout of a repository and its common git dir (both canonical).
#[derive(Debug, Clone)]
pub struct Repo {
    pub main: PathBuf,
    pub common_dir: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    /// The reason of `git worktree lock`, empty when none was given.
    pub locked: Option<String>,
}

fn missing_git() -> BerthError {
    BerthError::Env("git 2.36 or newer is required (found none on PATH)".into())
}

fn io_err(path: &Path, source: std::io::Error) -> BerthError {
    BerthError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// A path git printed. Unix: the raw bytes. Elsewhere git prints UTF-8; anything else is exit 3.
fn path_from_git(bytes: &[u8]) -> Result<PathBuf, BerthError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec())))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(bytes.to_vec())
            .map(PathBuf::from)
            .map_err(|_| {
                BerthError::Env(format!(
                    "git printed a path that is not valid UTF-8: {}",
                    String::from_utf8_lossy(bytes)
                ))
            })
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_string()
}

/// Run `git -C <dir> <args>` and return the raw output whatever the exit status.
fn exec(dir: &Path, args: &[&OsStr], stdin: Option<Vec<u8>>) -> Result<Output, BerthError> {
    exec_in(dir, args, stdin, false)
}

/// `exec`; with `c_locale`, git runs under `LC_ALL=C LANG=C` so its messages stay English
/// for callers that match on them.
fn exec_in(
    dir: &Path,
    args: &[&OsStr],
    stdin: Option<Vec<u8>>,
    c_locale: bool,
) -> Result<Output, BerthError> {
    let shown: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    vlog(&format!("git {}", shown.join(" ")));
    let mut cmd = Command::new("git");
    // Windows: deep node_modules trees in a worktree exceed MAX_PATH; harmless elsewhere.
    cmd.args(["-c", "core.longpaths=true"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Read-only commands (`status`) must not take index.lock or rewrite an agent's index.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if c_locale {
        cmd.env("LC_ALL", "C")
            .env("LANG", "C")
            .env_remove("LANGUAGE");
    }
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            missing_git()
        } else {
            io_err(Path::new("git"), e)
        }
    })?;
    // Feed stdin from a thread so a full stdout pipe cannot deadlock us.
    let writer = stdin.and_then(|data| {
        child.stdin.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            })
        })
    });
    let out = child
        .wait_with_output()
        .map_err(|e| io_err(Path::new("git"), e))?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    Ok(out)
}

fn failure(args: &[&OsStr], out: &Output) -> BerthError {
    let shown: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    BerthError::Git {
        args: shown.join(" "),
        stderr: text(&out.stderr),
    }
}

/// Run git; any non-zero exit is a `Git` error. Returns raw stdout.
fn run(dir: &Path, args: &[&str]) -> Result<Vec<u8>, BerthError> {
    let os: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    run_os(dir, &os)
}

fn run_os(dir: &Path, args: &[&OsStr]) -> Result<Vec<u8>, BerthError> {
    run_os_in(dir, args, false)
}

fn run_os_in(dir: &Path, args: &[&OsStr], c_locale: bool) -> Result<Vec<u8>, BerthError> {
    let out = exec_in(dir, args, None, c_locale)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(failure(args, &out))
    }
}

/// Run git where exit 0 → true, exit 1 → false, anything else is an error.
fn run_bool(dir: &Path, args: &[&str]) -> Result<bool, BerthError> {
    let os: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let out = exec(dir, &os, None)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failure(&os, &out)),
    }
}

/// The installed git's (major, minor), without the minimum check.
pub fn version() -> Result<(u32, u32), BerthError> {
    raw_version().map(|(major, minor, _)| (major, minor))
}

/// (major, minor, the version text git printed, e.g. `2.43.0`).
fn raw_version() -> Result<(u32, u32, String), BerthError> {
    vlog("git --version");
    let out = Command::new("git")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                missing_git()
            } else {
                io_err(Path::new("git"), e)
            }
        })?;
    let line = text(&out.stdout);
    let version = line.split_whitespace().nth(2).unwrap_or("");
    let mut nums = version.split('.').map(|p| p.parse::<u32>());
    let (Some(Ok(major)), Some(Ok(minor))) = (nums.next(), nums.next()) else {
        return Err(BerthError::Env(format!(
            "git 2.36 or newer is required (could not read version from `{line}`)"
        )));
    };
    Ok((major, minor, version.to_string()))
}

pub fn check_version() -> Result<(u32, u32), BerthError> {
    let (major, minor, version) = raw_version()?;
    if (major, minor) < MIN_VERSION {
        return Err(BerthError::Env(format!(
            "git 2.36 or newer is required (found {version})"
        )));
    }
    Ok((major, minor))
}

pub fn discover(dir: &Path) -> Result<Repo, BerthError> {
    check_version()?;
    let common = exec(
        dir,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--path-format=absolute"),
            OsStr::new("--git-common-dir"),
        ],
        None,
    )?;
    if !common.status.success() {
        let mut message =
            String::from("not inside a git repository; run berth from your repo or pass -C <dir>");
        let stderr = text(&common.stderr);
        if let Some(first) = stderr.lines().next() {
            message.push_str(&format!(" (git: {first})"));
        }
        return Err(BerthError::Env(message));
    }
    let common_dir = PathBuf::from(text(&common.stdout));
    let common_dir = crate::sys::canonicalize(&common_dir).map_err(|e| io_err(&common_dir, e))?;
    if text(&run(dir, &["rev-parse", "--is-bare-repository"])?) == "true" {
        return Err(BerthError::Env("berth needs a non-bare repository".into()));
    }
    let list = worktree_list(dir)?;
    let first = list
        .into_iter()
        .next()
        .ok_or_else(|| BerthError::Env("git lists no worktrees for this repository".into()))?;
    let mut main = crate::sys::canonicalize(&first.path).map_err(|e| io_err(&first.path, e))?;
    if main == common_dir {
        // `--separate-git-dir`: git lists the git dir itself as the main entry.
        main = separate_git_dir_checkout(dir, &common_dir)?;
    }
    let name = main
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Repo {
        main,
        common_dir,
        name,
    })
}

/// The checkout of a `--separate-git-dir` repo. Only the main checkout can say where it is.
fn separate_git_dir_checkout(dir: &Path, common_dir: &Path) -> Result<PathBuf, BerthError> {
    let cannot = || {
        BerthError::Env(
            "cannot locate the main checkout of this --separate-git-dir repository; \
             run berth from the main checkout"
                .into(),
        )
    };
    let git_dir = run(dir, &["rev-parse", "--path-format=absolute", "--git-dir"])
        .ok()
        .map(|b| PathBuf::from(text(&b)))
        .and_then(|p| crate::sys::canonicalize(p).ok());
    if git_dir.as_deref() != Some(common_dir) {
        return Err(cannot());
    }
    let top = run(dir, &["rev-parse", "--show-toplevel"]).map_err(|_| cannot())?;
    let top = PathBuf::from(text(&top));
    crate::sys::canonicalize(&top).map_err(|e| io_err(&top, e))
}

pub fn resolve_commit(main: &Path, rev: &str) -> Result<String, BerthError> {
    let unknown = || {
        BerthError::Env(format!(
            "unknown --base ref `{rev}`; berth never fetches, run `git fetch` first"
        ))
    };
    if rev.starts_with('-') {
        return Err(unknown());
    }
    let spec = format!("{rev}^{{commit}}");
    let out = exec(
        main,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new("--end-of-options"),
            OsStr::new(&spec),
        ],
        None,
    )?;
    if !out.status.success() {
        let head = exec(
            main,
            &[
                OsStr::new("rev-parse"),
                OsStr::new("--verify"),
                OsStr::new("--quiet"),
                OsStr::new("HEAD^{commit}"),
            ],
            None,
        )?;
        if !head.status.success() {
            return Err(BerthError::Env(
                "the repo has no commits yet; make an initial commit, then run berth again".into(),
            ));
        }
        return Err(unknown());
    }
    Ok(text(&out.stdout))
}

pub fn check_branch_name(main: &Path, name: &str) -> Result<(), BerthError> {
    let bad = || BerthError::Usage(format!("invalid branch name `{name}`"));
    if name.starts_with('-') || name.contains("@{") {
        return Err(bad());
    }
    // check-ref-format exits 128 (not 1) for an invalid name.
    let args = [
        OsStr::new("check-ref-format"),
        OsStr::new("--branch"),
        OsStr::new(name),
    ];
    if exec(main, &args, None)?.status.success() {
        Ok(())
    } else {
        Err(bad())
    }
}

/// Whether `rel` (relative to `main`) is tracked: `git ls-files --error-unmatch` exits 0.
pub fn is_tracked(main: &Path, rel: &str) -> Result<bool, BerthError> {
    run_bool(main, &["ls-files", "--error-unmatch", "--", rel])
}

pub fn branch_exists(main: &Path, name: &str) -> Result<bool, BerthError> {
    let full = format!("refs/heads/{name}");
    run_bool(main, &["show-ref", "--verify", "--quiet", &full])
}

/// `new_from = Some(sha)` creates `branch` at `sha`; `None` checks out the existing branch.
pub fn worktree_add(
    main: &Path,
    path: &Path,
    branch: &str,
    new_from: Option<&str>,
) -> Result<(), BerthError> {
    let mut args: Vec<&OsStr> = vec![OsStr::new("worktree"), OsStr::new("add")];
    match new_from {
        Some(sha) => {
            args.extend([
                OsStr::new("-b"),
                OsStr::new(branch),
                OsStr::new("--end-of-options"),
                path.as_os_str(),
                OsStr::new(sha),
            ]);
        }
        None => {
            args.extend([
                OsStr::new("--end-of-options"),
                path.as_os_str(),
                OsStr::new(branch),
            ]);
        }
    }
    // `up` matches the busy-branch message, so it must not be translated.
    run_os_in(main, &args, true).map(drop)
}

pub fn worktree_remove(main: &Path, path: &Path, force: bool) -> Result<(), BerthError> {
    let mut args: Vec<&OsStr> = vec![OsStr::new("worktree"), OsStr::new("remove")];
    if force {
        args.push(OsStr::new("--force"));
    }
    args.extend([OsStr::new("--end-of-options"), path.as_os_str()]);
    run_os(main, &args).map(drop)
}

pub fn worktree_unlock(main: &Path, path: &Path) -> Result<(), BerthError> {
    let args = ["worktree", "unlock", "--end-of-options"].map(OsStr::new);
    run_os(main, &[&args[..], &[path.as_os_str()]].concat()).map(drop)
}

pub fn worktree_prune(main: &Path) -> Result<(), BerthError> {
    run(main, &["worktree", "prune"]).map(drop)
}

pub fn worktree_list(main: &Path) -> Result<Vec<WorktreeInfo>, BerthError> {
    let raw = run(main, &["worktree", "list", "--porcelain", "-z"])?;
    let mut list: Vec<WorktreeInfo> = Vec::new();
    for field in raw.split(|b| *b == 0) {
        if let Some(path) = field.strip_prefix(b"worktree ") {
            list.push(WorktreeInfo {
                path: path_from_git(path)?,
                head: String::new(),
                branch: None,
                locked: None,
            });
        } else if let Some(cur) = list.last_mut() {
            if let Some(head) = field.strip_prefix(b"HEAD ") {
                cur.head = text(head);
            } else if let Some(branch) = field.strip_prefix(b"branch ") {
                cur.branch = Some(text(branch));
            } else if let Some(reason) = field.strip_prefix(b"locked") {
                cur.locked = Some(text(reason));
            }
        }
    }
    Ok(list)
}

/// True when `wt` has staged, unstaged or untracked changes; ignored files do not count. The
/// flags override `status.showUntrackedFiles` and `diff.ignoreSubmodules`, which could hide work.
pub fn dirty(wt: &Path) -> Result<bool, BerthError> {
    has_status(wt, "--untracked-files=normal", "--ignore-submodules=none")
}

/// `dirty` without the untracked files, of `wt` and of its submodules.
pub fn tracked_changes(wt: &Path) -> Result<bool, BerthError> {
    has_status(wt, "--untracked-files=no", "--ignore-submodules=untracked")
}

fn has_status(wt: &Path, untracked: &str, submodules: &str) -> Result<bool, BerthError> {
    let args = ["status", "--porcelain", "-z", untracked, submodules];
    Ok(!run(wt, &args)?.is_empty())
}

/// A tracked file whose edits `git status` does not show, because of an index flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenEdit {
    pub path: String,
    /// The `git update-index` option that clears the flag.
    pub clear: &'static str,
}

/// One entry of `git ls-files -v -s`: its tag (`S` skip-worktree, lower case assume-unchanged),
/// mode, object id and path relative to the worktree.
struct IndexEntry {
    tag: u8,
    mode: String,
    oid: String,
    path: Vec<u8>,
}

fn index_entries(wt: &Path) -> Result<Vec<IndexEntry>, BerthError> {
    let raw = run(wt, &["ls-files", "-v", "-s", "-z"])?;
    let mut out = Vec::new();
    for line in raw.split(|b| *b == 0).filter(|l| !l.is_empty()) {
        // `<tag> <mode> <oid> <stage>\t<path>`
        let parsed = line.iter().position(|b| *b == b'\t').and_then(|tab| {
            let head = text(&line[..tab]);
            let mut head = head.split(' ');
            Some(IndexEntry {
                tag: *head.next()?.as_bytes().first()?,
                mode: head.next()?.to_string(),
                oid: head.next()?.to_string(),
                path: line[tab + 1..].to_vec(),
            })
        });
        out.push(parsed.ok_or_else(|| BerthError::Git {
            args: "ls-files -v -s -z".into(),
            stderr: format!("unexpected output `{}`", text(line)),
        })?);
    }
    Ok(out)
}

/// The first file marked skip-worktree or assume-unchanged that differs from the index. A missing
/// one is no edit: a sparse checkout marks every file it leaves out.
pub fn hidden_edit(wt: &Path) -> Result<Option<HiddenEdit>, BerthError> {
    let edit = |e: &IndexEntry| HiddenEdit {
        path: String::from_utf8_lossy(&e.path).into_owned(),
        clear: if e.tag.eq_ignore_ascii_case(&b'S') {
            "--no-skip-worktree"
        } else {
            "--no-assume-unchanged"
        },
    };
    let mut files = Vec::new();
    let mut input = Vec::new();
    for e in index_entries(wt)? {
        if e.tag != b'S' && !e.tag.is_ascii_lowercase() {
            continue;
        }
        let path = wt.join(path_from_git(&e.path)?);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if e.mode == "160000" {
            if path.join(".git").exists()
                && (text(&run(&path, &["rev-parse", "HEAD"])?) != e.oid || dirty(&path)?)
            {
                return Ok(Some(edit(&e)));
            }
        } else if meta.is_symlink() {
            let target = fs::read_link(&path).map_err(|err| io_err(&path, err))?;
            let args = [OsStr::new("hash-object"), OsStr::new("--stdin")];
            let target = target.into_os_string().into_encoded_bytes();
            let out = exec(wt, &args, Some(target))?;
            if !out.status.success() {
                return Err(failure(&args, &out));
            }
            if e.mode != "120000" || text(&out.stdout) != e.oid {
                return Ok(Some(edit(&e)));
            }
        } else if meta.is_file() {
            // C-quoted: git unquotes a line that starts with `"`, and a path may hold a newline.
            input.push(b'"');
            for b in &e.path {
                match b {
                    b'\n' => input.extend_from_slice(b"\\n"),
                    b'"' | b'\\' => input.extend_from_slice(&[b'\\', *b]),
                    _ => input.push(*b),
                }
            }
            input.extend_from_slice(b"\"\n");
            files.push(e);
        } else {
            return Ok(Some(edit(&e)));
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    // Applies the clean filters (line endings, LFS), like `git status` would.
    let args = [OsStr::new("hash-object"), OsStr::new("--stdin-paths")];
    let out = exec(wt, &args, Some(input))?;
    if !out.status.success() {
        return Err(failure(&args, &out));
    }
    let hashes = text(&out.stdout);
    let mut hashes = hashes.lines();
    Ok(files
        .iter()
        .find(|e| hashes.next() != Some(e.oid.as_str()))
        .map(edit))
}

/// Whether `dir` itself is the top of a checkout; false inside another checkout, where git would
/// answer for that one. An error is git's own reason why it cannot read `dir`.
pub fn is_toplevel(dir: &Path) -> Result<bool, BerthError> {
    let args = [OsStr::new("rev-parse"), OsStr::new("--show-prefix")];
    let out = exec(dir, &args, None)?;
    if !out.status.success() {
        return Err(failure(&args, &out));
    }
    Ok(text(&out.stdout).is_empty())
}

/// The git dir of the checkout `wt` (not the common one).
pub fn git_dir(wt: &Path) -> Result<PathBuf, BerthError> {
    let mut raw = run(wt, &["rev-parse", "--absolute-git-dir"])?;
    while raw.ends_with(b"\n") || raw.ends_with(b"\r") {
        raw.pop();
    }
    path_from_git(&raw)
}

/// The submodules in the index of `wt`, relative to it, initialised or not.
pub fn submodules(wt: &Path) -> Result<Vec<PathBuf>, BerthError> {
    index_entries(wt)?
        .iter()
        .filter(|e| e.mode == "160000")
        .map(|e| path_from_git(&e.path))
        .collect()
}

/// The git dirs of the submodules cloned for the worktree `wt`, nested ones and those no longer
/// checked out included. They are deleted with the worktree.
pub fn module_dirs(wt: &Path) -> Result<Vec<PathBuf>, BerthError> {
    let mut found = Vec::new();
    let mut todo = vec![git_dir(wt)?.join("modules")];
    while let Some(dir) = todo.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(&dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| io_err(&dir, e))?;
            let path = entry.path();
            if !entry.file_type().map_err(|e| io_err(&path, e))?.is_dir() {
                continue;
            }
            // A submodule name may contain `/`: a directory without HEAD is only a part of it.
            if path.join("HEAD").exists() {
                todo.push(path.join("modules"));
                found.push(path);
            } else {
                todo.push(path);
            }
        }
    }
    Ok(found)
}

/// Whether `git worktree remove` refuses `wt` without `--force` for its submodules alone.
pub fn has_submodules(wt: &Path) -> Result<bool, BerthError> {
    Ok(git_dir(wt)?.join("modules").is_dir()
        || submodules(wt)?
            .iter()
            .any(|s| wt.join(s).join(".git").exists()))
}

/// Run git on the repository at `git_dir` alone: its `core.worktree` may be gone, and git would
/// fail to enter it.
fn run_bare(git_dir: &Path, args: &[&str], stdin: String) -> Result<Vec<u8>, BerthError> {
    let bare = ["--git-dir=.", "--work-tree=."];
    let args: Vec<&OsStr> = bare.iter().chain(args).map(OsStr::new).collect();
    let out = exec(git_dir, &args, Some(stdin.into_bytes()))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(failure(&args, &out))
    }
}

/// Those of `shas` that are commits the repository at `git_dir` has.
fn present(git_dir: &Path, shas: &BTreeSet<String>) -> Result<Vec<String>, BerthError> {
    let input = shas.iter().map(|s| format!("{s}^{{commit}}\n")).collect();
    let raw = run_bare(git_dir, &["cat-file", "--batch-check"], input)?;
    // `<oid> commit <size>` or `<input> missing`
    let found = text(&raw);
    let found = found.lines().filter_map(|l| l.split_once(" commit "));
    Ok(found.map(|(sha, _)| sha.to_string()).collect())
}

/// The submodule commits recorded in those of `commits` the repository at `git_dir` has.
pub fn gitlinks(
    git_dir: &Path,
    commits: &BTreeSet<String>,
) -> Result<BTreeSet<String>, BerthError> {
    let mut links = BTreeSet::new();
    for commit in present(git_dir, commits)? {
        let raw = run_bare(git_dir, &["ls-tree", "-r", "-z", &commit], String::new())?;
        for entry in raw.split(|b| *b == 0) {
            // `<mode> <type> <oid>\t<path>`
            if let Some(rest) = entry.strip_prefix(b"160000 commit ")
                && let Some(sha) = rest.split(|b| *b == b'\t').next()
            {
                links.insert(text(sha));
            }
        }
    }
    Ok(links)
}

/// The commits HEAD of the clone at `git_dir` has been on, `None` unless that is known since the
/// clone was made (reflogs off or expired, the reftable format, linked worktrees with their own).
fn head_history(git_dir: &Path) -> Result<Option<BTreeSet<String>>, BerthError> {
    let file = git_dir.join("logs").join("HEAD");
    let raw = match fs::read(&file) {
        Ok(raw) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(&file, e)),
    };
    // `<old> <new> <who> <when>\t<why>`, oldest first; each one starts where the last one ended.
    let log = text(&raw);
    let mut seen = BTreeSet::new();
    let mut last: Option<&str> = None;
    for line in log.lines() {
        let mut ids = line.split(' ');
        let (Some(old), Some(new)) = (ids.next(), ids.next()) else {
            return Ok(None);
        };
        if !last.map_or(old.bytes().all(|b| b == b'0'), |last| last == old) {
            return Ok(None);
        }
        seen.insert(new.to_string());
        last = Some(new);
    }
    // An error is a branch without commits: no match below.
    let head = run_bare(git_dir, &["rev-parse", "HEAD"], String::new());
    let head = text(&head.unwrap_or_default());
    let complete = last == Some(head.as_str()) && !git_dir.join("worktrees").exists();
    Ok(complete.then_some(seen))
}

/// The tags of the clone at `git_dir` that `git clone` did not write: it packs its own.
fn loose_tags(git_dir: &Path) -> Result<Vec<String>, BerthError> {
    let file = git_dir.join("packed-refs");
    let packed = match fs::read(&file) {
        Ok(raw) => text(&raw),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(io_err(&file, e)),
    };
    let packed: BTreeSet<&str> = packed.lines().collect();
    let format = "--format=%(objectname) %(refname)";
    let raw = run_bare(
        git_dir,
        &["for-each-ref", format, "refs/tags"],
        String::new(),
    )?;
    let tags = text(&raw);
    let loose = tags.lines().filter(|line| !packed.contains(line));
    Ok(loose
        .filter_map(|line| line.split_once(' '))
        .map(|(sha, _)| sha.to_string())
        .collect())
}

/// A commit that HEAD or a ref (branch, tag, stash) of the submodule clone at `git_dir` has and
/// the remote may not: no remote-tracking branch has it, nor one of the `upstream` commits. A tag
/// counts unless it is as `git clone` wrote it and HEAD never was on such a commit of it.
pub fn unpushed(git_dir: &Path, upstream: &BTreeSet<String>) -> Result<Option<String>, BerthError> {
    let known: String = present(git_dir, upstream)?
        .iter()
        .map(|sha| format!("^{sha}\n"))
        .collect();
    let all = ["--all", "--not", "--remotes"];
    let list = |options: &[&str], input: String| {
        let args = [&["rev-list", "--stdin"], options, &all].concat();
        run_bare(git_dir, &args, input).map(|raw| text(&raw))
    };
    let first = |out: String| out.lines().next().map(str::to_string);
    let Some(history) = head_history(git_dir)? else {
        return Ok(first(list(&["--max-count=1"], known)?));
    };
    let mut input = known.clone();
    for sha in loose_tags(git_dir)? {
        input.push_str(&sha);
        input.push('\n');
    }
    let sha = first(list(&["--max-count=1", "--exclude=refs/tags/*"], input)?);
    if sha.is_some() {
        return Ok(sha);
    }
    let tagged = list(&[], known)?;
    let local = tagged.lines().find(|sha| history.contains(*sha));
    Ok(local.map(str::to_string))
}

/// The multi-step git operation `wt` is in the middle of, if any.
pub fn operation_in_progress(wt: &Path) -> Result<Option<&'static str>, BerthError> {
    let git_dir = git_dir(wt)?;
    for (file, name) in [
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
        // Between two picks of a sequence neither *_HEAD exists.
        ("sequencer", "cherry-pick or revert"),
        ("BISECT_LOG", "bisect"),
    ] {
        if git_dir.join(file).exists() {
            return Ok(Some(name));
        }
    }
    // The reftable backend keeps these two out of the file system.
    for (rev, name) in [
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        if run_bool(wt, &["rev-parse", "--verify", "--quiet", rev])? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// Whether a ref that outlives a worktree (branch, tag, remote branch, ...) contains `sha`.
/// The refs of one worktree only (`refs/bisect`, `refs/worktree`, `refs/rewritten`) do not count.
pub fn on_a_ref(main: &Path, sha: &str) -> Result<bool, BerthError> {
    let contains = format!("--contains={sha}");
    let out = run(main, &["for-each-ref", "--format=%(refname)", &contains])?;
    let private = ["refs/bisect/", "refs/worktree/", "refs/rewritten/"];
    Ok(text(&out)
        .lines()
        .any(|name| !private.iter().any(|p| name.starts_with(p))))
}

/// The subset of `paths` (relative to `main`) that git ignores.
pub fn ignored(main: &Path, paths: &[String]) -> Result<BTreeSet<String>, BerthError> {
    if paths.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    let args = [
        OsStr::new("check-ignore"),
        OsStr::new("-z"),
        OsStr::new("--stdin"),
    ];
    let out = exec(main, &args, Some(input))?;
    match out.status.code() {
        Some(0) => Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|f| !f.is_empty())
            .map(|f| String::from_utf8_lossy(f).into_owned())
            .collect()),
        Some(1) => Ok(BTreeSet::new()),
        _ => Err(failure(&args, &out)),
    }
}

/// Append `line` to `<common_dir>/info/exclude` unless an identical line exists.
pub fn ensure_excluded(common_dir: &Path, line: &str) -> Result<bool, BerthError> {
    let file = common_dir.join("info").join("exclude");
    let existing = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io_err(&file, e)),
    };
    if existing
        .split(|b| *b == b'\n')
        .any(|l| l == line.as_bytes())
    {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    }
    let mut add = Vec::new();
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        add.push(b'\n');
    }
    add.extend_from_slice(line.as_bytes());
    add.push(b'\n');
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .map_err(|e| io_err(&file, e))?;
    f.write_all(&add).map_err(|e| io_err(&file, e))?;
    Ok(true)
}

/// Commits `branch` has over `base` (ahead) and `base` has over `branch` (behind).
pub fn ahead_behind(main: &Path, base: &str, branch: &str) -> Result<(u32, u32), BerthError> {
    let range = format!("{base}...{branch}");
    let out = run(
        main,
        &[
            "rev-list",
            "--left-right",
            "--count",
            "--end-of-options",
            &range,
        ],
    )?;
    let shown = text(&out);
    let mut parts = shown.split_whitespace().map(|n| n.parse::<u32>());
    match (parts.next(), parts.next()) {
        (Some(Ok(behind)), Some(Ok(ahead))) => Ok((ahead, behind)),
        _ => Err(BerthError::Git {
            args: format!("rev-list --left-right --count {range}"),
            stderr: format!("unexpected output `{shown}`"),
        }),
    }
}

pub fn is_ancestor(main: &Path, a: &str, b: &str) -> Result<bool, BerthError> {
    run_bool(
        main,
        &["merge-base", "--is-ancestor", "--end-of-options", a, b],
    )
}

/// Whether every change of `branch` is already in `base`: an ancestor, or (git >= 2.38) a
/// merge that yields base's own tree, which also covers squash and rebase merges. Compares with
/// the local refs; nothing is fetched.
pub fn is_merged(main: &Path, branch: &str, base: &str) -> Result<bool, BerthError> {
    // Full SHAs from here on, so a ref name can never act as an option.
    let branch_sha = resolve_commit(main, branch)?;
    let base_sha = resolve_commit(main, base)?;
    if is_ancestor(main, &branch_sha, &base_sha)? {
        return Ok(true);
    }
    if version()? < (2, 38) {
        return Ok(false);
    }
    let args = [
        OsStr::new("merge-tree"),
        OsStr::new("--write-tree"),
        OsStr::new("--end-of-options"),
        OsStr::new(&base_sha),
        OsStr::new(&branch_sha),
    ];
    let out = exec(main, &args, None)?;
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Ok(false), // conflicts
        _ => return Err(failure(&args, &out)),
    }
    let merged_tree = text(&out.stdout).lines().next().unwrap_or("").to_string();
    let base_tree = text(&run(
        main,
        &["rev-parse", "--verify", &format!("{base_sha}^{{tree}}")],
    )?);
    Ok(!merged_tree.is_empty() && merged_tree == base_tree)
}

pub fn merge_base(main: &Path, a: &str, b: &str) -> Result<String, BerthError> {
    Ok(text(&run(main, &["merge-base", "--end-of-options", a, b])?))
}

/// `git branch -D`; callers check the merge state first.
pub fn delete_branch(main: &Path, name: &str) -> Result<(), BerthError> {
    run(main, &["branch", "-D", "--end-of-options", name]).map(drop)
}

pub fn commits_since(main: &Path, base: &str, branch: &str) -> Result<u32, BerthError> {
    let range = format!("{base}..{branch}");
    let out = text(&run(
        main,
        &["rev-list", "--count", "--end-of-options", &range],
    )?);
    out.parse().map_err(|_| BerthError::Git {
        args: format!("rev-list --count {range}"),
        stderr: format!("unexpected output `{out}`"),
    })
}

/// `git ls-files -z <args>` in `main`, as raw path bytes (paths need not be UTF-8). Only the
/// patterns passed in `args` are used: callers never add `--exclude-standard`, so ignored
/// directories are not filtered out.
pub fn ls_files(main: &Path, args: &[String]) -> Result<Vec<Vec<u8>>, BerthError> {
    let mut full: Vec<&OsStr> = vec![OsStr::new("ls-files"), OsStr::new("-z")];
    full.extend(args.iter().map(OsStr::new));
    let out = run_os(main, &full)?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}
