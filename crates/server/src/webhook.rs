use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use shared::{EventSource, TriggerSyncRequest, TriggerSyncResponse};
use tracing::{error, info, warn};

use crate::auth_routes::api_error;
use crate::{db, fanout, sync_engine, AppState};

type HmacSha256 = Hmac<Sha256>;

/// Compute HMAC-SHA256 signature formatted as `sha256=<lowercase hex>`
/// (matches Odoo `fm.webhook.config._compute_hmac_signature` and `sync_teleows_to_odoo.sh`).
#[cfg(test)]
pub fn compute_hmac_signature(secret: &str, body: &[u8]) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any size");
    mac.update(body);
    let digest = mac.finalize().into_bytes();
    format!("sha256={}", hex::encode(digest))
}

/// Constant-time verification of `sha256=<hex>` header against raw request body.
pub fn verify_hmac_signature(secret: &str, header_val: Option<&str>, body: &[u8]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Some(raw_sig) = header_val.map(str::trim) else {
        return false;
    };
    let hex_part = raw_sig
        .strip_prefix("sha256=")
        .or_else(|| raw_sig.strip_prefix("SHA256="))
        .unwrap_or("");
    if hex_part.is_empty() {
        return false;
    }
    let Ok(provided_bytes) = hex::decode(hex_part) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&provided_bytes).is_ok()
}

/// `POST /internal/trigger-sync` (PRD §3.3).
/// Called by `sync_teleows_to_odoo.sh` right after TeleOWS batch import finishes.
pub async fn trigger_sync_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<TriggerSyncResponse>, Response> {
    let sig = headers
        .get("x-internal-signature")
        .and_then(|v| v.to_str().ok());

    if !verify_hmac_signature(&state.config.internal_sync_secret, sig, &body) {
        warn!("Rejected /internal/trigger-sync with invalid X-Internal-Signature");
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_signature",
            "Invalid or missing X-Internal-Signature header.",
        ));
    }

    let req: TriggerSyncRequest = serde_json::from_slice(&body).map_err(|e| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            format!("Invalid TriggerSyncRequest JSON: {e}"),
        )
    })?;

    let mode = if req.mode.trim().is_empty() {
        "hourly"
    } else {
        req.mode.trim()
    };

    let _guard = state.sync_lock.lock().await;

    // Always record TeleOWS pull timestamp even when teleows_row_count == 0
    // so FreshnessBar stays green during quiet hours / Sundays (PRD §3.3).
    if !req.teleows_pulled_at_utc.trim().is_empty() {
        let _ = db::set_sync_state_value(
            &state.pool,
            "last_teleows_pull_at_utc",
            req.teleows_pulled_at_utc.trim(),
        )
        .await;
    }

    let existing_snapshots = db::count_wo_snapshots(&state.pool).await.unwrap_or(0);
    let should_pull = req.teleows_row_count > 0 || existing_snapshots == 0;

    if !should_pull {
        let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let _ = db::set_sync_state_value(&state.pool, "last_server_sync_at_utc", &now_utc).await;
        let _ = db::set_sync_state_value(&state.pool, "last_sync_mode", mode).await;
        let _ = db::set_sync_state_value(&state.pool, "last_sync_changed_count", "0").await;
        let _ = db::set_sync_state_value(&state.pool, "last_sync_status", "ok").await;

        let sync_status = db::get_sync_freshness(&state.pool).await.unwrap_or_default();
        state.ws_hub.broadcast_sync_status(sync_status.clone()).await;
        info!(
            mode,
            region = %req.region,
            project_code = %req.project_code,
            teleows_row_count = 0,
            "Recorded zero-row TeleOWS batch sync freshness"
        );
        return Ok(Json(TriggerSyncResponse {
            ok: true,
            sync_batch_id: None,
            synced_count: 0,
            changed_count: 0,
            sync_status,
        }));
    }

    match sync_engine::run_delta_sync(
        &state.pool,
        &state.odoo,
        mode,
        Some(req.teleows_pulled_at_utc.trim()),
        false,
    )
    .await
    {
        Ok(report) => {
            let is_daily = report.mode.eq_ignore_ascii_case("daily");
            let source = if is_daily {
                EventSource::DailyReconcile
            } else {
                EventSource::TriggerSync
            };
            let persisted_notifs = if !report.is_initial_seed && !report.changes.is_empty() {
                match fanout::process_changes(
                    &state.pool,
                    &report.changes,
                    source,
                    Some(&report.sync_batch_id),
                    is_daily,
                )
                .await
                {
                    Ok(res) => {
                        state.ws_hub.dispatch_fanout(&res).await;
                        res.persisted_count
                    }
                    Err(err) => {
                        error!(?err, "Fan-out failed after trigger-sync");
                        0
                    }
                }
            } else {
                0
            };
            let sync_status = db::get_sync_freshness(&state.pool).await.unwrap_or_default();
            state.ws_hub.broadcast_sync_status(sync_status.clone()).await;
            info!(
                batch_id = %report.sync_batch_id,
                mode = %report.mode,
                region = %req.region,
                wo_upserted = report.wo_upserted,
                changes = report.changes.len(),
                persisted_notifs,
                is_initial_seed = report.is_initial_seed,
                "Triggered delta sync succeeded"
            );
            Ok(Json(TriggerSyncResponse {
                ok: true,
                sync_batch_id: Some(report.sync_batch_id),
                synced_count: report.wo_upserted as i64,
                changed_count: report.changes.len() as i64,
                sync_status,
            }))
        }
        Err(err) => {
            error!(?err, mode, "Triggered delta sync failed");
            Err(api_error(
                StatusCode::BAD_GATEWAY,
                "sync_failed",
                format!("Failed syncing from Odoo 20: {err}"),
            ))
        }
    }
}

#[derive(Debug, Deserialize)]
struct OdooWebhookPayload {
    event: String,
    #[serde(default)]
    workorder: Option<OdooWebhookWorkorder>,
}

#[derive(Debug, Deserialize)]
struct OdooWebhookWorkorder {
    id: i64,
}

#[derive(Debug, Serialize)]
pub struct OdooWebhookResponse {
    pub ok: bool,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pong: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_types: Option<Vec<String>>,
}

/// `POST /webhooks/odoo/ioh` (PRD §3.3).
/// Receives HMAC-SHA256 signed push webhooks from Odoo 20 `fm.webhook.config`
/// (`ping`, `dispatch`, `reassign`, `cancel`).
pub async fn odoo_webhook_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<OdooWebhookResponse>, Response> {
    let sig = headers
        .get("x-ioh-signature")
        .and_then(|v| v.to_str().ok());

    if !verify_hmac_signature(&state.config.odoo_webhook_secret, sig, &body) {
        warn!("Rejected /webhooks/odoo/ioh with invalid X-IOH-Signature");
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_signature",
            "Invalid or missing X-IOH-Signature header.",
        ));
    }

    let payload: OdooWebhookPayload = serde_json::from_slice(&body).map_err(|e| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            format!("Invalid Odoo webhook payload: {e}"),
        )
    })?;

    if payload.event.eq_ignore_ascii_case("ping") {
        info!("Received valid Odoo webhook ping");
        return Ok(Json(OdooWebhookResponse {
            ok: true,
            event: "ping".into(),
            pong: Some(true),
            task_id: None,
            changed_count: None,
            change_types: None,
        }));
    }

    let Some(wo) = payload.workorder else {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "missing_workorder",
            "Webhook payload missing 'workorder.id'.",
        ));
    };

    let _guard = state.sync_lock.lock().await;

    match sync_engine::sync_single_workorder(&state.pool, &state.odoo, wo.id).await {
        Ok(changes) => {
            let persisted_notifs = if !changes.is_empty() {
                match fanout::process_changes(
                    &state.pool,
                    &changes,
                    EventSource::Webhook,
                    None,
                    false,
                )
                .await
                {
                    Ok(res) => {
                        state.ws_hub.dispatch_fanout(&res).await;
                        res.persisted_count
                    }
                    Err(err) => {
                        error!(?err, task_id = wo.id, "Fan-out failed after Odoo webhook");
                        0
                    }
                }
            } else {
                0
            };
            if let Ok(sync_status) = db::get_sync_freshness(&state.pool).await {
                state.ws_hub.broadcast_sync_status(sync_status).await;
            }
            let kinds: Vec<String> = changes
                .iter()
                .map(|c| c.change_type.as_str().to_string())
                .collect();
            info!(
                event = %payload.event,
                task_id = wo.id,
                changed_count = changes.len(),
                persisted_notifs,
                "Processed Odoo manual webhook event"
            );
            Ok(Json(OdooWebhookResponse {
                ok: true,
                event: payload.event,
                pong: None,
                task_id: Some(wo.id),
                changed_count: Some(changes.len()),
                change_types: Some(kinds),
            }))
        }
        Err(err) => {
            error!(?err, task_id = wo.id, event = %payload.event, "Odoo webhook sync failed");
            Err(api_error(
                StatusCode::BAD_GATEWAY,
                "webhook_sync_failed",
                format!("Failed pulling WO {} from Odoo: {err}", wo.id),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use tokio::sync::Mutex;

    use super::*;
    use crate::config::AppConfig;
    use crate::odoo_client::OdooClient;

    #[test]
    fn test_hmac_signature_verification() {
        let secret = "super_secret_key_123";
        let payload = br#"{"mode":"hourly","teleows_row_count":0}"#;
        let sig = compute_hmac_signature(secret, payload);
        assert!(sig.starts_with("sha256="));
        assert!(verify_hmac_signature(secret, Some(&sig), payload));
        assert!(!verify_hmac_signature(secret, Some("sha256=deadbeef"), payload));
        assert!(!verify_hmac_signature(secret, None, payload));
        assert!(!verify_hmac_signature("wrong_secret", Some(&sig), payload));
        assert!(!verify_hmac_signature(secret, Some(&sig), b"tampered"));
    }

    async fn spawn_test_server_with_mock_odoo() -> (String, AppState) {
        let mock_odoo = Router::new()
            .route(
                "/json/2/hr.employee/search_read",
                post(|| async {
                    Json(json!([
                        {"id": 20, "name": "RTS Batang", "user_id": [20, "RTS"], "job_id": [4, "RTS"], "parent_id": false, "x_external_code": "rts01", "x_home_region_id": [3, "CJ"]}
                    ]))
                }),
            )
            .route(
                "/api/v1/ioh/workorders",
                get(|| async {
                    Json(json!({
                        "ok": true,
                        "meta": {"total": 1, "count": 1, "limit": 200, "offset": 0, "has_more": false, "server_time_utc": "2026-12-20T09:00:00Z"},
                        "items": [{"id": 2001, "write_date": "2026-12-20T08:55:00Z"}]
                    }))
                }),
            )
            .route(
                "/api/v1/ioh/workorders/{id}",
                get(|| async {
                    Json(json!({
                        "ok": true,
                        "workorder": {
                            "id": 2001, "ticket_no": "CM-20261220-2001", "name": "Power Down",
                            "wo_type": {"id": 1, "code": "CM", "name": "CM"},
                            "project": {"id": 3, "name": "IOH CJ", "code": "PRJ-IOH-CJ"},
                            "stage": {"id": 2, "code": "dispatched", "name": "dispatched"},
                            "sla_status": "normal", "sla_minutes": 240,
                            "sla_target_at": "2026-12-20T12:00:00Z",
                            "assigned_fmes": [{"id": 55, "name": "FME Budi", "user_id": 55, "manager_id": 20}],
                            "site": {"id": 50, "site_code": "14BTG0001", "name": "BATANG_SITE", "priority": {"id": 1, "code": "CRITICAL", "name": "Critical"}, "default_rts": {"id": 20, "name": "RTS Batang"}},
                            "events": [], "attachments": [],
                            "write_date": "2026-12-20T08:55:00Z"
                        }
                    }))
                }),
            );

        let odoo_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let odoo_addr = odoo_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(odoo_listener, mock_odoo).await;
        });

        let pool = db::init_pool(":memory:").await.unwrap();
        let cfg = Arc::new(AppConfig {
            server_bind: "127.0.0.1:0".into(),
            sqlite_path: ":memory:".into(),
            odoo_base_url: format!("http://{odoo_addr}"),
            odoo_service_api_key: Some("mock_rpc_key".into()),
            odoo_service_login: None,
            odoo_service_password: None,
            odoo_project_code: "PRJ-IOH-CJ".into(),
            internal_sync_secret: "internal_test_secret".into(),
            odoo_webhook_secret: "webhook_test_secret".into(),
            fallback_poll_interval_sec: 300,
            sla_watchdog_interval_sec: 60,
            prune_interval_sec: 21600,
            retention_days: 30,
            web_dist_dir: "./web_dist".into(),
        });
        let odoo = OdooClient::from_config(&cfg).unwrap();
        let state = AppState {
            config: cfg,
            pool,
            odoo,
            sync_lock: Arc::new(Mutex::new(())),
            ws_hub: crate::ws_hub::WsHub::new(),
        };

        let app = Router::new()
            .route("/internal/trigger-sync", post(trigger_sync_handler))
            .route("/webhooks/odoo/ioh", post(odoo_webhook_handler))
            .with_state(state.clone());

        let srv_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let srv_addr = srv_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(srv_listener, app).await;
        });

        (format!("http://{srv_addr}"), state)
    }

    #[tokio::test]
    async fn test_trigger_sync_and_odoo_webhook_hmac() {
        let (base_url, state) = spawn_test_server_with_mock_odoo().await;
        let client = reqwest::Client::new();

        // 1. Invalid HMAC on /internal/trigger-sync -> 401
        let trigger_body = serde_json::to_vec(&json!({
            "mode": "hourly",
            "region": "CENTRAL JAVA",
            "project_code": "PRJ-IOH-CJ",
            "teleows_pulled_at_utc": "2026-12-20T09:00:00Z",
            "teleows_row_count": 5
        }))
        .unwrap();

        let resp_bad = client
            .post(format!("{base_url}/internal/trigger-sync"))
            .header("content-type", "application/json")
            .header("x-internal-signature", "sha256=0000")
            .body(trigger_body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(resp_bad.status(), StatusCode::UNAUTHORIZED);

        // 2. Valid HMAC with teleows_row_count > 0 -> 200 & pulls WO into SQLite
        let valid_sig = compute_hmac_signature("internal_test_secret", &trigger_body);
        let resp_ok = client
            .post(format!("{base_url}/internal/trigger-sync"))
            .header("content-type", "application/json")
            .header("x-internal-signature", valid_sig)
            .body(trigger_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_ok.status(), StatusCode::OK);
        let parsed: TriggerSyncResponse = resp_ok.json().await.unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.synced_count, 1);
        assert_eq!(parsed.changed_count, 1);
        assert_eq!(
            parsed.sync_status.last_teleows_pull_at_utc.as_deref(),
            Some("2026-12-20T09:00:00Z")
        );
        assert_eq!(db::count_wo_snapshots(&state.pool).await.unwrap(), 1);

        // 3. Valid HMAC with teleows_row_count == 0 -> updates freshness without pulling
        let zero_body = serde_json::to_vec(&json!({
            "mode": "hourly",
            "region": "CENTRAL JAVA",
            "project_code": "PRJ-IOH-CJ",
            "teleows_pulled_at_utc": "2026-12-20T10:00:00Z",
            "teleows_row_count": 0
        }))
        .unwrap();
        let zero_sig = compute_hmac_signature("internal_test_secret", &zero_body);
        let resp_zero = client
            .post(format!("{base_url}/internal/trigger-sync"))
            .header("content-type", "application/json")
            .header("x-internal-signature", zero_sig)
            .body(zero_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_zero.status(), StatusCode::OK);
        let parsed_zero: TriggerSyncResponse = resp_zero.json().await.unwrap();
        assert!(parsed_zero.ok);
        assert_eq!(parsed_zero.synced_count, 0);
        assert_eq!(
            parsed_zero.sync_status.last_teleows_pull_at_utc.as_deref(),
            Some("2026-12-20T10:00:00Z")
        );

        // 4. Odoo webhook invalid signature -> 401
        let ping_body = br#"{"event":"ping","sent_at_utc":"2026-12-20T10:01:00Z"}"#;
        let resp_wh_bad = client
            .post(format!("{base_url}/webhooks/odoo/ioh"))
            .header("content-type", "application/json")
            .header("x-ioh-signature", "sha256=bad")
            .body(ping_body.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(resp_wh_bad.status(), StatusCode::UNAUTHORIZED);

        // 5. Odoo webhook valid ping -> 200 pong
        let ping_sig = compute_hmac_signature("webhook_test_secret", ping_body);
        let resp_ping = client
            .post(format!("{base_url}/webhooks/odoo/ioh"))
            .header("content-type", "application/json")
            .header("x-ioh-signature", ping_sig)
            .body(ping_body.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(resp_ping.status(), StatusCode::OK);
        let ping_json: Value = resp_ping.json().await.unwrap();
        assert_eq!(ping_json["pong"], true);

        // 6. Odoo webhook valid dispatch event -> 200 & pulls task detail
        let dispatch_body = serde_json::to_vec(&json!({
            "event": "dispatch",
            "sent_at_utc": "2026-12-20T10:02:00Z",
            "workorder": {"id": 2001, "ticket_no": "CM-20261220-2001"}
        }))
        .unwrap();
        let dispatch_sig = compute_hmac_signature("webhook_test_secret", &dispatch_body);
        let resp_disp = client
            .post(format!("{base_url}/webhooks/odoo/ioh"))
            .header("content-type", "application/json")
            .header("x-ioh-signature", dispatch_sig)
            .body(dispatch_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_disp.status(), StatusCode::OK);
        let disp_json: Value = resp_disp.json().await.unwrap();
        assert_eq!(disp_json["ok"], true);
        assert_eq!(disp_json["task_id"], 2001);
    }
}
