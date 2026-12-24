//! The HTTP router.

use std::time::Duration;

use axum::http::StatusCode;
use axum::{Router, routing::get};
use tower_http::timeout::TimeoutLayer;

/// Builds the router. Add routes here; keep `/healthz` cheap and dependency-free.
/// Every request is cut off after `timeout`.
pub fn router(timeout: Duration) -> Router {
    with_timeout(Router::new().route("/healthz", get(healthz)), timeout)
}

/// Answers 503 when a request takes longer than `timeout`, so a stuck handler frees its caller.
fn with_timeout(router: Router, timeout: Duration) -> Router {
    router.layer(TimeoutLayer::with_status_code(
        StatusCode::SERVICE_UNAVAILABLE,
        timeout,
    ))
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

    use super::{router, with_timeout};

    const LIMIT: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn healthz_returns_200_ok() {
        let request = Request::get("/healthz").body(Body::empty()).unwrap();
        let response = router(LIMIT).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 64).await.unwrap();
        assert_eq!(&body[..], b"ok");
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

    #[tokio::test]
    async fn unknown_paths_are_404() {
        let request = Request::get("/nope").body(Body::empty()).unwrap();
        let response = router(LIMIT).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
