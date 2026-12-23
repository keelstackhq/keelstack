//! Postgres access: one pool, migrations embedded from `migrations/`.

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

#[cfg(test)]
mod testing;

/// Opens a small pool. Size it to your platform's connection limit.
pub async fn connect(url: &str) -> Result<PgPool, String> {
    PgPoolOptions::new()
        .max_connections(5)
        .connect(url)
        .await
        .map_err(|e| format!("cannot connect to the database: {e}"))
}

/// Applies the pending migrations in `migrations/` (idempotent, safe to run from every deploy).
pub async fn migrate(pool: &PgPool) -> Result<(), String> {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .map_err(|e| format!("migration failed: {e}"))
}
