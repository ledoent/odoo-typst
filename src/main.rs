use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use tracing::{info, warn};

use odoo_typst::fonts::FontLibrary;
use odoo_typst::renderer::Renderer;
use odoo_typst::types::RenderRequest;

const USAGE: &str = "\
usage: odoo-typst                          serve on 127.0.0.1:$PORT (default 7777)
       odoo-typst render REQUEST.json OUT.pdf   render one request from a file
       odoo-typst source REQUEST.json           print the generated Typst program

ODOO_TYPST_BIND   address to listen on instead of 127.0.0.1
ODOO_TYPST_FONTS  font directories, separated by ':', searched before the system's
ODOO_TYPST_SYSTEM_FONTS  0 to use only those";

/// Reports with embedded images are large; the default limit is 2 MB.
const MAX_REQUEST: usize = 256 * 1024 * 1024;

fn renderer() -> Result<Renderer> {
    let dirs: Vec<PathBuf> = std::env::var_os("ODOO_TYPST_FONTS")
        .map(|v| std::env::split_paths(&v).filter(|dir| !dir.as_os_str().is_empty()).collect())
        .unwrap_or_default();
    let system = std::env::var("ODOO_TYPST_SYSTEM_FONTS").map_or(true, |v| v != "0");
    let fonts = FontLibrary::new(&dirs, system).context("cannot use ODOO_TYPST_FONTS")?;
    Ok(Renderer::new(fonts))
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

async fn render(State(renderer): State<Arc<Renderer>>, Json(req): Json<RenderRequest>) -> Response {
    let started = std::time::Instant::now();
    let documents = req.documents.len();
    let result = tokio::task::spawn_blocking(move || renderer.render(&req)).await;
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
            (HeaderName::from_static("x-render-warnings"), rendered.warnings.len().to_string()),
        ],
        rendered.pdf,
    )
        .into_response()
}

fn read_request(path: &str) -> Result<RenderRequest> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
    serde_json::from_str(&text).with_context(|| format!("{path} is not a render request"))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "odoo_typst=info".into()))
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["render", request, out] => {
            let rendered = renderer()?.render(&read_request(request)?)?;
            rendered.warnings.iter().for_each(|w| warn!("{w}"));
            info!("pages per document: {:?}", rendered.pages);
            return Ok(std::fs::write(out, rendered.pdf)?);
        }
        ["source", request] => {
            let (mut assets, mut warnings) = Default::default();
            print!("{}", renderer()?.source(&read_request(request)?, 1, &mut assets, &mut warnings)?);
            return Ok(());
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }

    let port: u16 = match std::env::var("PORT") {
        Ok(port) => port.parse().context("PORT is not a port number")?,
        Err(_) => 7777,
    };
    let bind = std::env::var("ODOO_TYPST_BIND").unwrap_or_else(|_| "127.0.0.1".into());
    let address = SocketAddr::new(bind.parse().context("ODOO_TYPST_BIND is not an address")?, port);
    let app = Router::new()
        .route("/health", get(health))
        .route("/render", post(render))
        .layer(DefaultBodyLimit::max(MAX_REQUEST))
        .with_state(Arc::new(renderer()?));
    let listener = tokio::net::TcpListener::bind(address).await?;
    info!("listening on {address}");
    axum::serve(listener, app).await?;
    Ok(())
}
