//! Reading values from the stores of `sync.toml` (spec §19.3). Every value lives in a [`Secret`];
//! no message quotes a value, a file's text or a tool's own output.

use super::config::Store;
use super::envfile::{self, Dialect, parse};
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
/// out. `dir` is the folder of sync.toml. An env file that does not exist yet is an empty one, and a
/// warning names it: the first `plan` of a file someone else wrote must work.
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
        Store::Command { command, .. } => {
            let mut out = BTreeMap::new();
            for key in keys {
                let value = run(command, dir, key, None).map_err(fail)?;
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
    let Some(text) = env_text(path)? else {
        eprintln!(
            "warning: {} does not exist yet, so it has no value",
            path.display()
        );
        return Ok(BTreeMap::new());
    };
    parse(&text, dialect).map_err(|why| format!("{}: {why}", path.display()))
}

/// The text of an env file; `None` when it does not exist.
fn env_text(path: &Path) -> Result<Option<Zeroizing<String>>, String> {
    let at = path.display();
    let cannot = |e: std::io::Error| format!("cannot read {at} ({})", e.kind());
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        f => f.map_err(cannot)?,
    };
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
    Ok(Some(text))
}

/// A `.env` file with values must be ignored by git (or be outside a repository), and so must the
/// file behind a link.
fn refuse_committed(path: &Path) -> Result<(), String> {
    refuse_one(path)?;
    match path.canonicalize() {
        Ok(real) => refuse_one(&real),
        Err(_) => Ok(()),
    }
}

fn refuse_one(path: &Path) -> Result<(), String> {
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
fn run(_: &[String], _: &Path, _: &str, _: Option<&Secret>) -> Result<Secret, String> {
    Err("command stores work on Linux and macOS only".into())
}

#[cfg(unix)]
fn sops_program() -> Result<PathBuf, String> {
    if std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "false") {
        return Err(
            "a sops store works on your own computer only; in CI use an `env` store under \
             `hoist secrets exec --env E --keys A,B -- hoist sync apply --yes`"
                .into(),
        );
    }
    crate::secrets::decrypt::resolve("sops".as_ref(), std::env::var_os("PATH").as_deref())
        .ok_or_else(|| "sops is not on PATH; install sops 3.13.3 (spec §15.9.1)".into())
}

/// `sops decrypt` with your own key (`SOPS_AGE_KEY` or its key file). CI decrypts only through
/// `hoist secrets exec`, whose guards this would go around (spec §15.7.2).
#[cfg(unix)]
fn sops(path: &Path, keys: &[&str]) -> Result<BTreeMap<String, Secret>, String> {
    use crate::secrets::decrypt::{DEADLINE, capture, pick};
    let at = path.display();
    let program = sops_program()?;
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
/// trailing newline removed). `input`: a new value, for its stdin.
#[cfg(unix)]
fn run(
    command: &[String],
    dir: &Path,
    key: &str,
    input: Option<&Secret>,
) -> Result<Secret, String> {
    use crate::secrets::decrypt::{DEADLINE, capture};
    let program = &command[0];
    let mut cmd = Command::new(program);
    cmd.args(command[1..].iter().map(|a| a.replace("{key}", key)))
        .current_dir(match dir.as_os_str().is_empty() {
            true => Path::new("."),
            false => dir,
        });
    scrub_env(&mut cmd);
    let input = input.map(|v| v.expose().as_bytes().to_vec());
    let (code, out) = capture(cmd, program, input, 4096, MAX_BYTES as usize, DEADLINE)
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

/// Put new values into the store, in this order, in place of the ones it has, and read them back: a
/// tool may say it kept a value and not have it.
pub fn put(
    name: &str,
    store: &Store,
    dir: &Path,
    pairs: &[(String, Secret)],
) -> Result<(), HoistError> {
    write(name, store, dir, pairs)?;
    let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
    let kept = read(name, store, dir, &keys)?;
    match pairs
        .iter()
        .find(|(k, v)| kept.get(k).is_none_or(|got| got.expose() != v.expose()))
    {
        None => Ok(()),
        Some((k, _)) => Err(HoistError::Usage(format!(
            "[stores.{name}]: it does not give back the new value of `{k}`, so hoist sent it \
             nowhere; check the store"
        ))),
    }
}

fn write(
    name: &str,
    store: &Store,
    dir: &Path,
    pairs: &[(String, Secret)],
) -> Result<(), HoistError> {
    let fail = |why: String| HoistError::Usage(format!("[stores.{name}]: {why}"));
    match store {
        Store::Ee { file } => {
            let path = home().map_err(fail)?.join(EE_DIR).join(file);
            write_env(&path, Dialect::Shell, pairs).map_err(fail)
        }
        Store::Dotenv { file } => {
            let path = resolve(dir, file).map_err(fail)?;
            refuse_committed(&path).map_err(fail)?;
            write_env(&path, Dialect::Dotenv, pairs).map_err(fail)
        }
        Store::Sops { file } => {
            let path = resolve(dir, file).map_err(fail)?;
            pairs
                .iter()
                .try_for_each(|(k, v)| sops_set(&path, k, v).map_err(fail))
        }
        Store::Command {
            write: Some(write), ..
        } => pairs
            .iter()
            .try_for_each(|(k, v)| run(write, dir, k, Some(v)).map(|_| ()).map_err(fail)),
        Store::Command { write: None, .. } | Store::Env {} => {
            Err(fail("it cannot keep a new value".into()))
        }
    }
}

/// The env file with its new values, put in place in one step, so a crash leaves the old or the new
/// file. A new file is for you only.
fn write_env(path: &Path, dialect: Dialect, pairs: &[(String, Secret)]) -> Result<(), String> {
    let at = path.display();
    let cannot = |e: std::io::Error| format!("cannot write {at} ({})", e.kind());
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(cannot)?;
    }
    // A link stays a link: the file behind it is replaced.
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if pairs.is_empty() && real.exists() {
        return Ok(());
    }
    let old = std::fs::metadata(&real).ok().map(|m| m.permissions());
    let text = env_text(&real)?.unwrap_or_default();
    let new = envfile::set(&text, dialect, pairs).map_err(|why| format!("{at}: {why}"))?;
    super::state::replace(&real, &new, old).map_err(cannot)
}

#[cfg(not(unix))]
fn sops_set(_: &Path, _: &str, _: &Secret) -> Result<(), String> {
    Err("sops stores work on Linux and macOS only".into())
}

/// `sops set`, the value on stdin.
#[cfg(unix)]
fn sops_set(path: &Path, key: &str, value: &Secret) -> Result<(), String> {
    use crate::secrets::decrypt::{DEADLINE, capture};
    let at = path.display();
    let mut cmd = Command::new(sops_program()?);
    cmd.args(["set", "--value-stdin", "--"])
        .arg(std::path::absolute(path).map_err(|e| format!("{at}: {}", e.kind()))?)
        .arg(format!("[{}]", serde_json::json!(key)));
    scrub_env(&mut cmd);
    let input = serde_json::json!(value.expose()).to_string().into_bytes();
    let (code, _) = capture(cmd, "sops", Some(input), 4096, MAX_BYTES as usize, DEADLINE)
        .map_err(|why| format!("{at}: {why}"))?;
    match code {
        0 => Ok(()),
        _ => Err(format!(
            "sops could not set `{key}` in {at} (exit {code}); it needs sops 3.13.3 and your own \
             age key"
        )),
    }
}

/// A store's tool never sees the tokens hoist writes with.
#[cfg(unix)]
fn scrub_env(cmd: &mut Command) {
    for name in super::OWN_CREDENTIALS {
        cmd.env_remove(name);
    }
}
