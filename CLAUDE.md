# keelstack

@AGENTS.md

## Claude Code

- Delegate: searches to `explorer` (haiku), one task to `implementer` (sonnet), review to
  `reviewer` (opus; the merge verdict itself needs a separate session, D-033), red CI to `ci-fixer`
  (sonnet). Keep reports short.
- Working in a folder: read `<folder>/CLAUDE.md` first; its commands run from the repo root.
- Never merge, tag, release, force-push or push tags (D-006, D-022).
