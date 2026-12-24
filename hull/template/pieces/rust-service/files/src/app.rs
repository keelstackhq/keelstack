//! The HTTP router.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::timeout::TimeoutLayer;

/// A header every request must carry (set by the CDN in front, e.g. Cloudflare), so the app
/// refuses traffic that went around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginLock {
    pub header: String,
    pub value: String,
}

/// Builds the router. Add routes here; keep `/healthz` cheap and dependency-free.
///
/// With `static_dir`, every path no route handles is served from that directory and unknown
/// paths fall back to its `index.html`, so a single-page app can use client-side routes.
///
/// With `origin_lock`, every request but `/healthz` (platform health checks) needs the header.
/// Every request is cut off after `timeout`.
pub fn router(
    static_dir: Option<&Path>,
    origin_lock: Option<OriginLock>,
    timeout: Duration,
) -> Router {
    let router = Router::new().route("/healthz", get(healthz));
    let router = match static_dir {
        Some(dir) => router
            .fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html")))),
        None => router,
    };
    let router = match origin_lock {
        Some(lock) => router.layer(middleware::from_fn_with_state(Arc::new(lock), origin_guard)),
        None => router,
    };
    with_timeout(router, timeout)
}

/// Answers 503 when a request takes longer than `timeout`, so a stuck handler frees its caller.
fn with_timeout(router: Router, timeout: Duration) -> Router {
    router.layer(TimeoutLayer::with_status_code(
        StatusCode::SERVICE_UNAVAILABLE,
        timeout,
    ))
}

async fn origin_guard(State(lock): State<Arc<OriginLock>>, req: Request, next: Next) -> Response {
    let open = req.uri().path() == "/healthz";
    let ok = req
        .headers()
        .get(&lock.header)
        .is_some_and(|v| constant_time_eq(v.as_bytes(), lock.value.as_bytes()));
    if open || ok {
        next.run(req).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

/// Compares without stopping at the first difference (length is not secret).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn healthz() -> &'static str {
    "ok"
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use axum::{Router, routing::get};
    use tower::ServiceExt;

    use super::{OriginLock, constant_time_eq, router, with_timeout};

    const LIMIT: Duration = Duration::from_secs(5);

    async fn fetch(app: axum::Router, path: &str) -> (StatusCode, Vec<u8>) {
        let response = app
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, body.to_vec())
    }

    #[tokio::test]
    async fn healthz_returns_200_ok() {
        let (status, body) = fetch(router(None, None, LIMIT), "/healthz").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"ok");
    }

    #[tokio::test]
    async fn unknown_paths_are_404_without_a_static_dir() {
        let (status, _) = fetch(router(None, None, LIMIT), "/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn static_files_are_served_and_unknown_paths_get_index_html() {
        let dir = std::env::temp_dir().join(format!("static-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "<p>spa</p>").unwrap();
        std::fs::write(dir.join("app.js"), "1").unwrap();

        let (status, body) = fetch(router(Some(&dir), None, LIMIT), "/app.js").await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"1"[..]));
        let (_, body) = fetch(router(Some(&dir), None, LIMIT), "/some/client/route").await;
        assert_eq!(body, b"<p>spa</p>");
        let (status, body) = fetch(router(Some(&dir), None, LIMIT), "/healthz").await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"ok"[..]));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn locked() -> axum::Router {
        router(
            None,
            Some(OriginLock {
                header: "x-origin-verify".into(),
                value: "s3cret".into(),
            }),
            LIMIT,
        )
    }

    async fn get_with(app: axum::Router, path: &str, header: Option<&str>) -> StatusCode {
        let mut req = Request::get(path);
        if let Some(v) = header {
            req = req.header("X-Origin-Verify", v);
        }
        app.oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn origin_lock_rejects_missing_or_wrong_header_but_keeps_healthz_open() {
        assert_eq!(
            get_with(locked(), "/nope", None).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_with(locked(), "/nope", Some("wrong")).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_with(locked(), "/nope", Some("s3cret")).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(get_with(locked(), "/healthz", None).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_request_over_the_time_limit_gets_503() {
        let slow = Router::new().route(
            "/slow",
            get(|| async { tokio::time::sleep(Duration::from_secs(60)).await }),
        );
        let app = with_timeout(slow, Duration::from_millis(10));
        let response = app
            .oneshot(Request::get("/slow").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn constant_time_eq_compares_bytes() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
