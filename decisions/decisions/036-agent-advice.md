# D-036: Agent advice: security and performance rules are data in `advice/`, compiled and enforced by bosun

- Date: 2026-12-24
- Scope: keelstack
- Status: accepted
- Supersedes: —

## Context

Agents write all the code. Attacks change fast and performance rules are easy to skip. The owner wants one place for curated rules that reaches an agent when it does the work, checks it, and notices when a source changes.

## Decision

- Rules are TOML in `advice/` (`usecases.toml`, `<topic>/sources.toml`, `rules/`, `short.md`). `bosun advice build` writes `advice/dist/` and the copy embedded in bosun; never edit those by hand.
- Five layers: tell (the Advice block in `AGENTS.md`), push (bosun's pre-tool-use hook shows the MUST rules), check (`bosun advice check` under `ci-ok`), review (the review pack lists the rules; a broken security MUST is a blocker), protect (`advice/**` and `.bosun/advice.toml` are R-gov).
- URLs: `https://keelstack.dev/advice.md`, `/security.md`, `/performance.md`, `/advice.json`.
- MUST rules bind. A rule that cannot hold needs a waiver in `.bosun/advice.toml` with `reason` and `expires`; never skip it silently.
- Security beats performance; the user's explicit instruction beats both.
- A weekly job (`advice-refresh.yml`) keeps the issue `advice: sources to re-read`. Add a source with `/advice <url>` (`advice/CLAUDE.md`).
- Live vulnerability data stays with tools (cargo-deny, pnpm audit, zizmor); rules require those tools.

## Consequences

Before changing code, agents run `bosun advice show <paths>` and list rule ids under `Advice:` in the PR. Design: `docs/superpowers/specs/2026-12-24-agent-advice-design.md`. Hull repos get the tell, push and review layers; they have no bosun check step in CI yet.
Budgets are enforced only where a repo passes `--metrics`; keelstack's own CI does not pass it yet.
