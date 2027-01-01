mod auth_routes;
mod config;
mod db;
mod fanout;
mod mobile_routes;
mod odoo_client;
mod sla_watchdog;
mod sync_engine;
mod webhook;
mod ws_hub;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use shared::{EventSource, SyncFreshnessStatus};
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::{error, info, warn};

use crate::config::AppConfig;
use crate::odoo_client::OdooClient;
use crate::ws_hub::WsHub;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub pool: SqlitePool,
    pub odoo: OdooClient,
    pub sync_lock: Arc<Mutex<()>>,
    pub ws_hub: WsHub,
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    service: &'static str,
    version: &'static str,
    bind: String,
    odoo_auth_mode: &'static str,
    web_ui_enabled: bool,
    db_ok: bool,
    org_employees_count: i64,
    wo_snapshots_count: i64,
    retention_days: i64,
    sync_status: SyncFreshnessStatus,
}

async fn health_handler(State(state): State<AppState>) -> (StatusCode, Json<HealthResponse>) {
    let wo_count = db::count_wo_snapshots(&state.pool).await;
    let org_count = db::count_org_employees(&state.pool).await.unwrap_or(0);
    let sync_status = db::get_sync_freshness(&state.pool).await.unwrap_or_default();
    let (db_ok, count) = match wo_count {
        Ok(c) => (true, c),
        Err(_) => (false, 0),
    };
    let status = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let web_ui_enabled = Path::new(&state.config.web_dist_dir)
        .join("index.html")
        .is_file();
    (
        status,
        Json(HealthResponse {
            ok: db_ok,
            service: "ioh-monitor-server",
            version: env!("CARGO_PKG_VERSION"),
            bind: state.config.server_bind.clone(),
            odoo_auth_mode: state.config.odoo_auth_mode(),
            web_ui_enabled,
            db_ok,
            org_employees_count: org_count,
            wo_snapshots_count: count,
            retention_days: state.config.retention_days,
            sync_status,
        }),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,server=debug,tower_http=info".into()),
        )
        .init();

    let config = Arc::new(AppConfig::from_env());
    info!(
        bind = %config.server_bind,
        sqlite = %config.sqlite_path,
        odoo = %config.odoo_base_url,
        odoo_auth_mode = config.odoo_auth_mode(),
        retention_days = config.retention_days,
        "Starting IOH Controller Monitoring Frontend Server"
    );

    let pool = db::init_pool(&config.sqlite_path).await?;
    info!("SQLite WAL database initialized & migrated");

    let odoo = OdooClient::from_config(&config)?;
    match odoo.verify_service_auth().await {
        Ok(prof) => info!(
            service_user = %prof.login,
            role = ?prof.primary_role,
            auth_mode = config.odoo_auth_mode(),
            "Verified Odoo 20 LAN service connection"
        ),
        Err(err) => warn!(
            ?err,
            auth_mode = config.odoo_auth_mode(),
            "Odoo 20 service auth check failed at startup (server will keep running)"
        ),
    }

    // Spawn 30-day rolling retention pruning job (PRD §3.2)
    {
        let prune_pool = pool.clone();
        let retention_days = config.retention_days;
        let interval_sec = config.prune_interval_sec.max(60);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval_sec));
            loop {
                ticker.tick().await;
                match db::prune_old_records(&prune_pool, retention_days).await {
                    Ok(stats) => info!(
                        deleted_snapshots = stats.deleted_snapshots,
                        deleted_notifications = stats.deleted_notifications,
                        deleted_sessions = stats.deleted_sessions,
                        retention_days,
                        "SQLite retention pruning completed"
                    ),
                    Err(err) => error!(?err, "SQLite retention pruning failed"),
                }
            }
        });
    }

    let sync_lock = Arc::new(Mutex::new(()));
    let ws_hub = WsHub::new();

    // Spawn Fallback Poller background job (PRD §3.3 — keeps cache synced even if trigger-sync missed)
    {
        let poll_pool = pool.clone();
        let poll_odoo = odoo.clone();
        let poll_lock = sync_lock.clone();
        let poll_hub = ws_hub.clone();
        let interval_sec = config.fallback_poll_interval_sec.max(30);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval_sec));
            info!(interval_sec, "Fallback Poller started");
            loop {
                ticker.tick().await;
                let _guard = poll_lock.lock().await;
                match sync_engine::run_delta_sync(
                    &poll_pool,
                    &poll_odoo,
                    "fallback_poll",
                    None,
                    false,
                )
                .await
                {
                    Ok(report) => {
                        let persisted_notifs =
                            if !report.is_initial_seed && !report.changes.is_empty() {
                                match fanout::process_changes(
                                    &poll_pool,
                                    &report.changes,
                                    EventSource::FallbackPoll,
                                    Some(&report.sync_batch_id),
                                    false,
                                )
                                .await
                                {
                                    Ok(res) => {
                                        poll_hub.dispatch_fanout(&res).await;
                                        res.persisted_count
                                    }
                                    Err(err) => {
                                        error!(?err, "Fallback Poller fan-out failed");
                                        0
                                    }
                                }
                            } else {
                                0
                            };
                        if let Ok(status) = db::get_sync_freshness(&poll_pool).await {
                            poll_hub.broadcast_sync_status(status).await;
                        }
                        info!(
                            batch_id = %report.sync_batch_id,
                            org_synced = report.org_synced,
                            wo_scanned = report.wo_scanned,
                            wo_upserted = report.wo_upserted,
                            wo_unchanged = report.wo_unchanged,
                            changes = report.changes.len(),
                            persisted_notifs,
                            is_initial_seed = report.is_initial_seed,
                            "Fallback Poller delta sync completed"
                        );
                    }
                    Err(err) => warn!(
                        ?err,
                        "Fallback Poller sync failed (will retry on next interval)"
                    ),
                }
            }
        });
    }

    // Spawn Proactive SLA Watchdog (PRD §3.5 — scans local SQLite every 60s)
    sla_watchdog::spawn_sla_watchdog(
        pool.clone(),
        ws_hub.clone(),
        config.sla_watchdog_interval_sec,
    );

    let state = AppState {
        config: config.clone(),
        pool,
        odoo,
        sync_lock,
        ws_hub,
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/internal/trigger-sync", post(webhook::trigger_sync_handler))
        .route("/webhooks/odoo/ioh", post(webhook::odoo_webhook_handler))
        .route("/api/mobile/auth/login", post(auth_routes::login_handler))
        .route("/api/mobile/auth/me", get(auth_routes::me_handler))
        .route("/api/mobile/auth/logout", post(auth_routes::logout_handler))
        .route("/api/mobile/sync/status", get(mobile_routes::sync_status_handler))
        .route(
            "/api/mobile/dashboard/summary",
            get(mobile_routes::dashboard_summary_handler),
        )
        .route(
            "/api/mobile/workorders",
            get(mobile_routes::list_workorders_handler),
        )
        .route(
            "/api/mobile/workorders/{id}",
            get(mobile_routes::workorder_detail_handler),
        )
        .route(
            "/api/mobile/notifications",
            get(mobile_routes::list_notifications_handler),
        )
        .route(
            "/api/mobile/notifications/read",
            post(mobile_routes::mark_notifications_read_handler),
        )
        .route(
            "/api/mobile/preferences/notifications",
            get(mobile_routes::get_notif_prefs_handler).put(mobile_routes::put_notif_prefs_handler),
        )
        .route("/ws/mobile/stream", get(ws_hub::ws_stream_handler))
        .with_state(state);

    let index_html = Path::new(&config.web_dist_dir).join("index.html");
    let app = if index_html.is_file() {
        info!(dir = %config.web_dist_dir, "Serving static Dioxus Web UI bundle on root '/'");
        let serve_spa =
            ServeDir::new(&config.web_dist_dir).fallback(ServeFile::new(index_html));
        app.fallback_service(serve_spa)
    } else {
        info!(
            dir = %config.web_dist_dir,
            "No static Web UI bundle found (API-only mode; run scripts/build_production.sh to enable)"
        );
        app
    };

    let app = app.layer(cors).layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&config.server_bind).await?;
    info!("Listening on http://{}", config.server_bind);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    info!("Shutdown signal received, stopping server cleanly");
}
