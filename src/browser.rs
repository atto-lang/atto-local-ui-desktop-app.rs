#[path = "index.rs"]
mod index;
#[path = "views.rs"]
mod views;

use axum::{
    extract::{Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Semaphore;

pub struct AppState {
    db: PathBuf,
    index: PathBuf,
    permits: Arc<Semaphore>,
}

impl AppState {
    pub fn new(db: PathBuf, index: PathBuf) -> Self {
        Self { db, index, permits: Arc::new(Semaphore::new(4)) }
    }
}

pub fn app(state: Arc<AppState>, host: &str, session: &str) -> Router {
    let host = host.to_owned();
    Router::new()
        .route(&format!("/{session}/"), get(home))
        .route(&format!("/{session}/units"), get(units))
        .route(&format!("/{session}/query"), get(query))
        .route("/assets/htmx.js", get(|| async {
            ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], include_str!("../assets/htmx.min.js"))
        }))
        .route("/assets/style.css", get(|| async {
            ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../assets/style.css"))
        }))
        .with_state(state)
        .layer(middleware::from_fn(move |req: Request, next: Next| {
            let host = host.clone();
            async move {
                let headers = req.headers();
                let exact_host = headers.get_all(header::HOST).iter().count() == 1
                    && headers.get(header::HOST).and_then(|v| v.to_str().ok()) == Some(host.as_str());
                let expected_origin = format!("http://{host}");
                let origin_ok = headers.get_all(header::ORIGIN).iter().count() <= 1
                    && headers.get(header::ORIGIN).is_none_or(|v| v.to_str().ok() == Some(expected_origin.as_str()));
                let site_ok = headers.get("sec-fetch-site").is_none_or(|v| matches!(v.to_str(), Ok("same-origin" | "none")));
                let mut response = if exact_host && origin_ok && site_ok {
                    next.run(req).await
                } else {
                    StatusCode::FORBIDDEN.into_response()
                };
                let h = response.headers_mut();
                h.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
                h.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
                h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
                h.insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"));
                h.insert(header::VARY, header::HeaderValue::from_static("HX-Request"));
                response
            }
        }))
}

#[derive(Deserialize, Default)]
struct Search { #[serde(default)] q: String }

#[derive(Deserialize, Default)]
struct Semantic { #[serde(default)] kind: String, #[serde(default)] target: String }

fn fragment(headers: &HeaderMap) -> bool {
    headers.get("hx-request").is_some_and(|v| v == "true")
}

async fn home(State(state): State<Arc<AppState>>) -> Response {
    units(State(state), HeaderMap::new(), Query(Search::default())).await
}

async fn units(State(state): State<Arc<AppState>>, headers: HeaderMap, Query(search): Query<Search>) -> Response {
    if search.q.len() > 512 || search.q.chars().any(char::is_control) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(permit) = state.permits.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let db = state.db.clone();
    let q = search.q.clone();
    let rows = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        index::units(&db, &q)
    }).await;
    let content = match rows {
        Ok(Ok(data)) => views::units(&data),
        _ => views::notice("Index unavailable, incompatible or busy. Run atto index update in your workspace, then retry."),
    };
    if fragment(&headers) { content.into_response() } else { views::page(content, &search.q, "symbol", "").into_response() }
}

async fn query(State(state): State<Arc<AppState>>, headers: HeaderMap, Query(input): Query<Semantic>) -> Response {
    let Ok(aql) = index::aql(&input.kind, &input.target) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(_permit) = state.permits.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let content = match index::semantic(&state.index, &state.db, &aql).await {
        Ok(value) => views::evidence(&value),
        Err(_) => views::notice("Semantic query unavailable or exceeded its budget. Check the installed atto-index version and database."),
    };
    if fragment(&headers) { content.into_response() } else { views::page(content, "", &input.kind, &input.target).into_response() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{Body, to_bytes}, http::Request};
    use tower::ServiceExt;

    #[tokio::test]
    async fn host_session_and_fragment_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.sqlite");
        index::fixture(&db);
        let router = app(Arc::new(AppState::new(db, "unused".into())), "127.0.0.1:1234", "test-session");
        for (path, host, origin, expected) in [
            ("/test-session/", "evil.example", None, 403),
            ("/test-session/", "127.0.0.1:1234", Some("https://evil.example"), 403),
            ("/wrong/", "127.0.0.1:1234", None, 404),
            ("/test-session/query?kind=sql", "127.0.0.1:1234", None, 400),
            ("/test-session/", "127.0.0.1:1234", None, 200),
            ("/test-session/units?q=pay", "127.0.0.1:1234", None, 200),
        ] {
            let mut request = Request::builder().uri(path).header("host", host);
            if let Some(origin) = origin { request = request.header("origin", origin); }
            let response = router.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status().as_u16(), expected);
            assert_eq!(response.headers()["cache-control"], "no-store");
            if expected == 200 {
                let body = to_bytes(response.into_body(), 65536).await.unwrap();
                let body = String::from_utf8(body.to_vec()).unwrap();
                assert!(body.contains("<!DOCTYPE html>"));
                assert!(body.contains("pay.atto"));
            }
        }
        let response = router.oneshot(Request::builder().uri("/test-session/units?q=pay").header("host", "127.0.0.1:1234").header("hx-request", "true").body(Body::empty()).unwrap()).await.unwrap();
        let body = to_bytes(response.into_body(), 65536).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(!body.contains("<!DOCTYPE html>"));
        assert!(body.contains("pay.atto"));
    }
}
