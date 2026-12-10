mod altcha;
mod api;
mod common;
mod community;
mod db;
mod irrepetibles;
mod moderation;
mod photo_check;
mod prices;
mod scraper;
mod seed;

use std::net::SocketAddr;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let pool = db::connect().await?;
    seed::from_env(&pool).await?;
    tokio::spawn(scraper::run_forever(pool.clone()));

    // 127.0.0.1 for local work; containers set HOST=0.0.0.0 so the proxy can reach the backend.
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "3100".into());
    let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    // No CORS layer: the app and the API are served from the same address
    // (Vite's proxy in development, nginx in production).
    let altcha = altcha::Altcha::new();
    let app = api::router(pool.clone())
        .merge(community::router(pool.clone(), altcha.clone(), photo_check::PhotoCheck::from_env()))
        .merge(irrepetibles::router(pool.clone(), altcha.clone(), photo_check::PhotoCheck::from_env()))
        .merge(moderation::router(pool.clone()))
        .merge(altcha::router(altcha.clone()))
        .merge(prices::router(pool, altcha));
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
