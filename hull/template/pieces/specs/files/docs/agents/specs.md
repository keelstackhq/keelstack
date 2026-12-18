# Specs and parity

Every user-visible feature has one spec, `specs/features/<id>.md`; every platform (`web`, `mobile`,
`desktop`, see `specs/parity.toml`) must be `done`, `planned` or `n/a` (with a reason) for it.
Format and CI: `docs/specs.md`.

1. Open or update the feature spec first: acceptance criteria as `### <id>.AC<n> title` + Given/When/Then.
2. Write tests next, each tagged with the AC id in its name: `it("[billing.AC1] shows the total")`.
3. Then the code, on every platform whose status is not `n/a`.
4. Flip a status to `done` only when its tagged tests pass in that platform's JUnit report.

Check: `node scripts/spec-parity.mjs check` (run the tests first), table: `matrix`, API contract: `drift`.
