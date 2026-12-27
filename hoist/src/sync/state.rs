//! The state of `hoist sync` (spec §19.4): what this computer pushed, so a plan can tell a changed
//! value from an unchanged one though no provider gives a secret back. It holds a keyed hash of each
//! value, never the value. Losing the file is safe: the next apply writes every secret once more.

use crate::auth::Secret;
use crate::error::HoistError;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// One pushed secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// HMAC-SHA256 of the value, keyed with the file's random key. Empty: a write was not
    /// confirmed, so the value is unknown.
    pub hash: String,
    /// What the provider said about the stored secret right after the write (GitHub's
    /// `updated_at`, Fly's digest); it changes when someone else writes the secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    /// When it was pushed (RFC 3339).
    pub at: String,
}

impl Entry {
    /// Before a write of a secret that has the entry `old`, or none and is at the provider or not
    /// (`there`): hoist must not forget it, and must not take a stranger's secret for its own.
    pub fn pending(old: Option<&Entry>, there: bool, at: &str) -> Entry {
        Entry {
            hash: String::new(),
            marker: match old {
                Some(e) => e.marker.clone(),
                None => there.then(|| NOT_OURS.to_string()),
            },
            at: old.map_or(at, |e| &e.at).to_string(),
        }
    }

    pub fn confirmed(&self) -> bool {
        !self.hash.is_empty()
    }
}

/// A marker no provider sends: the secret was there before hoist's first, unconfirmed write.
const NOT_OURS: &str = "not-ours";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetState {
    #[serde(default)]
    pub secrets: BTreeMap<String, Entry>,
    /// Fly: values are stored that the machines may not run yet.
    #[serde(default)]
    pub staged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    version: u32,
    key: String,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetState>,
}

fn io(path: &Path, what: &str, e: impl std::fmt::Display) -> HoistError {
    HoistError::Io(format!(
        "cannot {what} the sync state {}: {e}",
        path.display()
    ))
}

/// The state file of the sync file `config`: `$XDG_STATE_HOME/hoist/sync/<folder>-<hash>.json`,
/// else under `~/.local/state`. One per path, so two checkouts never share one.
pub fn path_for(config: &Path) -> Result<PathBuf, HoistError> {
    let dir = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = dir("XDG_STATE_HOME")
        .or_else(|| dir("HOME").map(|h| h.join(".local/state")))
        .or_else(|| dir("LOCALAPPDATA"))
        .ok_or_else(|| {
            HoistError::Usage("no place for the sync state: set HOME or XDG_STATE_HOME".into())
        })?;
    let real = std::fs::canonicalize(config).map_err(|e| io(config, "locate", e.kind()))?;
    let hash = ring::digest::digest(&ring::digest::SHA256, real.as_os_str().as_encoded_bytes());
    let hash: String = hash.as_ref()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let folder: String = real
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(40)
        .collect();
    Ok(base
        .join("hoist/sync")
        .join(format!("{folder}-{hash}.json")))
}

impl State {
    pub fn new() -> Result<State, HoistError> {
        let mut key = [0u8; 32];
        SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| HoistError::Io("the system gives no randomness".into()))?;
        Ok(State {
            version: 1,
            key: STANDARD.encode(key),
            targets: BTreeMap::new(),
        })
    }

    /// The state at `path`, a new one when there is no file. A damaged file is an error.
    pub fn load(path: &Path) -> Result<State, HoistError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return State::new(),
            Err(e) => return Err(io(path, "read", e.kind())),
        };
        let state: State = serde_json::from_str(&text).map_err(|_| {
            io(
                path,
                "read",
                "not a state file of this hoist; delete it to start over (every secret is then \
                 written once more)",
            )
        })?;
        match state.version == 1 && state.raw_key().is_some() {
            true => Ok(state),
            false => Err(io(
                path,
                "read",
                "unknown version or key; delete it to start over",
            )),
        }
    }

    fn raw_key(&self) -> Option<Vec<u8>> {
        STANDARD.decode(&self.key).ok().filter(|k| k.len() == 32)
    }

    /// The keyed hash of `value` as secret `name` of `target`: equal values in two places differ.
    pub fn hash(&self, target: &str, name: &str, value: &Secret) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.raw_key().unwrap_or_default());
        let mut ctx = hmac::Context::with_key(&key);
        for part in [target, name] {
            ctx.update(&(part.len() as u64).to_be_bytes());
            ctx.update(part.as_bytes());
        }
        ctx.update(value.expose().as_bytes());
        let tag = ctx.sign();
        tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn save(&self, path: &Path) -> Result<(), HoistError> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| io(path, "write", e.kind()))?;
        let text = serde_json::to_string_pretty(self).expect("state serializes");
        replace(path, &text, None).map_err(|e| io(path, "write", e.kind()))
    }
}

/// Write a new file in a folder next to `path`, then rename it over `path`: a crash leaves the old or the new
/// file. Only you can read it, unless `mode` says otherwise.
pub(super) fn replace(
    path: &Path,
    text: &str,
    mode: Option<std::fs::Permissions>,
) -> std::io::Result<()> {
    let mut random = [0u8; 8];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| std::io::Error::other("no randomness"))?;
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    // git ignores the folder whatever .gitignore says about `path`: a crash may leave it behind.
    let folder = path.with_file_name(format!(".hoist-tmp-{hex}"));
    let tmp = folder.join("new");
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&folder)?;
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let ignored = std::fs::write(folder.join(".gitignore"), "*\n");
    let done = ignored.and_then(|()| open.open(&tmp)).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        if let Some(mode) = mode {
            f.set_permissions(mode)?;
        }
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    });
    let _ = std::fs::remove_dir_all(&folder);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_round_trips_is_private_and_holds_no_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b.json");
        let mut s = State::load(&path).unwrap();
        let value = Secret::from("hunter2");
        let hash = s.hash("fly/a", "A", &value);
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, s.hash("fly/b", "A", &value));
        assert_ne!(hash, s.hash("fly/a", "A", &Secret::from("other")));
        assert_ne!(hash, State::new().unwrap().hash("fly/a", "A", &value));
        s.targets.entry("fly/a".into()).or_default().secrets.insert(
            "A".into(),
            Entry {
                hash,
                marker: None,
                at: "2026-12-26T00:00:00Z".into(),
            },
        );
        s.save(&path).unwrap();
        s.save(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), s);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("hunter2"));
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(&path, "{}").unwrap();
        let err = State::load(&path).unwrap_err().to_string();
        assert!(err.contains("delete it to start over"), "{err}");
    }
}
