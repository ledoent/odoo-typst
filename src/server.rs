//! The HTTP side: `/health` and `/render`.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use tokio::sync::Semaphore;
use tracing::{info, warn};

use crate::renderer::Renderer;
use crate::types::RenderRequest;

/// Reports with embedded images are large; the default limit is 2 MB.
const MAX_REQUEST: usize = 256 * 1024 * 1024;

struct Server {
    renderer: Renderer,
    /// One print keeps one core busy. More at once would not be faster, and each needs
    /// its own memory, so the others wait.
    slots: Arc<Semaphore>,
}

pub fn app(renderer: Renderer) -> Router {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let server = Server { renderer, slots: Arc::new(Semaphore::new(cores)) };
    Router::new()
        .route("/health", get(health))
        .route("/render", post(render))
        .layer(DefaultBodyLimit::max(MAX_REQUEST))
        .with_state(Arc::new(server))
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

async fn render(State(server): State<Arc<Server>>, Json(request): Json<RenderRequest>) -> Response {
    let slot = server.slots.clone().acquire_owned().await.expect("the semaphore is never closed");
    let started = Instant::now();
    let documents = request.documents.len();
    let print = move || {
        let _slot = slot; // held to the end, even if the one who asked has gone
        server.renderer.render(&request)
    };
    let result = tokio::task::spawn_blocking(print).await;
    let rendered = match result {
        Ok(Ok(rendered)) => rendered,
        Ok(Err(error)) => {
            warn!("render failed: {error:#}");
            return (StatusCode::UNPROCESSABLE_ENTITY, format!("{error:#}")).into_response();
        }
        Err(_) => {
            warn!("render panicked");
            return (StatusCode::INTERNAL_SERVER_ERROR, "the renderer crashed").into_response();
        }
    };
    for warning in &rendered.warnings {
        warn!("{warning}");
    }
    let pages: Vec<String> = rendered.pages.iter().map(usize::to_string).collect();
    info!(
        "{documents} document(s), {} page(s), {} ms",
        rendered.pages.iter().sum::<usize>(),
        started.elapsed().as_millis()
    );
    (
        [
            (header::CONTENT_TYPE, "application/pdf".to_string()),
            (HeaderName::from_static("x-document-pages"), pages.join(",")),
        ],
        rendered.pdf,
    )
        .into_response()
}
