use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result};
use tokio::signal::unix::{signal, SignalKind};
use tracing::{info, warn};

use odoo_typst::fonts::FontLibrary;
use odoo_typst::renderer::Renderer;
use odoo_typst::server;
use odoo_typst::types::RenderRequest;

const USAGE: &str = "\
usage: odoo-typst                          serve on 127.0.0.1:$PORT (default 7777)
       odoo-typst render REQUEST.json OUT.pdf   render one request from a file
       odoo-typst source REQUEST.json           print the generated Typst program

ODOO_TYPST_BIND   address to listen on instead of 127.0.0.1
ODOO_TYPST_FONTS  font directories, separated by ':', searched before the system's
ODOO_TYPST_SYSTEM_FONTS  0 to use only those";

fn renderer() -> Result<Renderer> {
    let dirs: Vec<PathBuf> = std::env::var_os("ODOO_TYPST_FONTS")
        .map(|v| std::env::split_paths(&v).filter(|dir| !dir.as_os_str().is_empty()).collect())
        .unwrap_or_default();
    let system = std::env::var("ODOO_TYPST_SYSTEM_FONTS").map_or(true, |v| v != "0");
    let fonts = FontLibrary::new(&dirs, system).context("cannot use ODOO_TYPST_FONTS")?;
    Ok(Renderer::new(fonts))
}

fn read_request(path: &str) -> Result<RenderRequest> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
    serde_json::from_str(&text).with_context(|| format!("{path} is not a render request"))
}

/// Until someone asks the service to stop. As the first process of a container it would
/// otherwise ignore the request. The prints under way are finished first.
async fn stopped() {
    let mut terminate = signal(SignalKind::terminate()).expect("can listen for SIGTERM");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    info!("stopping");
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
    let app = server::app(renderer()?);
    let listener = tokio::net::TcpListener::bind(address).await?;
    info!("listening on {address}");
    axum::serve(listener, app).with_graceful_shutdown(stopped()).await?;
    Ok(())
}
