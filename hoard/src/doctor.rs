//! `hoard doctor`: checks the configured storage and prints one line per check.
//! The GitHub cache is only checked for its environment; nothing is written there.

use anyhow::bail;
use bytes::Bytes;
use futures::TryStreamExt;
use serde_json::{Map, Value, json};

use crate::config::{Config, LifecycleMode, Storage};
use crate::envelope::Header;
use crate::r2::lifecycle::{ensure_lifecycle, r2_client, rule_id};
use crate::redact::redacted;
use crate::serve::storage_layout;
use crate::store::{GetOutcome, PutOutcome, Store, build_operator};

const BODY: &[u8] = b"hoard doctor round-trip";

/// Runs every check; fails if any check failed. Prints `✓ ...` or `✗ ...` (with the fix) to
/// stdout, or with `json` prints nothing and adds `checks` to it. The lifecycle rule is only
/// verified, never written.
pub async fn run_doctor(cfg: &Config, json: Option<&mut Map<String, Value>>) -> anyhow::Result<()> {
    let mut checks = Checks {
        print: json.is_none(),
        list: Vec::new(),
    };
    let result = run_checks(cfg, &mut checks).await;
    if let Some(json) = json {
        json.insert("checks".into(), Value::Array(checks.list));
    }
    result
}

/// The results so far; `print` is the text mode.
struct Checks {
    print: bool,
    list: Vec<Value>,
}

impl Checks {
    fn pass(&mut self, name: &str, line: &str) {
        if self.print {
            println!("✓ {line}");
        }
        self.list.push(json!({"name": name, "ok": true}));
    }

    fn fail(&mut self, name: &str, label: &str, error: &anyhow::Error) {
        let error = redacted(error);
        if self.print {
            println!("✗ {label}: {error}");
        }
        self.list
            .push(json!({"name": name, "ok": false, "error": error}));
    }
}

async fn run_checks(cfg: &Config, checks: &mut Checks) -> anyhow::Result<()> {
    if cfg.storage == Storage::Github {
        return github_doctor(cfg, checks);
    }
    let (prefix, _) = storage_layout(cfg)?;
    let mut failed = 0;
    if let (Storage::R2, Some(r2)) = (cfg.storage, &cfg.r2) {
        let id = rule_id(&r2.prefix);
        let client = r2_client(&r2.endpoint(), &r2.access_key_id, &r2.secret_access_key);
        let days = cfg.max_age_days;
        match ensure_lifecycle(&client, &r2.bucket, &r2.prefix, days, LifecycleMode::Verify).await {
            Ok(_) => checks.pass(
                &format!("lifecycle rule {id}"),
                &format!("lifecycle rule {id} ({days} days)"),
            ),
            Err(e) => {
                failed += 1;
                let name = format!("lifecycle rule {id}");
                checks.fail(&name, &name, &e.into());
            }
        }
    }
    let key = format!("{prefix}_hoard/doctor");
    match round_trip(cfg, &key).await {
        Ok(()) => checks.pass("bucket read/write", "bucket read/write"),
        Err(e) => {
            failed += 1;
            checks.fail(
                "bucket read/write",
                &format!("bucket read/write ({key})"),
                &e,
            );
        }
    }
    if failed > 0 {
        bail!("{failed} doctor check(s) failed; see above");
    }
    Ok(())
}

/// GitHub cache: checks the Actions environment and that the operator builds. Never writes:
/// cache entries are immutable and count against the repository's quota.
fn github_doctor(cfg: &Config, checks: &mut Checks) -> anyhow::Result<()> {
    let name = "GitHub cache environment";
    match build_operator(cfg) {
        Ok(_) => {
            checks.pass(name, name);
            Ok(())
        }
        Err(e) => {
            checks.fail(name, name, &e);
            bail!("1 doctor check(s) failed; see above");
        }
    }
}

/// Puts a small envelope at `key`, reads it back, compares, and deletes it.
async fn round_trip(cfg: &Config, key: &str) -> anyhow::Result<()> {
    let store = Store::new(build_operator(cfg)?);
    // A previous run may have left the object behind; keys are immutable, so start clean.
    store.delete(key).await?;
    let header = Header {
        v: 1,
        duration_ms: None,
        tag: None,
        size: BODY.len() as u64,
        hash: None,
    };
    let body = futures::stream::iter([Ok(Bytes::from_static(BODY))]);
    if store.put(key, &header, body).await? != PutOutcome::Created {
        bail!("write was not stored (another doctor running?)");
    }
    let got = match store.get(key).await? {
        GetOutcome::Hit(_, body) => body.try_collect::<Vec<Bytes>>().await?.concat(),
        GetOutcome::Miss => bail!("object missing right after the write"),
        GetOutcome::Corrupt => bail!("object corrupt right after the write"),
    };
    store.delete(key).await?;
    if got != BODY {
        bail!(
            "read back {} bytes that differ from what was written",
            got.len()
        );
    }
    Ok(())
}
