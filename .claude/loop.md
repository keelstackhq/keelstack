# Loop (short form)

The one loop text is "The loop for one task" in `bosun/AGENTS.md`; follow it, do not restate it.
Take the next task in plan order (skip Blocked ones); delegate searches to `explorer`, one task
to `implementer`, review to `reviewer`, red CI to `ci-fixer`.

Review (step 6): the reviewer's final message is only the verdict JSON and it writes no file; the
orchestrator keeps the copy and relays it with `bosun verdict comment --from -`. A merge needs a
clean verdict of at least 0.9 (`verdicts_needed = 1`, D-028). Under the `unattended` policy (this repo,
D-033) a verdict from the PR author's own session, its subagents or its relay does not count: a
separate reviewer session posts its own with `bosun verdict comment --from -`, or CI review does. Get
it yourself after every push, never through a person: `bosun review-loop <pr>` says how.

After a restart (lost container): run `bosun resume` (renews the join and your leases, lists
your PRs), check out the pushed branch, run the gate loop again (stamps live in the git dir and
are lost with the container), then go on at the step you were in.

Stop after three failed fixes of the same failure; report it in at most 5 lines. A human-only
step is Blocked with the exact action. Never merge, tag or release.
