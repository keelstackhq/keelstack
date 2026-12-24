# Review rules

The reviewer gets `bosun review-pack <pr>` (diff, task, UCs, matching lessons, this file) and
returns one JSON verdict for `bosun verdict post` (or `bosun verdict comment`). Approve needs
confidence >= 0.85 and no blocker finding (spec §7, `bosun/docs/spec/07-gates.md`); a repo with
`verdicts_needed = 1` merges only at >= 0.9, so give 0.9 or request changes. These rules apply to
every folder of the monorepo; the folder's own `<folder>/CLAUDE.md` adds its rules.

## Severity

- **blocker**: wrong behaviour on a realistic input, a broken contract (bosun's exit codes, one
  JSON object on stdout, an error without a fix; splice's `splice/docs/template-format.md`), a
  token or secret that can leak, a test deleted, skipped or weakened without the plan allowing
  it, a UC claimed but not tested.
- **major**: a missing test for a changed behaviour, an error path with no test, a spec section
  not updated with the behaviour it describes, I/O in `bosun/src/core`.
- **minor**: unclear names or messages, duplication that will drift.
- **nit**: style that rustfmt and clippy do not catch. Never block on a nit.

## Check every time

1. Each UC of the task has a test that is not pending and passes.
2. The diff stays inside the task's touch paths.
3. New crates are pinned exactly (in the root `Cargo.toml`) and are in the plan's tech stack.
4. bosun commands that start or change work check the kill switch.
5. Nothing merges, tags or force-pushes; auto-merge only through `bosun pr --auto-merge`.
6. Check the diff against the pack's "Advice rules for this diff" section and cite rule ids: a
   broken security MUST rule is a blocker; a broken performance MUST rule is a finding unless CI
   failed it. A new or changed waiver in `.bosun/advice.toml` needs a real reason and an expiry.

Each finding names the file and line, the claim, and the evidence (a quote, a failing input or
a test). Set `escalate_risk` when the change touches governance, CI, secrets, dependencies or
production writes and the risk rules did not catch it. Under the unattended policy (D-033) never set
it: write a blocker finding.
