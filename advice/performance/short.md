## Performance: the rules agents skip most

Measure before and after. Bound all work. No N+1. Never raise a budget to get green.

1. PERF-ANY-001: Measure before and after; put both numbers and the command in the PR.
2. PERF-ANY-002: Limit or paginate every list, query, queue read, fetch and loop.
3. PERF-ANY-003: Replace I/O inside loops with one batch call.
4. PERF-ANY-009: Fix the regression or file a waiver; never raise a budget or weaken a security rule.
5. PERF-ANY-004: Give every network call a timeout; cap retries and back off.
6. PERF-ANY-006: State the size cost of a new runtime dependency; prefer the platform API.
7. PERF-PG-001: Index each hot query and paste `EXPLAIN (ANALYZE, BUFFERS)`.
8. PERF-WEB-003: Keep initial JS under budget; split by route.
9. PERF-SVC-001: Never block the async runtime; use `spawn_blocking`.
10. PERF-WKR-003: Move work the response does not need to `ctx.waitUntil()` or a Queue.

Full rules: https://keelstack.dev/performance.md
