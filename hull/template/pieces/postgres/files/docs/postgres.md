# Postgres

Plain Postgres (13 or later): no extensions, so any managed Postgres (Fly, RDS, Cloud SQL, a pod)
works. Driver: sqlx with rustls (`tls-rustls-ring-webpki`, roots compiled in, so the `scratch` image
needs no CA bundle). Connection URL: `DATABASE_URL`; add `?sslmode=require` for a managed database.

- Migrations are `migrations/NNNN_name.sql`, applied in order and embedded in the binary
  (`sqlx::migrate!`; `build.rs` rebuilds on change). Never edit an applied file: add a new one.
- `<bin> migrate` applies the pending ones and exits; it is safe to run on every deploy. Run it as
  the pre-deploy step of the platform (`docs/deploy.md`), not at server start.
- Tests: `src/db/testing.rs` has `TestDb::new().await`, a fresh migrated database per test, dropped
  at the end (also on panic). `TestDb.pool` is a `PgPool`. It needs a server it may create
  databases on: `DATABASE_URL` (default `postgres://postgres:postgres@localhost:5432/postgres`).
  CI starts a Postgres service container with exactly that URL.
- Local server: `docker run --rm -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17`.
- Added later with `splice add postgres`? Wire it by hand: the `sqlx` dependency in `Cargo.toml`,
  `mod db;` and the `migrate` function in `src/main.rs`, `database_url` in `src/config.rs`.
