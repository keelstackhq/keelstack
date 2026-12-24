//! `hoist fleet plan|rollout`: build the report (spec §18.4) and the real [`Host`].

use super::model::{CellsFile, FILE, valid_digest};
use super::rollout::{self, Host, Opts, Output, State};
use crate::error::HoistError;
use crate::report::{Action, Item, Report, Verify};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(20);
/// How long output is still read after the command ended: a child of it may keep the pipe open.
const DRAIN: Duration = Duration::from_secs(1);
/// How long a signalled command has to clean up (flyctl releases its machine leases).
#[cfg(unix)]
const GRACE: Duration = Duration::from_secs(5);

/// One pipe, read on its own thread so hoist never blocks on it.
struct Pipe {
    text: Arc<Mutex<Vec<u8>>>,
    reader: JoinHandle<()>,
}

impl Pipe {
    fn read(from: Option<impl Read + Send + 'static>) -> Pipe {
        let text = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&text);
        let reader = std::thread::spawn(move || {
            let Some(mut from) = from else { return };
            let mut buf = [0; 8192];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                sink.lock()
                    .expect("no panic holds it")
                    .extend_from_slice(&buf[..n]);
            }
        });
        Pipe { text, reader }
    }

    fn take(self, until: Instant) -> String {
        while !self.reader.is_finished() && Instant::now() < until {
            std::thread::sleep(POLL);
        }
        String::from_utf8_lossy(&self.text.lock().expect("no panic holds it")).into_owned()
    }
}

/// The command leads its own process group, so the deadline reaches everything it started.
#[cfg(unix)]
fn own_group(cmd: &mut Command) {
    std::os::unix::process::CommandExt::process_group(cmd, 0);
}
#[cfg(not(unix))]
fn own_group(_: &mut Command) {}

#[cfg(unix)]
fn kill_group(child: &mut Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    // An error means the group is already gone.
    let _ = kill_process_group(Pid::from_child(child), Signal::KILL);
}

/// Sends `signal` to the group, gives the command [`GRACE`] to end, then kills what is left.
#[cfg(unix)]
fn end_group(child: &mut Child, signal: rustix::process::Signal) {
    use rustix::process::{Pid, kill_process_group};
    let _ = kill_process_group(Pid::from_child(child), signal);
    let sent = Instant::now();
    while matches!(child.try_wait(), Ok(None)) && sent.elapsed() < GRACE {
        std::thread::sleep(POLL);
    }
    kill_group(child);
}

#[cfg(unix)]
fn expire(child: &mut Child) {
    end_group(child, rustix::process::Signal::TERM);
}
#[cfg(not(unix))]
fn expire(child: &mut Child) {
    let _ = child.kill();
}

/// Ctrl-C and CI cancellation no longer reach a command in its own group: while one runs,
/// hoist passes SIGINT and SIGTERM on, kills what is left and then ends as the signal would.
#[cfg(unix)]
mod signals {
    use super::{Child, end_group};
    use rustix::process::Signal;
    use signal_hook::consts::{SIGINT, SIGTERM};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, LazyLock};

    struct Flags {
        /// No command runs: a signal ends hoist at once.
        idle: Arc<AtomicBool>,
        got: Arc<AtomicUsize>,
    }

    static FLAGS: LazyLock<Flags> = LazyLock::new(|| {
        let idle = Arc::new(AtomicBool::new(true));
        let got = Arc::new(AtomicUsize::new(0));
        for sig in [SIGINT, SIGTERM] {
            // Registration fails only for signals that cannot be caught.
            let _ = signal_hook::flag::register_conditional_default(sig, Arc::clone(&idle));
            let _ = signal_hook::flag::register_usize(sig, Arc::clone(&got), sig as usize);
        }
        Flags { idle, got }
    });

    /// While it lives, a signal is recorded for the running command; dropping it (also on an
    /// early return) lets signals end hoist at once again.
    pub struct Watch;

    impl Drop for Watch {
        fn drop(&mut self) {
            FLAGS.idle.store(true, Ordering::SeqCst);
        }
    }

    pub fn watch() -> Watch {
        FLAGS.idle.store(false, Ordering::SeqCst);
        Watch
    }

    pub fn unwatch(watch: Watch, child: &mut Child) {
        drop(watch);
        pass_on(child);
    }

    /// Returns only when no signal arrived.
    pub fn pass_on(child: &mut Child) {
        let sig = FLAGS.got.load(Ordering::SeqCst) as i32;
        let signal = match sig {
            SIGINT => Signal::INT,
            SIGTERM => Signal::TERM,
            _ => return,
        };
        end_group(child, signal);
        let _ = signal_hook::low_level::emulate_default_handler(sig);
        std::process::exit(128 + sig);
    }
}
#[cfg(not(unix))]
mod signals {
    pub struct Watch;
    pub fn watch() -> Watch {
        Watch
    }
    pub fn unwatch(_: Watch, _: &mut super::Child) {}
    pub fn pass_on(_: &mut super::Child) {}
}

/// Subprocesses with the caller's environment (deploys run under `sops exec-env`, D-032);
/// stdin closed. Health GETs are anonymous.
pub struct SystemHost;

impl Host for SystemHost {
    fn run(&self, argv: &[String], dir: &Path, deadline: Duration) -> Result<Output, String> {
        let failed = |e: std::io::Error| format!("cannot run `{}`: {}", argv[0], e.kind());
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_group(&mut cmd);
        let watch = signals::watch();
        let mut child = cmd.spawn().map_err(failed)?;
        let stdout = Pipe::read(child.stdout.take());
        let stderr = Pipe::read(child.stderr.take());
        let started = Instant::now();
        let mut timed_out = None;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(failed)? {
                break status;
            }
            signals::pass_on(&mut child);
            if started.elapsed() >= deadline {
                timed_out = Some(deadline);
                expire(&mut child);
                break child.wait().map_err(failed)?;
            }
            std::thread::sleep(POLL);
        };
        signals::unwatch(watch, &mut child);
        let until = Instant::now() + DRAIN;
        Ok(Output {
            code: status.code().unwrap_or(-1),
            stdout: stdout.take(until),
            stderr: stderr.take(until),
            timed_out,
        })
    }
    fn get(&self, url: &str) -> Result<(u16, String), String> {
        crate::http::fetch(url)
    }
    fn sleep(&self, secs: u64) {
        std::thread::sleep(Duration::from_secs(secs));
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str, dir: &Path, deadline: Duration) -> Output {
        let argv = ["sh", "-c", script].map(String::from);
        SystemHost.run(&argv, dir, deadline).unwrap()
    }

    #[test]
    fn the_deadline_kills_the_whole_process_group() {
        let d = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let out = sh(
            "echo begun; (sleep 1; touch survived) & wait",
            d.path(),
            Duration::from_millis(200),
        );
        assert_eq!(out.timed_out, Some(Duration::from_millis(200)));
        assert_eq!(out.stdout, "begun\n");
        assert!(started.elapsed() < Duration::from_millis(900));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(!d.path().join("survived").exists(), "grandchild lived on");
    }

    #[test]
    fn a_grandchild_holding_the_pipe_does_not_hang_the_read() {
        let started = Instant::now();
        let out = sh(
            "echo hi; sleep 5 &",
            Path::new("."),
            Duration::from_secs(10),
        );
        assert_eq!(out.timed_out, None);
        assert_eq!((out.code, out.stdout.as_str()), (0, "hi\n"));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn the_deadline_sends_sigterm_first_so_the_command_can_clean_up() {
        let d = tempfile::tempdir().unwrap();
        let out = sh(
            "trap 'echo released; exit 0' TERM; sleep 30 & wait",
            d.path(),
            Duration::from_millis(200),
        );
        assert_eq!(out.timed_out, Some(Duration::from_millis(200)));
        assert_eq!(out.stdout, "released\n");
    }

    #[test]
    fn a_command_ignoring_sigterm_is_killed_after_the_grace() {
        let started = Instant::now();
        let out = sh(
            "trap '' TERM; sleep 30",
            Path::new("."),
            Duration::from_millis(200),
        );
        assert_eq!(out.timed_out, Some(Duration::from_millis(200)));
        assert_ne!(out.code, 0);
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    /// Signal handlers are process wide, so the check runs in a copy of this test binary.
    #[test]
    fn a_failed_spawn_leaves_sigterm_working() {
        use std::os::unix::process::ExitStatusExt;
        const CHILD: &str = "HOIST_TEST_FAILED_SPAWN";
        if std::env::var_os(CHILD).is_some() {
            let argv = ["/nonexistent/command".to_string()];
            let run = SystemHost.run(&argv, Path::new("."), Duration::from_secs(1));
            assert!(run.is_err());
            let me = rustix::process::getpid();
            rustix::process::kill_process(me, rustix::process::Signal::TERM).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            return;
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fleet::run::tests::a_failed_spawn_leaves_sigterm_working",
            ])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(15), "SIGTERM was ignored: {status}");
    }
}
