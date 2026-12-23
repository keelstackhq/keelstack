# D-035: Multi-agent coordination over GitHub issues

- Date: 2026-12-18
- Scope: all orgs
- Status: accepted
- Supersedes: —

## Context

CompanyOS (companyoshq/companyos) is built by several agents at once: an orchestrator Claude with its own threads,
Codex and an external Claude. They share no chat and cannot see each other's sessions. Its `COORDINATION.md`
made that work without merge conflicts or lost questions. The owner wants the same approach in every future repo,
kept up to date from one place, instead of a copy per project that drifts.

## Decision

A repo worked by more than one agent at a time uses the hull piece `coordination` (format `coordination: 1`).

- GitHub issues are the board: one `type:wp` issue per work package, labels `status:*`, `agent:<name>`,
  `review:<name>`, `verdict:*`, `needs:<owner>`; a pinned "Coordination board" issue. Labels are data
  (`.github/labels.json`), synced by `node scripts/coordination.mjs labels`; never deleted by it.
- The orchestrator assigns; an agent without an assignment may pick unassigned issues (amended 2026-12-23). Every agent may open issues (`type:wp` + `status:triage`) for work it finds outside
  its package, and reviewers open their `MINOR` findings as issues. The orchestrator triages each within one loop.
- A work package names its owned paths and migration range; everything else is read-only for it. Shared files are
  append-only. One branch and one draft PR per package into one integration branch.
- Every PR gets a verdict from a different agent (`VERDICT: APPROVE|CHANGES`, head SHA, what ran, `BLOCKER`/`MINOR`
  findings); the orchestrator merges only on an approve for the current head with green gates.
- Agents never contact the owner: `QUESTION FOR OWNER:` + `needs:<owner>`, options and a recommendation; the
  orchestrator relays and keeps working on the recommended option where it can be undone.
- The PR to the default branch waits for a maturity gate, each item checked by an agent that did not build the area.
- `COORDINATION.md` (protocol) is owned by the piece and changes only upstream in keelstack;
  `docs/coordination/project.md` (branch, gates, shared files, ranges, review pairs, maturity gate) is the repo's own.

- Work is claimed through git before it starts (amended 2026-12-23): an empty commit with `Claim-*` lines on the
  agent's own work branch, by `node scripts/claims.mjs take`. An open PR counts as a claim on the issues it closes;
  the earlier claim wins; a claim without an open PR ends 3 hours after its newest pushed commit. Labels, comments and private
  lists reserve nothing: in companyos two groups announced the same 26 issues in different places and fixed all of
  them twice, and one of the groups could write neither labels nor comments. Standing areas are in
  `docs/coordination/areas.json`.

## Consequences

hull gains the `coordination` piece (combo `mobile`) and `docs/multi-agent.md` explains the concept and how to keep
it in step with companyos, where the rules are proven first. A rule learned in a project lands in the piece by PR;
breaking label or section changes bump `coordination:`. Off the table: chat or a shared file as the agents' channel,
an agent merging its own PR, agents talking to the owner directly.
