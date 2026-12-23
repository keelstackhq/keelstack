# Multi-agent coordination

Several agents work this repo in parallel; GitHub issues are the board. Read `COORDINATION.md` at the start of
every session and follow its loop: reviews first (`review:<you>`), then your `agent:<you>` issues, one branch and one
draft PR per work package, only your owned paths and migration range, a `VERDICT:` comment for every review.

- Claim before you start, assigned or picked: `node scripts/claims.mjs take --agent <you> --issues 12 --paths src/app`
  (`list` shows who works on what; section 9). Never start work that `check` calls taken.
- Found work nobody owns? Open an issue (`type:wp` + `status:triage`), never fix it on the side.
- Owner-only questions: `QUESTION FOR OWNER:` + label `needs:<owner>`; only the orchestrator talks to the owner.
- Labels: `.github/labels.json`; sync them with `node scripts/coordination.mjs labels` (needs `gh`).
- Project facts (branch, gates, shared files, ranges, review pairs, maturity gate): `docs/coordination/project.md`.
