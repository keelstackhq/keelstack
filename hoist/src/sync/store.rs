//! Reading values from the stores of `sync.toml` (spec §19.3). Every value lives in a [`Secret`];
//! no message quotes a value, a file's text or a tool's own output.

use super::config::Store;
use super::envfile::{Dialect, parse};
use crate::auth::Secret;
use crate::error::HoistError;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

/// The folder `ee` (github.com/urbanisierung/ee) picks its files from, under `HOME`.
const EE_DIR: &str = ".config/envvars";
/// More than this is no env file and no secret.
const MAX_BYTES: u64 = 1024 * 1024;

/// The values of `keys` in the store called `name`; a key it does not have (or has empty) is left
/// out. `dir` is the folder of sync.toml.
pub fn read(
    name: &str,
    store: &Store,
    dir: &Path,
    keys: &[&str],
) -> Result<BTreeMap<String, Secret>, HoistError> {
    let fail = |why: String| HoistError::Usage(format!("[stores.{name}]: {why}"));
    if keys.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut all = match store {
        Store::Ee { file } => {
            let path = home().map_err(fail)?.join(EE_DIR).join(file);
            env_file(&path, Dialect::Shell)
                .map_err(|why| fail(format!("{why}. It is the file `{file}` that `ee` lists")))?
        }
        Store::Dotenv { file } => {
            let path = resolve(dir, file).map_err(fail)?;
            refuse_committed(&path).map_err(fail)?;
            env_file(&path, Dialect::Dotenv).map_err(fail)?
        }
        Store::Env {} => keys
            .iter()
            .filter_map(|k| Some((k.to_string(), Secret::from(std::env::var(k).ok()?))))
            .collect(),
        Store::Sops { file } => sops(&resolve(dir, file).map_err(fail)?, keys).map_err(fail)?,
        Store::Command { command } => {
            let mut out = BTreeMap::new();
            for key in keys {
                let value = run(command, dir, key).map_err(fail)?;
                out.insert(key.to_string(), value);
            }
            out
        }
    };
    all.retain(|k, v| keys.contains(&k.as_str()) && !v.expose().is_empty());
    Ok(all)
}

fn home() -> Result<PathBuf, String> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
        .ok_or_else(|| "HOME is not set".into())
}

fn resolve(dir: &Path, file: &str) -> Result<PathBuf, String> {
    match file.strip_prefix("~/") {
        Some(rest) => Ok(home()?.join(rest)),
        None => Ok(dir.join(file)),
    }
}

fn env_file(path: &Path, dialect: Dialect) -> Result<BTreeMap<String, Secret>, String> {
    let at = path.display();
    let cannot = |e: std::io::Error| format!("cannot read {at} ({})", e.kind());
    let file = std::fs::File::open(path).map_err(cannot)?;
    let meta = file.metadata().map_err(cannot)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(format!("{at} is not a regular file of at most 1 MiB"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o077 != 0 {
        eprintln!("warning: other users of this computer may read {at}; run `chmod 600` on it");
    }
    // One byte of room, so reading to the end never grows the buffer and leaves a copy behind.
    let mut text = Zeroizing::new(String::with_capacity(meta.len() as usize + 1));
    file.take(MAX_BYTES)
        .read_to_string(&mut text)
        .map_err(|_| format!("{at} is not UTF-8 text"))?;
    parse(&text, dialect).map_err(|why| format!("{at}: {why}"))
}

/// A `.env` file with values must be ignored by git (or be outside a repository).
fn refuse_committed(path: &Path) -> Result<(), String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let status = Command::new("git")
        .arg("-C")
        .arg(match parent.as_os_str().is_empty() {
            true => Path::new("."),
            false => parent,
        })
        .args(["check-ignore", "-q", "--"])
        .arg(name)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status.ok().and_then(|s| s.code()) {
        // Exit 1: in a repository, and not ignored (or tracked). 128: not in a repository.
        Some(1) => Err(format!(
            "{} is not ignored by git, so its values could be committed; add it to .gitignore \
             (and `git rm --cached` it when it is tracked)",
            path.display()
        )),
        _ => Ok(()),
    }
}

#[cfg(not(unix))]
fn sops(_: &Path, _: &[&str]) -> Result<BTreeMap<String, Secret>, String> {
    Err("sops stores work on Linux and macOS only".into())
}

#[cfg(not(unix))]
fn run(_: &[String], _: &Path, _: &str) -> Result<Secret, String> {
    Err("command stores work on Linux and macOS only".into())
}

/// `sops decrypt` with your own key (`SOPS_AGE_KEY` or its key file). CI decrypts only through
/// `hoist secrets exec`, whose guards this would go around (spec §15.7.2).
#[cfg(unix)]
fn sops(path: &Path, keys: &[&str]) -> Result<BTreeMap<String, Secret>, String> {
    use crate::secrets::decrypt::{DEADLINE, capture, pick, resolve};
    if std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "false") {
        return Err(
            "a sops store works on your own computer only; in CI use an `env` store under \
             `hoist secrets exec --env E --keys A,B -- hoist sync apply --yes`"
                .into(),
        );
    }
    let at = path.display();
    let program = resolve("sops".as_ref(), std::env::var_os("PATH").as_deref())
        .ok_or("sops is not on PATH; install sops 3.13.3 (spec §15.9.1)")?;
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot read {at} ({})", e.kind()))?
        .len() as usize;
    let mut cmd = Command::new(program);
    cmd.args(["decrypt", "--output-type", "json", "--"])
        .arg(std::path::absolute(path).map_err(|e| format!("{at}: {}", e.kind()))?);
    scrub_env(&mut cmd);
    let (code, out) = capture(
        cmd,
        "sops",
        None,
        2 * size + 4096,
        6 * size + 64 * 1024,
        DEADLINE,
    )
    .map_err(|why| format!("{at}: {why}"))?;
    if code != 0 {
        return Err(format!(
            "sops could not decrypt {at} (exit {code}); is your own age key a recipient? \
             (SOPS_AGE_KEY or its key file)"
        ));
    }
    let picked =
        pick(&out, keys).ok_or_else(|| format!("{at}: sops did not print a JSON object"))?;
    picked
        .into_iter()
        .map(|(k, v)| match v {
            Some(v) => Ok((k, Secret::from(v.as_str()))),
            None => Err(format!("{at}: key `{k}` is not a single value")),
        })
        .collect()
}

/// `command` with `{key}` replaced, run in `dir` without a shell; its stdout is the value (one
/// trailing newline removed).
#[cfg(unix)]
fn run(command: &[String], dir: &Path, key: &str) -> Result<Secret, String> {
    use crate::secrets::decrypt::{DEADLINE, capture};
    let program = &command[0];
    let mut cmd = Command::new(program);
    cmd.args(command[1..].iter().map(|a| a.replace("{key}", key)))
        .current_dir(match dir.as_os_str().is_empty() {
            true => Path::new("."),
            false => dir,
        });
    scrub_env(&mut cmd);
    let (code, out) = capture(cmd, program, None, 4096, MAX_BYTES as usize, DEADLINE)
        .map_err(|why| format!("key `{key}`: {why}"))?;
    if code != 0 {
        return Err(format!(
            "key `{key}`: {program} failed (exit {code}); run it yourself to see why (are you \
             signed in?)"
        ));
    }
    let text = std::str::from_utf8(&out)
        .map_err(|_| format!("key `{key}`: {program} did not print UTF-8 text"))?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    Ok(Secret::from(text.strip_suffix('\r').unwrap_or(text)))
}

/// A store's tool never sees the tokens hoist writes with.
#[cfg(unix)]
fn scrub_env(cmd: &mut Command) {
    for name in super::OWN_CREDENTIALS {
        cmd.env_remove(name);
    }
}
