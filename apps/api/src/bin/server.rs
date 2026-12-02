use clean_savar_api::{
    build_router,
    config::AppConfig,
    db::{init_pool_with_config, AppState},
    routes::auth::spawn_retention_purge_task,
};
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();

    if std::env::var("RUST_LOG").is_err() {
        std::env::set_var("RUST_LOG", "info,clean_savar_api=debug,tower_http=debug");
    }
    tracing_subscriber::fmt::init();

    let cfg = AppConfig::from_env().map_err(|err| {
        eprintln!("Configuration error: {err}");
        err
    })?;

    tracing::info!("Connecting to PostGIS database");
    let pool = init_pool_with_config(
        &cfg.database_url,
        cfg.db_max_connections,
        cfg.db_acquire_timeout_secs,
        cfg.db_statement_timeout_ms,
    )
    .await?;

    let state = AppState::from_parts(pool, &cfg);
    if state.storage.is_local() {
        tokio::fs::create_dir_all(&cfg.upload_dir).await?;
    }
    spawn_retention_purge_task(state.clone(), cfg.retention_purge_interval_hours);

    let bind_addr: SocketAddr = cfg
        .bind_addr
        .parse()
        .unwrap_or_else(|_| "0.0.0.0:8080".parse().unwrap());

    let app = build_router(state, &cfg);

    tracing::info!(%bind_addr, "Clean Savar standalone REST API listening");

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}
