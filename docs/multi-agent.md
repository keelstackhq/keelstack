# Multi-agent development (D-035)

How several AI agents build one repo in parallel without stepping on each other, and how to start it in a new
repo. The rules agents follow live in the repo's `COORDINATION.md` (hull piece `coordination`); this page is the
concept behind them and the upkeep. First proven in companyoshq/companyos (orchestrator Claude + Codex + external
Claude, 2026-12).

## The idea in one paragraph

Agents share no chat and cannot see each other's sessions, so **GitHub is the only channel**: issues are the board,
labels are the state, PR comments carry reviews and questions. One **orchestrator** plans waves, assigns, triages,
merges and is the owner's only contact; **workers** run a fixed loop. Conflicts are prevented up front, not resolved
afterwards: every work package owns paths and a migration range, shared files are append-only, and every PR is
reviewed by a different agent before the orchestrator merges it into one integration branch. One PR reaches the
default branch, after a maturity gate.

## Roles

| Role | Does | Never |
| --- | --- | --- |
| Owner (a human) | answers `needs:<owner>` questions via the orchestrator, merges the final PR | gets pinged by workers |
| Orchestrator | writes and assigns WPs, triages new issues, picks reviewers, merges approved PRs, keeps the board | merges without an approve on the current head |
| Worker (`agent:<name>`) | claims its lowest assigned WP or a free one, builds it test first, reviews others' PRs, opens issues for found work | starts work it has not claimed, edits outside owned paths, merges |

## The building blocks

1. **Board:** one `type:wp` issue per work package, a pinned **Coordination board** issue (waves, who is idle).
2. **Labels as state machine:** `status:triage → ready → in-progress → review → done`, side state `blocked`;
   `agent:<name>` (who builds), `review:<name>` (who reviews), `verdict:approve|changes`, `needs:<owner>`.
3. **Ownership:** each WP lists owned paths and a migration number range; anything else needs a `status:blocked`
   comment and the orchestrator. Shared files (lockfiles, root manifests, router lists) only get appended lines.
4. **Claims:** before any work an agent runs `node scripts/claims.mjs take`, which pushes an empty commit with
   `Claim-*` lines on its own branch. Every agent can push its branch, not every agent can write labels or comments.
   Open PRs count as claims, the earlier claim wins, an idle one ends after 3 hours, and
   `docs/coordination/areas.json` holds standing areas. Agents that keep their own brief need the line "claim first"
   in it.
5. **Cross review:** a fixed author → reviewer table; the reviewer runs the gates on the PR head and posts one
   `VERDICT: APPROVE|CHANGES` comment with the head SHA, what ran with counts and `BLOCKER`/`MINOR` findings. Only
   blockers stop a merge; `MINOR` findings become issues.
6. **New issues by anyone:** an agent that finds work nobody owns opens an issue (`type:wp` + `status:triage`, forms
   **Work package** / **Follow-up**) instead of fixing it on the side; the orchestrator triages it within one loop.
7. **One escalation path:** `QUESTION FOR OWNER:` + options + recommendation + label; the worker keeps going on the
   recommended option where it can be undone; the orchestrator relays and answers `ANSWER FROM OWNER:`.
8. **Maturity gate:** before the integration branch goes to the default branch: specs done everywhere, independent
   design, security and performance reviews, e2e green. Gaps become new WPs; the loop runs until it is clean.

## Start it in a repo

```sh
splice add coordination --data owner=<your-handle>   # COORDINATION.md, labels.json, issue forms, script
node scripts/coordination.mjs check                  # files and labels are complete
node scripts/coordination.mjs labels --dry-run       # then without --dry-run (needs gh)
```

Then: fill `docs/coordination/project.md` (integration branch, gates, shared files, migration ranges, review pairs,
maturity gate), put the integration branch and any standing areas into `docs/coordination/areas.json`, edit the `agent:*`/`review:*` labels in `.github/labels.json` to your agents, create the
integration branch, pin a "Coordination board" issue, open the first wave of WPs and give each agent one line:
"Read COORDINATION.md and run its loop as `agent:<name>`."

Works best with the `specs` piece (D-034): WPs name spec ids, tests carry AC ids, the maturity gate runs
`spec-parity.mjs check`.

## Keeping it in step with companyos

companyos is where the rules are proven first; keelstack holds the reusable version. Until companyos renders the
piece itself, its `COORDINATION.md` is a hand-kept superset (its own facts inline). Upkeep:

1. **A rule changes in a project** (new label, new loop step, a review or gate rule learned the hard way): the
   orchestrator of that project opens a keelstack PR the same day that changes
   `hull/template/pieces/coordination/` (protocol in `COORDINATION.md.jinja`, labels in `labels.json.jinja`,
   checks in `scripts/coordination.mjs` + test), plus D-035 when a principle changes. Project facts stay out.
2. **Compare** the two after each wave:

   ```sh
   node hull/scripts/render.mjs new --template hull/template --out /tmp/coord \
     --piece coordination --data owner=adam --json >/dev/null
   git -C ../companyos show origin/<integration-branch>:COORDINATION.md > /tmp/companyos-coordination.md
   diff -u /tmp/coord/COORDINATION.md /tmp/companyos-coordination.md
   ```

   Every difference is either a project fact (belongs in `docs/coordination/project.md` there) or a rule (upstream
   it). Labels: `gh api repos/companyoshq/companyos/labels --jq '.[].name'` against `.github/labels.json`.
3. **Versioning:** wording and new optional rules keep `coordination: 1`; renamed labels or sections, or a new
   required label, bump it in `COORDINATION.md.jinja`, `labels.json.jinja` and `scripts/coordination.mjs` together,
   with a changelog line saying what repos must do.
4. **Repos on the piece** get protocol changes with `splice update`; their `project.md` and `labels.json` are
   seed and stay theirs. After an update, re-run `coordination.mjs check` and `labels`.
5. **companyos moves onto the piece** once its build is merged: `splice add coordination`, move its facts into
   `docs/coordination/project.md`, delete the inline copy. From then on step 2 is only the label diff.
