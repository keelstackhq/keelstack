use clap::{Parser, Subcommand, ValueEnum};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum Area {
    Github,
    Cloudflare,
    /// npm trusted publishers and first publishes.
    Npm,
    /// crates.io trusted publishers and first publishes.
    Crates,
    /// The release environment and the release workflow.
    Release,
}

/// Areas of `hoist org` (`--area`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum OrgArea {
    Github,
    Cloudflare,
    Npm,
    Crates,
    SearchConsole,
    Fly,
}

#[derive(Debug, Subcommand)]
pub enum OrgCommand {
    /// Diff org.toml against the live org, GET only, exit 0
    Plan {
        #[command(flatten)]
        args: OrgArgs,
    },
    /// Plan plus the exit policy of `check`; GET only
    Check {
        #[command(flatten)]
        args: OrgArgs,
    },
    /// Write the planned org changes, then re-read; asks for confirmation unless --yes
    Apply {
        #[command(flatten)]
        args: OrgArgs,
        /// Do not ask for confirmation (required in non-interactive runs)
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, clap::Args)]
pub struct SyncArgs {
    /// The sync file (default: sync.toml in -C DIR)
    #[arg(long, value_name = "PATH")]
    pub file: Option<PathBuf>,
    /// Only this target: its id (`fly/my-app`) or a type (`github`, `cloudflare`, `fly`)
    /// (repeatable)
    #[arg(long, value_name = "ID")]
    pub target: Vec<String>,
}

/// `hoist sync` (spec §19): the resources and secrets of `sync.toml` at GitHub, Cloudflare and
/// Fly.io.
#[derive(Debug, Subcommand)]
pub enum SyncCommand {
    /// Show which resources and secrets would be created, updated or deleted; GET only, exit 0
    Plan {
        #[command(flatten)]
        args: SyncArgs,
    },
    /// Plan with an exit code: 1 when something differs; GET only
    Check {
        #[command(flatten)]
        args: SyncArgs,
    },
    /// Create the missing resources and write the secrets; asks for confirmation unless --yes
    Apply {
        #[command(flatten)]
        args: SyncArgs,
        /// Do not ask for confirmation (required in non-interactive runs)
        #[arg(long)]
        yes: bool,
        /// Also delete secrets hoist pushed that sync.toml no longer lists
        #[arg(long)]
        prune: bool,
    },
    /// Give secrets a new value, in their store and everywhere sync.toml uses them
    Rotate {
        /// A secret's name, its `store/key`, or an R2 bucket's `credentials` (never a value)
        #[arg(value_name = "NAME")]
        names: Vec<String>,
        /// The sync file (default: sync.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Read the new value from stdin instead of a hidden prompt (one secret, with --yes)
        #[arg(long, requires = "yes")]
        stdin: bool,
        /// Do not ask for confirmation (required in non-interactive runs)
        #[arg(long)]
        yes: bool,
    },
    /// List what already exists at the providers and is not in sync.toml; GET only. In
    /// `projects/<name>/sync.toml` it leaves out what another project has
    Import {
        #[command(flatten)]
        args: SyncArgs,
        /// Only Cloudflare and Fly.io names that contain TEXT, in any case (repeatable; default in
        /// `projects/<name>/`: that name; "" for all)
        #[arg(long = "match", value_name = "TEXT")]
        matching: Vec<String>,
        /// The project's GitHub repo, written into a new sync.toml
        #[arg(long, value_name = "OWNER/NAME")]
        repo: Option<String>,
        /// The Fly.io organization to look in (repeatable; default: those in sync.toml, else
        /// `personal`)
        #[arg(long, value_name = "SLUG")]
        fly_org: Vec<String>,
        /// Add it to sync.toml
        #[arg(long)]
        write: bool,
    },
    /// All projects of a central repo (`projects/*/sync.toml` in -C DIR) as one Markdown page: what
    /// each has, and what no project has; GET only, exit 1 when there is something to do
    Overview {
        /// Also look in this Fly.io organization (repeatable; always: those in the files, else
        /// `personal`)
        #[arg(long, value_name = "SLUG")]
        fly_org: Vec<String>,
        /// Write it to INVENTORY.md in -C DIR
        #[arg(long)]
        write: bool,
    },
}

/// `hoist fleet` (spec §18): roll one image digest over the cells of `cells.toml`.
#[derive(Debug, Subcommand)]
pub enum FleetCommand {
    /// Dry run: validate cells.toml and list the waves and commands; runs nothing
    Plan {
        /// The image digest, `sha256:<64 hex>`
        #[arg(long, value_name = "sha256:...")]
        digest: String,
        /// The cells file (default: cells.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },
    /// Deploy the digest wave by wave; health-gate each cell; stop and roll back on the first failure
    Rollout {
        /// The image digest, `sha256:<64 hex>`
        #[arg(long, value_name = "sha256:...")]
        digest: String,
        /// The cells file (default: cells.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// On failure also roll back the healthy cells of the failed cell's wave
        #[arg(long)]
        rollback_wave: bool,
    },
}

/// `hoist system` (spec §17): system.toml, the repo's external systems and credentials.
#[derive(Debug, Subcommand)]
pub enum SystemCommand {
    /// Draft system.toml from workflows, hoist.toml, secrets.toml, access.toml, org.toml and
    /// keel.toml; writes only when absent
    Init {
        /// Print the draft on stdout and write nothing
        #[arg(long)]
        print: bool,
    },
    /// Check system.toml against the repo (offline): undeclared, unused, expiring, metadata
    Check {
        /// The system file (default: system.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Also ask each provider (GET only); providers without a probe are `unknown`
        #[arg(long)]
        live: bool,
    },
    /// Record when, how and by whom a credential was created and when it expires (edits
    /// system.toml in place; no HTTP, never commits)
    Stamp {
        /// The credential id
        id: String,
        /// Creation day, YYYY-MM-DD
        #[arg(long, value_name = "YYYY-MM-DD")]
        created: String,
        /// Expiry day, YYYY-MM-DD, or `never`
        #[arg(long, value_name = "YYYY-MM-DD|never")]
        expires: Option<String>,
        /// Who created it (`created_by`)
        #[arg(long, value_name = "WHO")]
        by: Option<String>,
        /// How it was created (`created_via`)
        #[arg(long, value_name = "TEXT")]
        via: Option<String>,
        /// The provider's id for it (`provider_ref`; never a value)
        #[arg(long = "ref", value_name = "PROVIDER_REF")]
        provider_ref: Option<String>,
        /// The system file (default: system.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },
    /// Render SYSTEM.md from system.toml on stdout
    Explain {
        /// The system file (default: system.toml in -C DIR)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// The catalog of alternatives (default: HOIST_CATALOG, else catalog.toml next to system.toml)
        #[arg(long, value_name = "PATH")]
        catalog: Option<PathBuf>,
        /// Write SYSTEM.md next to system.toml
        #[arg(long)]
        write: bool,
        /// Exit 1 when SYSTEM.md is missing or stale
        #[arg(long)]
        check: bool,
    },
}

#[derive(Debug, clap::Args)]
pub struct OrgArgs {
    /// The org file (default: org.toml in -C DIR)
    #[arg(long, value_name = "PATH")]
    pub file: Option<PathBuf>,
    /// Limit to an area (repeatable)
    #[arg(long, value_enum)]
    pub area: Vec<OrgArea>,
}

#[derive(Debug, Parser)]
#[command(
    name = "hoist",
    version,
    about = "Provision and verify a repo's GitHub and Cloudflare setup"
)]
pub struct Cli {
    /// Run as if started in this directory
    #[arg(short = 'C', global = true, value_name = "DIR")]
    pub dir: Option<PathBuf>,
    /// Print exactly one JSON object on stdout
    #[arg(long, global = true)]
    pub json: bool,
    /// Disable colored output
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Log more to stderr
    #[arg(short = 'v', long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show the desired model and the file each item came from
    Explain,
    /// Diff desired against live state, no writes
    Plan {
        /// Preview `apply --adopt`: keep stricter live settings
        #[arg(long)]
        adopt: bool,
        /// Limit to an area (repeatable)
        #[arg(long, value_enum)]
        area: Vec<Area>,
    },
    /// Write the planned changes, then verify; asks for confirmation unless --yes
    Apply {
        /// Do not ask for confirmation (required in non-interactive runs)
        #[arg(long)]
        yes: bool,
        /// Also revoke this repo's stale hoist-minted Cloudflare tokens
        #[arg(long)]
        prune: bool,
        /// Adopt an existing repo: only add, never remove or loosen a rule, check or setting
        #[arg(long)]
        adopt: bool,
        /// Limit to an area (repeatable)
        #[arg(long, value_enum)]
        area: Vec<Area>,
        /// Where a new R2 token's credentials go: `gh-env:<environment>` or `fly:<app>`
        #[arg(long, value_name = "SINK")]
        secrets_to: Option<String>,
        /// Print a new R2 token's credentials as NAME=value lines on stdout (a pipe only, never
        /// with --json); the report goes to stderr
        #[arg(long)]
        emit_secrets: bool,
    },
    /// Plan plus verification, read-only; exit 1 on drift
    Check {
        /// Check as `apply --adopt` left it: stricter live settings are in line
        #[arg(long)]
        adopt: bool,
        /// Limit to an area (repeatable)
        #[arg(long, value_enum)]
        area: Vec<Area>,
    },
    /// Derive hoist.toml overrides from the live state; exit 1 when there are some
    Import {
        /// Write the overrides into the hoist.toml files (comments and other keys kept)
        #[arg(long)]
        write: bool,
        /// Limit to an area (repeatable)
        #[arg(long, value_enum)]
        area: Vec<Area>,
    },
    /// Check the permissions each token has against what it needs
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Add changesets (`.changeset/*.md`) and set the folder up
    Changeset {
        #[command(subcommand)]
        command: ChangesetCommand,
    },
    /// Write `.github/workflows/release.yml`, and `ci.yml` when the repo has no `ci-ok` gate
    Init {
        /// Full commit SHA of hoist's release tag (default: looked up on GitHub)
        #[arg(long)]
        sha: Option<String>,
        /// Replace a file edited by hand
        #[arg(long)]
        force: bool,
        /// Show what would be written
        #[arg(long)]
        dry_run: bool,
    },
    /// Plan, prepare and publish releases
    Release {
        #[command(subcommand)]
        command: ReleaseCommand,
    },
    /// Plan, check and apply the org's GitHub, Cloudflare, registry and Search Console setup
    Org {
        #[command(subcommand)]
        command: OrgCommand,
    },
    /// Roll one image digest over the fleet's cells wave by wave (cells.toml)
    Fleet {
        #[command(subcommand)]
        command: FleetCommand,
    },
    /// Describe the repo's external systems and credentials (system.toml; never values)
    System {
        #[command(subcommand)]
        command: SystemCommand,
    },
    /// Sync secrets from a store (ee, .env, sops, a command) to GitHub, Cloudflare and Fly.io
    /// (sync.toml)
    Sync {
        #[command(subcommand)]
        command: SyncCommand,
    },
    /// Manage GitHub Actions secrets (values come from the environment or a hidden prompt)
    Secrets {
        #[command(subcommand)]
        command: SecretsCommand,
    },
    /// Print a shell completion script on stdout (no repo, config or token; no --json)
    Completions { shell: clap_complete::Shell },
}

#[derive(Debug, Subcommand)]
pub enum SecretsCommand {
    /// Set a secret from --from-file, else env NAME, else a hidden prompt; never from an argument
    Set {
        /// Secret name (A-Z, 0-9, `_`)
        name: String,
        /// Read the value from a file (one trailing newline trimmed; for a multi-line PEM).
        /// Takes precedence over env NAME and the prompt
        #[arg(long, value_name = "PATH")]
        from_file: Option<std::path::PathBuf>,
        /// Catches a value typed after the name so it is refused without being echoed (R30).
        #[arg(hide = true, num_args = 0.., allow_hyphen_values = true)]
        extra: Vec<String>,
    },
    /// Check a secrets repo (access.toml) or a consumer's secrets.toml, without decrypting
    Check {
        /// Consumer repo: also look up every referenced file and key on GitHub (GET only)
        #[arg(long)]
        remote: bool,
    },
    /// In a secrets repo: give a consumer's environment a new age key (sealed as SOPS_AGE_KEY)
    Grant {
        /// The consumer repo (owner/name)
        repo: String,
        /// Its GitHub environment, also the rules' path prefix (`<env>/`)
        #[arg(long)]
        env: String,
        /// Where the private key goes
        #[arg(long, default_value = "github", value_parser = ["github", "circleci"])]
        provider: String,
        /// The recipient's name in access.toml (default `<repo name>-<env>`)
        #[arg(long)]
        name: Option<String>,
        /// Overwrite the environment's SOPS_AGE_KEY (other secrets repos must re-grant)
        #[arg(long, conflicts_with = "public")]
        replace: bool,
        /// Use the public key (age1…) the environment already holds
        #[arg(long, value_name = "AGE1")]
        public: Option<String>,
        /// Grant on a private repo whose owner's GitHub plan cannot be read (confirm it is not Free)
        #[arg(long)]
        allow_unknown_plan: bool,
    },
    /// In a secrets repo: remove a recipient, re-key every file, list the values to rotate
    Revoke {
        /// The recipient's name in access.toml
        recipient: String,
        /// Also delete a ci recipient's SOPS_AGE_KEY (other secrets repos may share it)
        #[arg(long)]
        delete_secret: bool,
    },
    /// In a secrets repo: routine key rotation for a ci recipient (new `<name>-YYYYMM`)
    RotateKey {
        /// The ci recipient's name in access.toml
        recipient: String,
        /// Take the key another secrets repo already sealed (its public half, age1…)
        #[arg(long, value_name = "AGE1")]
        public: Option<String>,
    },
    /// In a secrets repo: edit (or create) a secrets file with sops and your own age key
    Edit {
        /// The file, relative to the secrets repo (`<env>/….sops.yaml`)
        file: String,
    },
    /// A secrets repo itself
    Repo {
        #[command(subcommand)]
        command: SecretsRepoCommand,
    },
    /// In a secrets repo: write .sops.yaml from access.toml and re-key files whose recipients changed
    Sync {
        /// Also give every file a new data key (`sops rotate -i`); after a revoke, and yearly
        #[arg(long)]
        rotate: bool,
    },
    /// Run a command with values from secrets repos, in CI only (secrets.toml)
    Exec {
        /// The `[env.<E>]` table of secrets.toml
        #[arg(long, value_name = "E")]
        env: String,
        /// The keys of that table to pass, comma-separated; nothing else is fetched
        #[arg(long, value_name = "A,B", value_delimiter = ',', required = true)]
        keys: Vec<String>,
        /// The workflow file a `workflow_run` may be triggered by (.github/workflows/x.yml)
        #[arg(long, value_name = "PATH")]
        workflow_run_path: Option<String>,
        /// The command and its arguments, after `--`
        #[arg(last = true, required = true, num_args = 1.., value_name = "CMD")]
        cmd: Vec<OsString>,
    },
    /// Rotate CLOUDFLARE_API_TOKEN (mint, verify, seal, revoke the old), or a system.toml
    /// credential by id (auto: create, test, set, revoke old; assisted/manual: human steps)
    Rotate {
        /// Secret or system.toml credential id to rotate; CLOUDFLARE_API_TOKEN when omitted
        name: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum SecretsRepoCommand {
    /// Make a private secrets repo (if missing) with the default-branch ruleset
    Init {
        /// The secrets repo (owner/name)
        repo: String,
        /// A required status check for the default branch (repeatable)
        #[arg(long = "require-check", value_name = "NAME")]
        require_check: Vec<String>,
        /// Read only: print what would be made
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ReleaseCommand {
    /// Next versions from the commit history; read-only, always exit 0 (a preview)
    Plan,
    /// Open or update the release PR (branch `hoist/release`); closes it when nothing releases
    Prepare,
    /// Tag and publish the GitHub Release of every unreleased version (CI, release environment)
    Publish {
        /// Directory with the built binaries (`<bin>-<target>`, `.exe` on Windows)
        #[arg(long, value_name = "DIR")]
        assets: Option<PathBuf>,
        /// Show what would be done; GET requests only, no preflight
        #[arg(long)]
        dry_run: bool,
        /// Registry-only mode: publish just these registries (`crates`, `npm`) for every
        /// package at its manifest version; no tag, GitHub Release or deploy. Idempotent: a
        /// version already on the registry is skipped, a package not on it yet is `pending`
        #[arg(long, value_delimiter = ',', value_name = "crates,npm")]
        only: Vec<String>,
        /// With `--only npm`: a pre-staged npm package directory published after the model's
        /// packages (repeatable; platform packages first, launcher last)
        #[arg(long, value_name = "DIR", requires = "only")]
        npm_dir: Vec<PathBuf>,
        /// npm dist-tag for the published versions (default: npm's `latest`)
        #[arg(long, value_name = "TAG")]
        npm_tag: Option<String>,
        /// Publish to npm with provenance: rewrites `repository` in each package.json to this
        /// GitHub repository first (public repositories only)
        #[arg(long)]
        provenance: bool,
    },
    /// Read-only: per package, is it on its registry, at which version, trusted publisher
    Check,
    /// First publish and trusted publishers of missing packages, locally with your own logins
    Bootstrap {
        /// Show what would be done; GET requests and read-only tool commands only
        #[arg(long)]
        dry_run: bool,
        /// Do not ask for confirmation (required in non-interactive runs)
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ChangesetCommand {
    /// Write `.changeset/<id>.md`; no HTTP request
    Add {
        /// `<package>:<major|minor|patch|none>`, repeatable
        #[arg(value_name = "NAME:TYPE")]
        packages: Vec<String>,
        /// What changed; `-` reads it from stdin
        #[arg(short = 'm', long, value_name = "TEXT")]
        message: Option<String>,
        /// A changeset with no release (it only satisfies the PR check)
        #[arg(long)]
        empty: bool,
        /// File name without `.md` (default: the branch with `/` as `-`, else three words)
        #[arg(long, value_name = "ID")]
        id: Option<String>,
    },
    /// Write `.changeset/config.json` and `.changeset/README.md`; no HTTP request
    Init {
        /// Also write `hoist-migrate.md`: the bumps commit history has pending since each tag
        #[arg(long)]
        from_commits: bool,
    },
    /// Check that each package this branch changes has a changeset; no HTTP request
    Status {
        /// Compare with the merge base of this rev and HEAD (default `origin/<baseBranch>`)
        #[arg(long, value_name = "REV")]
        since: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Compare token permissions with what hoist needs
    Check,
}

impl Command {
    /// Name used in the report's `command` field.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Explain => "explain",
            Command::Init { .. } => "init",
            Command::Plan { .. } => "plan",
            Command::Apply { .. } => "apply",
            Command::Check { .. } => "check",
            Command::Import { .. } => "import",
            Command::Auth {
                command: AuthCommand::Check,
            } => "auth check",
            Command::Changeset {
                command: ChangesetCommand::Add { .. },
            } => "changeset add",
            Command::Changeset {
                command: ChangesetCommand::Init { .. },
            } => "changeset init",
            Command::Changeset {
                command: ChangesetCommand::Status { .. },
            } => "changeset status",
            Command::Org {
                command: OrgCommand::Plan { .. },
            } => "org plan",
            Command::Org {
                command: OrgCommand::Check { .. },
            } => "org check",
            Command::Org {
                command: OrgCommand::Apply { .. },
            } => "org apply",
            Command::Sync {
                command: SyncCommand::Plan { .. },
            } => "sync plan",
            Command::Sync {
                command: SyncCommand::Check { .. },
            } => "sync check",
            Command::Sync {
                command: SyncCommand::Apply { .. },
            } => "sync apply",
            Command::Sync {
                command: SyncCommand::Rotate { .. },
            } => "sync rotate",
            Command::Sync {
                command: SyncCommand::Import { .. },
            } => "sync import",
            Command::Sync {
                command: SyncCommand::Overview { .. },
            } => "sync overview",
            Command::Fleet {
                command: FleetCommand::Plan { .. },
            } => "fleet plan",
            Command::Fleet {
                command: FleetCommand::Rollout { .. },
            } => "fleet rollout",
            Command::System {
                command: SystemCommand::Init { .. },
            } => "system init",
            Command::System {
                command: SystemCommand::Check { .. },
            } => "system check",
            Command::System {
                command: SystemCommand::Stamp { .. },
            } => "system stamp",
            Command::System {
                command: SystemCommand::Explain { .. },
            } => "system explain",
            Command::Release {
                command: ReleaseCommand::Plan,
            } => "release plan",
            Command::Release {
                command: ReleaseCommand::Prepare,
            } => "release prepare",
            Command::Release {
                command: ReleaseCommand::Publish { .. },
            } => "release publish",
            Command::Release {
                command: ReleaseCommand::Check,
            } => "release check",
            Command::Release {
                command: ReleaseCommand::Bootstrap { .. },
            } => "release bootstrap",
            Command::Secrets {
                command: SecretsCommand::Set { .. },
            } => "secrets set",
            Command::Secrets {
                command: SecretsCommand::Rotate { .. },
            } => "secrets rotate",
            Command::Secrets {
                command: SecretsCommand::Check { .. },
            } => "secrets check",
            Command::Secrets {
                command: SecretsCommand::Exec { .. },
            } => "secrets exec",
            Command::Secrets {
                command: SecretsCommand::Sync { .. },
            } => "secrets sync",
            Command::Secrets {
                command: SecretsCommand::Grant { .. },
            } => "secrets grant",
            Command::Secrets {
                command: SecretsCommand::Revoke { .. },
            } => "secrets revoke",
            Command::Secrets {
                command: SecretsCommand::RotateKey { .. },
            } => "secrets rotate-key",
            Command::Secrets {
                command: SecretsCommand::Edit { .. },
            } => "secrets edit",
            Command::Secrets {
                command: SecretsCommand::Repo { .. },
            } => "secrets repo init",
            Command::Completions { .. } => "completions",
        }
    }
}
