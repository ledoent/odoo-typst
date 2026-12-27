//! The HTTP side, without a network: what Odoo's module relies on.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use odoo_typst::fonts::FontLibrary;
use odoo_typst::renderer::Renderer;
use odoo_typst::server::app;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn send(request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let app = app(Renderer::new(FontLibrary::new(&[], false).unwrap()));
    let (head, body) = app.oneshot(request).await.unwrap().into_parts();
    (head.status, head.headers, body.collect().await.unwrap().to_bytes().to_vec())
}

async fn render(request: Value) -> (StatusCode, HeaderMap, Vec<u8>) {
    let post = Request::post("/render").header("content-type", "application/json");
    send(post.body(Body::from(request.to_string())).unwrap()).await
}

#[tokio::test]
async fn health_says_ok() {
    let (status, _, body) = send(Request::get("/health").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["status"], "ok");
}

#[tokio::test]
async fn a_print_says_how_many_pages_each_document_takes() {
    let two = r#"<p>1</p><p style="page-break-before: always">2</p>"#;
    let (status, headers, body) =
        render(json!({ "documents": [{ "body": two }, { "body": "<p>x</p>", "header": null }] }))
            .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(headers["x-document-pages"], "2,1");
    assert!(body.starts_with(b"%PDF-"));
}

/// The module shows the text of the answer to the user.
#[tokio::test]
async fn errors_say_what_is_wrong() {
    for (request, part) in [
        (json!({ "documents": [] }), "no documents"),
        (json!({}), "documents"),
        (json!({ "documents": [{ "body": "" }], "paperformat": { "format": "A99" } }), "A99"),
    ] {
        let (status, _, body) = render(request).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains(part), "{text}");
    }
}

/// Axum's own limit is 2 MB. One photo is more than that.
#[tokio::test]
async fn requests_can_be_large() {
    let body = format!("<!--{}--><p>x</p>", "x".repeat(5_000_000));
    assert_eq!(render(json!({ "documents": [{ "body": body }] })).await.0, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn more_prints_than_cores_all_finish() {
    let app = app(Renderer::new(FontLibrary::new(&[], false).unwrap()));
    let count = 2 * std::thread::available_parallelism().unwrap().get();
    let prints: Vec<_> = (0..count)
        .map(|_| {
            let post = Request::post("/render").header("content-type", "application/json");
            let body = json!({ "documents": [{ "body": "<p>x</p>" }] }).to_string();
            tokio::spawn(app.clone().oneshot(post.body(Body::from(body)).unwrap()))
        })
        .collect();
    for print in prints {
        assert_eq!(print.await.unwrap().unwrap().status(), StatusCode::OK);
    }
}
