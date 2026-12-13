//! Opt-in real index interoperability; no synthetic schema substitution.
use std::{path::PathBuf, process::Command};
use axum::{body::{Body,to_bytes}, http::Request};
use tower::ServiceExt;
use atto_local_ui::{app,AppState};

#[tokio::test]
#[ignore = "requires independently built compatible attoc and atto-index executables"]
async fn compiler_generated_index() {
    let attoc = PathBuf::from(std::env::var_os("ATTO_TEST_ATTOC").expect("ATTO_TEST_ATTOC"));
    let index = PathBuf::from(std::env::var_os("ATTO_TEST_INDEX").expect("ATTO_TEST_INDEX"));
    let source = PathBuf::from(std::env::var_os("ATTO_TEST_SOURCE").expect("ATTO_TEST_SOURCE: known compatible Atto source"));
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.atto");
    std::fs::copy(source, &input).unwrap();
    let db = dir.path().join(".atto/index/static.sqlite");
    let status = Command::new(&index).args(["update", ".","--attoc"]).arg(attoc).current_dir(dir.path()).status().unwrap();
    assert!(status.success());
    assert!(db.is_file());
    let raw = Command::new(&index).args(["aql-preview","FROM index.manifest","--db"]).arg(&db).output().unwrap();
    assert!(raw.status.success());
    let _: serde_json::Value = serde_json::from_slice(&raw.stdout).unwrap();
    let router = app(std::sync::Arc::new(AppState::new(db,index)), "127.0.0.1:1234", "fixture");
    for (path,needle) in [("/fixture/","input.atto"),("/fixture/query?kind=manifest","Semantic evidence")] {
        let response = router.clone().oneshot(Request::builder().uri(path).header("host","127.0.0.1:1234").body(Body::empty()).unwrap()).await.unwrap();
        assert!(response.status().is_success());
        let html = String::from_utf8(to_bytes(response.into_body(),2*1024*1024).await.unwrap().to_vec()).unwrap();
        assert!(html.contains(needle));
        assert!(!html.contains("Index unavailable"));
    }
}
