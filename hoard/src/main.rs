use std::io::{ErrorKind, IsTerminal, Write};

use clap::{Args, CommandFactory, Parser, Subcommand};
use hoard::config::{Config, ServeArgs, TokenPaths, drop_empty_hoard_env, reject_secret_flags};
use hoard::doctor::run_doctor;
use hoard::r2::prune::run_prune;
use hoard::redact::{redact, redacted};
use hoard::serve::{env_for, run_serve};
use hoard::standalone::{DetachArgs, StopArgs, detach, stop};
use hoard::vp::cli::{VpCommand, prepare};
use serde_json::{Map, Value};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "hoard",
    version,
    about = "CI cache server for Turborepo and Vite+"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the cache server until shutdown.
    Serve {
        #[command(flatten)]
        args: ServeArgs,
        #[command(flatten)]
        d: DetachArgs,
    },
    /// Print export lines for a running server.
    Env(TokenPaths),
    /// Shut down a running server, wait for its uploads, print the summary.
    Stop(StopArgs),
    /// Enforce max-size on R2 now.
    Prune(PruneArgs),
    /// Check storage credentials, bucket access and the R2 lifecycle rule.
    Doctor(DoctorArgs),
    /// Restore or save the Vite+ task-cache directory.
    #[command(subcommand)]
    Vp(VpCommand),
    /// Print a shell completion script.
    Completions {
        /// bash, elvish, fish, powershell or zsh.
        shell: clap_complete::Shell,
    },
}

#[derive(Args)]
struct PruneArgs {
    /// Ignore the 24 h throttle.
    #[arg(long)]
    force: bool,
    /// Print exactly one JSON object on stdout.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    serve: ServeArgs,
}

#[derive(Args)]
struct DoctorArgs {
    /// Print exactly one JSON object on stdout.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    serve: ServeArgs,
}

impl Command {
    /// The command name, when this run was asked for a JSON report.
    fn json_name(&self) -> Option<&'static str> {
        match self {
            Command::Prune(p) if p.json => Some("prune"),
            Command::Doctor(d) if d.json => Some("doctor"),
            _ => None,
        }
    }
}

/// The `--json` command asked for in raw argv, for failures before clap has parsed it.
fn json_in_argv() -> Option<&'static str> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let json = |a: &std::ffi::OsString| a == "--json" || a.to_string_lossy().starts_with("--json=");
    if !args.iter().any(json) {
        return None;
    }
    let first = args
        .iter()
        .find(|a| !a.to_string_lossy().starts_with('-'))?;
    ["doctor", "prune"].into_iter().find(|c| first == c)
}

/// The one object of `--json`, shaped like the other keelstack tools.
fn print_json(command: &str, exit_code: u8, mut body: Map<String, Value>, error: Option<String>) {
    body.insert("version".into(), 1.into());
    body.insert("command".into(), command.into());
    body.insert("ok".into(), (exit_code == 0).into());
    body.insert("exit_code".into(), exit_code.into());
    if let Some(error) = error {
        body.insert("error".into(), error.into());
    }
    println!("{}", Value::Object(body));
}

/// Prints a failure that happens before the command runs, and exits.
fn fail_early(message: &str) -> ! {
    eprintln!("error: {message}");
    if let Some(command) = json_in_argv() {
        print_json(command, 1, Map::new(), Some(message.to_string()));
    }
    std::process::exit(1);
}

fn main() {
    drop_empty_hoard_env();
    if let Err(e) = reject_secret_flags(std::env::args_os().skip(1)) {
        fail_early(&e);
    }
    // clap echoes bad arguments, which may hold a secret: refuse non-UTF-8 argv by position only.
    if let Some(i) = std::env::args_os()
        .skip(1)
        .position(|a| a.to_str().is_none())
    {
        fail_early(&format!("argument {} is not valid UTF-8", i + 1));
    }
    let cli = Cli::try_parse().unwrap_or_else(|e| {
        use clap::error::ErrorKind;
        let help = matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion);
        if let Some(command) = json_in_argv().filter(|_| !help) {
            let text = e.render().to_string();
            let first = text.lines().next().unwrap_or("usage error");
            let first = first.strip_prefix("error: ").unwrap_or(first);
            let _ = e.print();
            print_json(command, 2, Map::new(), Some(redact(first)));
            std::process::exit(2);
        }
        e.exit()
    });
    let json = cli.command.json_name();
    let mut body = Map::new();
    let result = run(cli, json.map(|_| &mut body));
    let (code, error) = match &result {
        Ok(()) => (0, None),
        Err(e) => {
            let message = redacted(e);
            eprintln!("error: {message}");
            let start_failed = e.is::<hoard::standalone::StartFailed>();
            (if start_failed { 3 } else { 1 }, Some(message))
        }
    };
    if let Some(command) = json {
        print_json(command, code, body, error);
    }
    std::process::exit(code.into());
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
}

/// `json` is set for a `--json` run: the command fills it instead of printing.
fn run(cli: Cli, json: Option<&mut Map<String, Value>>) -> anyhow::Result<()> {
    match cli.command {
        Command::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "hoard", &mut script);
            // A reader that stops early (`| head`) is not an error.
            match std::io::stdout().write_all(&script) {
                Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
                _ => Ok(()),
            }
        }
        Command::Env(paths) => {
            print!("{}", env_for(&paths)?);
            Ok(())
        }
        Command::Stop(a) => stop(&a),
        Command::Serve { args, d } => {
            let pack_ignored = args.storage == hoard::config::Storage::R2
                && args.pack == hoard::config::PackMode::On;
            let cfg = Config::try_from(args)?;
            if d.detach {
                return detach(&cfg, &d);
            }
            init_logging();
            if pack_ignored {
                tracing::info!(
                    "pack is ignored for storage=r2: R2 has no upload rate limit; artifacts are stored one by one"
                );
            }
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(run_serve(cfg))
        }
        Command::Prune(p) => {
            let cfg = Config::try_from(p.serve)?;
            init_logging();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(run_prune(&cfg, p.force, json))
        }
        Command::Doctor(d) => {
            let cfg = Config::try_from(d.serve)?;
            init_logging();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(run_doctor(&cfg, json))
        }
        Command::Vp(cmd) => {
            let job = prepare(cmd)?;
            init_logging();
            let line = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(job.run())?;
            println!("{line}");
            Ok(())
        }
    }
}
