//! The HTTP router.

use std::path::Path;

use axum::{Router, routing::get};
use tower_http::services::{ServeDir, ServeFile};

/// Builds the router. Add routes here; keep `/healthz` cheap and dependency-free.
///
/// With `static_dir`, every path no route handles is served from that directory and unknown
/// paths fall back to its `index.html`, so a single-page app can use client-side routes.
pub fn router(static_dir: Option<&Path>) -> Router {
    let router = Router::new().route("/healthz", get(healthz));
    match static_dir {
        Some(dir) => router
            .fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html")))),
        None => router,
    }
}

async fn healthz() -> &'static str {
    "ok"
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::router;

    async fn get(app: axum::Router, path: &str) -> (StatusCode, Vec<u8>) {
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
        let (status, body) = get(router(None), "/healthz").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"ok");
    }

    #[tokio::test]
    async fn unknown_paths_are_404_without_a_static_dir() {
        let (status, _) = get(router(None), "/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn static_files_are_served_and_unknown_paths_get_index_html() {
        let dir = std::env::temp_dir().join(format!("static-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "<p>spa</p>").unwrap();
        std::fs::write(dir.join("app.js"), "1").unwrap();

        let (status, body) = get(router(Some(&dir)), "/app.js").await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"1"[..]));
        let (_, body) = get(router(Some(&dir)), "/some/client/route").await;
        assert_eq!(body, b"<p>spa</p>");
        let (status, body) = get(router(Some(&dir)), "/healthz").await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"ok"[..]));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
