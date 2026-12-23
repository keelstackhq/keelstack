//! Test helper: a temporary database per test, dropped afterwards.
//!
//! `DATABASE_URL` points at any database of a Postgres server the tests may create databases on
//! (default `postgres://postgres:postgres@localhost:5432/postgres`, the CI service container).
//! `TestDb::new()` creates `test_<pid>_<n>_<nanos>`, runs the migrations and connects; dropping
//! the value drops the database, also when the test panics.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool};

const DEFAULT_URL: &str = "postgres://postgres:postgres@localhost:5432/postgres";
static COUNTER: AtomicU32 = AtomicU32::new(0);

pub struct TestDb {
    pub pool: PgPool,
    admin: PgConnectOptions,
    name: String,
}

fn admin_options() -> PgConnectOptions {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    url.parse().expect("DATABASE_URL is not a Postgres URL")
}

impl TestDb {
    /// Creates and migrates a fresh database. Panics with the cause when Postgres is unreachable.
    pub async fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("test_{}_{n}_{nanos}", std::process::id());
        let admin = admin_options();
        let mut conn = PgConnection::connect_with(&admin)
            .await
            .expect("cannot reach Postgres: start one and set DATABASE_URL (docs/postgres.md)");
        // The name is built here from digits only, so the dynamic SQL is safe.
        sqlx::query(AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
            .execute(&mut conn)
            .await
            .expect("cannot create the test database");
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(admin.clone().database(&name))
            .await
            .expect("cannot connect to the test database");
        super::migrate(&pool).await.expect("migrations apply");
        Self { pool, admin, name }
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let (admin, name) = (self.admin.clone(), self.name.clone());
        // A fresh thread with its own runtime: Drop is sync and the test's runtime may be stopping.
        let cleanup = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async {
                if let Ok(mut conn) = PgConnection::connect_with(&admin).await {
                    let _ = sqlx::query(AssertSqlSafe(format!(
                        "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
                    )))
                    .execute(&mut conn)
                    .await;
                }
            });
        });
        let _ = cleanup.join();
    }
}

#[tokio::test]
async fn each_test_gets_a_migrated_database_that_is_dropped() {
    let name;
    {
        let db = TestDb::new().await;
        name = db.name.clone();
        let rows = sqlx::query("INSERT INTO notes (body) VALUES ('hello')")
            .execute(&db.pool)
            .await
            .unwrap()
            .rows_affected();
        assert_eq!(rows, 1);
    }
    let mut conn = PgConnection::connect_with(&admin_options()).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_database WHERE datname = $1")
        .bind(&name)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(left, 0, "database {name} was not dropped");
}
