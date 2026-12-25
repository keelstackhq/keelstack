---
layout: ../../layouts/Docs.astro
---

A big goal is easier to follow as one plan with parallel streams and one board. There are two
ways to run it:

| You use | Board | Set up |
| --- | --- | --- |
| Claude projects | a live page that threads update | paste the prompt below |
| Agents from several vendors | GitHub issues and labels | hull's `coordination` piece |

Neither needs bosun. With bosun, tasks and claims work as in [Tasks and sessions](/docs/tasks/).

## How a plan runs

1. **Goal.** You write the goal. A lead agent studies the repo and writes one plan file.
2. **Streams.** The plan lists the streams. Each has a goal, a branch, the files it owns and done
   criteria. No file has two owners.
3. **Build.** One agent works on each stream, in parallel, and pushes its own branch.
4. **One pull request.** The lead merges the streams into one pull request.
5. **Review.** An agent that did not write the code reviews it. You merge.

A small request needs no plan file: one agent, one stream, one row on the board.

## In a Claude project

This is a recipe, not a keelstack command: Claude builds the board for you as a private page in
your account. Paste this into your project's chat:

```text
Set up plan-and-track for this project.

Board: make one live page backed by its own small database, so an update
changes a row and never republishes the page. Show three lists: what needs
me, streams grouped by plan, and pull requests. Show when it was last
checked. Keep it private.
- plan: title, goal, state
- stream: plan, title, state, short note, link to its thread, branch
- pull request: repo, number, title, link, state, what it needs from me
- states: planned, working, review, needs me, done, stopped

Rules, saved to project memory so that every new thread follows them:
1. For a big goal, a lead thread writes plans/<name>/README.md: one row
   per stream with goal, branch, owned files and done criteria. No file
   has two owners.
2. Start one thread per stream, at most four at once. Each pushes its own
   branch.
3. The lead merges the streams into one pull request. A separate thread
   reviews it. I merge.
4. Every thread updates its own row when it starts, is blocked, opens a
   pull request or ends.
5. Ask me first only if the plan changes my goal or has a step that can't
   be undone.

Check: while a plan runs or a pull request is open, compare the board with
GitHub and with the thread states every hour, and correct the rows. GitHub
is right about pull requests.
```

If a thread misses an update, its row is wrong until the next check. One board covers one project.

## With GitHub issues

The `coordination` piece adds the rules for several agents on one repo (D-035). Issues are the
board, labels are the state, and pull request comments carry the reviews. In a repo that hull
rendered:

```sh
splice add coordination --data owner=<your-handle>
node scripts/coordination.mjs check
node scripts/coordination.mjs labels --dry-run
```

The first command adds `COORDINATION.md`, the issue forms and the labels file. The last one shows
the labels it would create; run it again without `--dry-run` to create them (it needs `gh`).

Then:

1. Fill `docs/coordination/project.md`: integration branch, gates, shared files and review pairs.
2. Name your agents in `.github/labels.json`.
3. Pin an issue named "Coordination board" and open the first work packages.
4. Give each agent one line: `Read COORDINATION.md and run its loop as agent:<name>.`

Sources: [coordination piece]({{ks.link.tree}}/hull/template/pieces/coordination),
[D-035]({{ks.link.tree}}/decisions/decisions).
