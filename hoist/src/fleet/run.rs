//! `hoist fleet plan|rollout`: build the report (spec §18.4) and the real [`Host`].

use super::model::{CellsFile, FILE, valid_digest};
use super::rollout::{self, Host, Opts, Output, State};
use crate::error::HoistError;
use crate::report::{Action, Item, Report, Verify};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Subprocesses with the caller's environment (deploys run under `sops exec-env`, D-032);
/// stdin closed. Health GETs are anonymous.
pub struct SystemHost;

impl Host for SystemHost {
    fn run(&self, argv: &[String], dir: &Path) -> Result<Output, String> {
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run `{}`: {}", argv[0], e.kind()))?;
        Ok(Output {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
    fn get(&self, url: &str) -> Result<(u16, String), String> {
        crate::http::fetch(url)
    }
    fn sleep(&self, secs: u64) {
        std::thread::sleep(std::time::Duration::from_secs(secs));
    }
}

pub struct Args<'a> {
    pub digest: &'a str,
    pub file: Option<&'a Path>,
    pub rollback_wave: bool,
}

fn item(cell: &str, action: Action, reason: String, verify: Option<Verify>) -> Item {
    Item {
        area: "fleet".into(),
        kind: "cell".into(),
        key: cell.into(),
        action,
        reason,
        source: FILE.into(),
        verify,
    }
}

fn load(dir: &Path, a: &Args) -> Result<CellsFile, HoistError> {
    if !valid_digest(a.digest) {
        return Err(HoistError::Usage(format!(
            "--digest must be `sha256:` and 64 lowercase hex characters, not `{}`",
            a.digest
        )));
    }
    let path: PathBuf = a.file.map_or_else(
        || dir.join(FILE),
        |f| {
            if f.is_absolute() {
                f.to_path_buf()
            } else {
                dir.join(f)
            }
        },
    );
    CellsFile::load(&path)
}

fn report(command: &str, items: Vec<Item>, exit_code: i32, hint: Option<String>) -> Report {
    Report {
        command: command.into(),
        items,
        human_steps: Vec::new(),
        exit_code,
        text: None,
        hint: hint.map(String::into_boxed_str),
    }
}

/// Read-only dry run: validates the file and lists what a rollout would do; runs nothing.
pub fn plan(dir: &Path, a: &Args, fly: &str) -> Result<Report, HoistError> {
    let file = load(dir, a)?;
    let opts = Opts {
        digest: a.digest,
        rollback_wave: a.rollback_wave,
        dir,
        fly,
    };
    let items = file
        .ordered()
        .into_iter()
        .map(|c| {
            let argv = rollout::deploy_argv(&file, &opts, c);
            let reason = format!(
                "wave {}: run `{}`, then GET {} until healthy within {}s{}",
                c.wave,
                argv.join(" "),
                c.health_url,
                c.timeout(),
                if c.health_contains.is_some() {
                    " and on the new digest"
                } else {
                    ""
                },
            );
            item(&c.name, Action::Update, reason, None)
        })
        .collect();
    Ok(report("fleet plan", items, 0, None))
}

pub fn run_rollout(dir: &Path, a: &Args, host: &dyn Host, fly: &str) -> Result<Report, HoistError> {
    let file = load(dir, a)?;
    let opts = Opts {
        digest: a.digest,
        rollback_wave: a.rollback_wave,
        dir,
        fly,
    };
    let results = rollout::rollout(&file, host, &opts);
    let mut failed_at = None;
    let items = results
        .iter()
        .map(|r| {
            let wave = &r.wave;
            match &r.state {
                State::Done(d) => item(
                    &r.cell,
                    Action::Ok,
                    format!("wave {wave}: deployed {}", a.digest),
                    Some(Verify {
                        ok: true,
                        detail: d.clone(),
                    }),
                ),
                State::Failed { reason, rollback } => {
                    failed_at = Some(r.cell.clone());
                    item(
                        &r.cell,
                        Action::Drift,
                        format!("wave {wave}: {reason}; {rollback}"),
                        Some(Verify {
                            ok: false,
                            detail: reason.clone(),
                        }),
                    )
                }
                State::WaveRolledBack(m) => item(
                    &r.cell,
                    Action::Drift,
                    format!("wave {wave}: healthy, then {m} (--rollback-wave)"),
                    None,
                ),
                State::Skipped => item(
                    &r.cell,
                    Action::Pending,
                    format!("wave {wave}: not started, the rollout stopped"),
                    None,
                ),
            }
        })
        .collect();
    let hint = failed_at.as_ref().map(|c| {
        format!("hoist fleet: stopped at `{c}`; cells of earlier waves keep the new digest. Fix it, then run the same command again.\n")
    });
    Ok(report(
        "fleet rollout",
        items,
        i32::from(failed_at.is_some()),
        hint,
    ))
}
