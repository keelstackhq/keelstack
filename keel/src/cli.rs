use clap::{Args, CommandFactory, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "keel",
    version,
    about = "Bootstrap a repo with the keelstackhq tools"
)]
pub struct Cli {
    /// The repo checkout.
    #[arg(short = 'C', global = true, default_value = ".")]
    pub dir: PathBuf,
    /// Print exactly one JSON object.
    #[arg(long, global = true)]
    pub json: bool,
    /// Log subprocess calls to stderr.
    #[arg(short = 'v', long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
    /// `preflight::forced_cached`: the forced enforcement path, read once per run.
    #[arg(skip)]
    pub forced: std::cell::OnceCell<Option<(bool, &'static str)>>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run every step, stopping at the first one only a human can do.
    Up(UpArgs),
    /// Check every step and report what `up` would do; writes nothing.
    Plan(UpArgs),
    /// Check preflight and the remote health; writes nothing.
    Doctor,
    /// Move this repo to a keelstack release in one step: tools, splice, bosun pins, hoist, checks.
    Migrate(MigrateArgs),
    /// Check plan, visibility, token, admin, tools, sources and drift; writes nothing. Exit 5 on a block.
    Preflight,
    /// The owner's one command: runs `bosun owner setup` (gate App, signer, PR A approval).
    Owner(OwnerArgs),
    /// Print the shell completion script to stdout.
    Completions {
        /// The shell to complete for.
        shell: clap_complete::Shell,
    },
}

#[derive(Debug, Clone, Default, Args)]
pub struct OwnerArgs {
    /// Pass `--dry-run` to `bosun owner setup`: report, change nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Extra arguments, after `--`, passed through to `bosun owner setup`.
    #[arg(last = true)]
    pub extra: Vec<String>,
}

#[derive(Debug, Clone, Default, Args)]
pub struct MigrateArgs {
    /// The release to move to, X.Y.Z (default: keel's own version).
    #[arg(long, value_name = "X.Y.Z")]
    pub to: Option<String>,
    /// Report what would change; write nothing, install nothing globally, run no git command that
    /// writes. Tools that are not installed are fetched (checksums verified) into a temp cache.
    #[arg(long)]
    pub dry_run: bool,
    /// Push the branch and open ONE pull request with `gh` (keel never merges it).
    #[arg(long)]
    pub pr: bool,
    /// The ref to migrate from (default: `origin/<default branch>` after a fetch that must work).
    #[arg(long, value_name = "REF")]
    pub base: Option<String>,
    /// Also plan a bosun mode move (`bosun migrate --to MODE`); it opens its own PR, so keel only
    /// lists it as a step for after this PR merges.
    #[arg(long, value_name = "MODE", value_parser = ["gatekeeper", "steady", "booster", "autonomous"])]
    pub mode: Option<String>,
    /// Commit and push to this branch (cloud sessions) instead of keel's own `keel/migrate-vX`
    /// branch. Plain push, never forced; a rejected push fails.
    #[arg(long, value_name = "NAME")]
    pub branch: Option<String>,
    /// What to do with owned files edited or deleted on the base: `seed` moves local lines to the
    /// seed file (`<dir>/CLAUDE.md`) and restores the template, and excludes drifted channel
    /// files; `take` forces the template side; `keep` keeps the local side.
    #[arg(long, value_name = "MODE", default_value = "seed", value_parser = ["seed", "take", "keep"])]
    pub drift: String,
    /// Set by `keel up`: appended to the PR body (the pipeline steps and the owner line).
    #[arg(skip)]
    pub body_note: Option<String>,
}

#[derive(Debug, Clone, Default, Args)]
pub struct UpArgs {
    /// OWNER/NAME of the GitHub repo.
    #[arg(long)]
    pub repo: Option<String>,
    /// rust, ts, or a splice source.
    #[arg(long)]
    pub template: Option<String>,
    /// Git ref (tag, branch or sha) of the template; `rust`/`ts` default to the hull pin.
    #[arg(long)]
    pub template_ref: Option<String>,
    /// Splice pieces: ID or ID:NAME, comma separated.
    #[arg(long)]
    pub pieces: Option<String>,
    /// A bosun plan file to import.
    #[arg(long)]
    pub plan: Option<String>,
    /// Seconds a GitHub App gate polls before it returns exit 5.
    #[arg(long, default_value_t = 300)]
    pub wait: u64,
    /// Read the PAT for the token step from stdin.
    #[arg(long)]
    pub token_stdin: bool,
    /// Record a human step as done: `agent-env` (the cloud setup script is attached), `dns` (the
    /// DNS records were added by hand; stores the host) or `backup` (the bucket was created by
    /// hand; stores the fly app). Repeatable.
    #[arg(long = "confirm", value_name = "STEP")]
    pub confirm: Vec<String>,
    /// Upgrade path only: the release to move to, X.Y.Z (default: keel's own version).
    #[arg(long, value_name = "X.Y.Z")]
    pub to: Option<String>,
    /// Upgrade path only: the bosun mode to move to (default `autonomous`).
    #[arg(long, value_name = "MODE", value_parser = ["gatekeeper", "steady", "booster", "autonomous"])]
    pub mode: Option<String>,
    /// Upgrade path only: commit and push to this branch (cloud sessions) instead of
    /// `keel/migrate-vX`, and open no PR. Plain push, never forced.
    #[arg(long, value_name = "NAME")]
    pub branch: Option<String>,
    /// Force the bootstrap path even when `.splice/lock.toml` exists.
    #[arg(long, conflicts_with = "existing")]
    pub new: bool,
    /// Force the upgrade path (an existing keelstack repo); fails when `.splice/lock.toml` is absent.
    #[arg(long, conflicts_with = "new")]
    pub existing: bool,
    /// Upgrade path only: report what would change; write, push and advance nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Force the path and skip the owner-plan read (a cloud session cannot read it): `local` is
    /// the free-private path (D-032), `github` the GitHub-gate path. Default: a repo whose
    /// `.bosun/bosun.toml` has `[ci] enforcement = "local"` takes the local path; else the plan decides.
    #[arg(long, value_name = "PATH", value_parser = ["local", "github"])]
    pub enforcement: Option<String>,
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Command::Up(_) => "up",
            Command::Plan(_) => "plan",
            Command::Doctor => "doctor",
            Command::Migrate(_) => "migrate",
            Command::Preflight => "preflight",
            Command::Owner(_) => "owner",
            Command::Completions { .. } => "completions",
        }
    }
}

/// The completion script of `shell`.
pub fn completions(shell: clap_complete::Shell) -> String {
    let mut out = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "keel", &mut out);
    String::from_utf8_lossy(&out).into_owned()
}
