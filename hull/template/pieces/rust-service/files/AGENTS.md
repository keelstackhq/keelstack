# Rust service

axum HTTP service in the root Cargo workspace; the binary is named like the crate directory.

- Config is env vars read once at boot (`src/config.rs`): `PORT` (8080), `LOG_LEVEL` (info),
  `REQUEST_TIMEOUT_SECS` (30; slower requests get 503; only services created since this setting exists, see their `src/config.rs`),
  `STATIC_DIR` (served files, set by the image), `ORIGIN_LOCK_HEADER` + `ORIGIN_LOCK_VALUE` (both or neither: requests without that header get 403, `/healthz` stays open), `DATABASE_URL` (with the `postgres` piece). No
  config files, no flags. Tests pass a lookup closure; never set process env (the workspace forbids unsafe).
- `src/app.rs` builds the `Router`; tests call it in-process with `tower::ServiceExt::oneshot`.
- `GET /healthz` returns 200 `ok`; orchestrators and load balancers probe it. Keep it dependency-free.
- Subcommands: `<bin>` / `<bin> serve`, `<bin> migrate` (pre-deploy hook, `main.rs`).
- Shutdown on SIGTERM/SIGINT is graceful (`src/main.rs`); keep handlers short.
- Logs are JSON lines on stdout (`tracing`); never log query strings, headers, bodies or secrets.
- Network code uses rustls; `deny.toml` bans openssl and native-tls. Pin dependencies `=x.y.z`.
- `Dockerfile`: static musl binary on `scratch`, user 65532, plain OCI, no platform code; with a
  `preact-app` it also serves that app's `dist/`. Build from the repo root:
  `docker build -f crates/<crate>/Dockerfile .`.
- Run one crate with `-p <crate>`, always `--locked`.
