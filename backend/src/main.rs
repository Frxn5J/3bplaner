mod api;
mod common;
mod community;
mod db;
mod prices;
mod scraper;

use std::net::SocketAddr;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let pool = db::connect().await?;
    tokio::spawn(scraper::run_forever(pool.clone()));

    // 127.0.0.1 for local work; containers set HOST=0.0.0.0 so the proxy can reach the backend.
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "3100".into());
    let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    // No CORS layer: the app and the API are served from the same address
    // (Vite's proxy in development, nginx in production).
    let app = api::router(pool.clone())
        .merge(community::router(pool.clone()))
        .merge(prices::router(pool));
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
