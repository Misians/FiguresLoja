use std::sync::Arc;

use figures_loja_backend::{
    AppState, build_router,
    config::AppConfig,
    db::{create_pool, run_migrations, seed_admin_if_configured, seed_sample_products},
};
use tokio::net::TcpListener;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("figures_loja_backend=info,tower_http=info")),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Arc::new(AppConfig::from_env());

    let pool = create_pool(&config.database_url)
        .await
        .expect("failed to initialize SQLite connection pool");

    run_migrations(&pool)
        .await
        .expect("failed to run SQLite database migrations");

    seed_sample_products(&pool)
        .await
        .expect("failed to seed sample products");

    seed_admin_if_configured(&pool, &config)
        .await
        .expect("failed to seed configured admin user");

    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind TCP listener on {addr}: {e}"));

    tracing::info!("FiguresLoja backend listening on http://{addr}");

    let app = build_router(AppState { pool, config });
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server exited unexpectedly");
}

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::error!(error = %err, "failed to install Ctrl+C signal handler");
    }
    tracing::info!("shutdown signal received, draining server...");
}
