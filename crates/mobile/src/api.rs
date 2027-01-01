use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use shared::{
    ControllerProfile, DashboardSummaryResponse, LoginRequest, LoginResponse, MarkReadRequest,
    NotifFilterPrefs, NotificationListResponse, SyncFreshnessStatus, WorkOrderDetail,
    WorkOrderListResponse,
};

const TOKEN_STORAGE_KEY: &str = "ioh_monitor_session_token";
const BASE_URL_STORAGE_KEY: &str = "ioh_api_base_url";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WoFilterParams {
    pub stage: Option<String>,
    pub wo_type: Option<String>,
    pub sla_status: Option<String>,
    pub potential_overtime: bool,
    pub site_priority: Option<String>,
    pub need_pg: bool,
    pub impacted: bool,
    pub suspended: bool,
    pub cross_rts: bool,
    pub rts_id: Option<i64>,
    pub fme_id: Option<i64>,
    pub q: String,
    pub limit: i64,
    pub offset: i64,
}

impl WoFilterParams {
    pub fn to_query_string(&self) -> String {
        let mut pairs: Vec<String> = Vec::new();
        if let Some(ref v) = self.stage {
            if !v.is_empty() {
                pairs.push(format!("stage={}", url_encode(v)));
            }
        }
        if let Some(ref v) = self.wo_type {
            if !v.is_empty() {
                pairs.push(format!("wo_type={}", url_encode(v)));
            }
        }
        if let Some(ref v) = self.sla_status {
            if !v.is_empty() {
                pairs.push(format!("sla_status={}", url_encode(v)));
            }
        }
        if self.potential_overtime {
            pairs.push("potential_overtime=true".to_string());
        }
        if let Some(ref v) = self.site_priority {
            if !v.is_empty() {
                pairs.push(format!("site_priority={}", url_encode(v)));
            }
        }
        if self.need_pg {
            pairs.push("need_pg=true".to_string());
        }
        if self.impacted {
            pairs.push("impacted=true".to_string());
        }
        if self.suspended {
            pairs.push("suspended=true".to_string());
        }
        if self.cross_rts {
            pairs.push("cross_rts=true".to_string());
        }
        if let Some(id) = self.rts_id {
            pairs.push(format!("rts_id={id}"));
        }
        if let Some(id) = self.fme_id {
            pairs.push(format!("fme_id={id}"));
        }
        let trimmed_q = self.q.trim();
        if !trimmed_q.is_empty() {
            pairs.push(format!("q={}", url_encode(trimmed_q)));
        }
        let limit = if self.limit > 0 { self.limit } else { 50 };
        pairs.push(format!("limit={limit}"));
        if self.offset > 0 {
            pairs.push(format!("offset={}", self.offset));
        }
        pairs.join("&")
    }
}

fn url_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    error: Option<ApiErrorDetail>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorDetail {
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MeEnvelope {
    profile: ControllerProfile,
}

#[derive(Debug, Deserialize)]
struct WorkOrderDetailEnvelope {
    workorder: WorkOrderDetail,
}

#[derive(Debug, Deserialize)]
struct MarkReadEnvelope {
    unread_count: i64,
}

#[derive(Debug, Deserialize)]
struct PrefsEnvelope {
    preferences: NotifFilterPrefs,
}

fn parse_error_message(status: u16, raw_body: &str) -> String {
    if let Ok(env) = serde_json::from_str::<ApiErrorBody>(raw_body) {
        if let Some(msg) = env.error.and_then(|e| e.message) {
            if !msg.trim().is_empty() {
                return msg;
            }
        }
    }
    match status {
        401 => "Sesi berakhir atau kredensial tidak valid.".to_string(),
        403 => "Akses ditolak: di luar cakupan wilayah Anda.".to_string(),
        404 => "Data tidak ditemukan di cache server.".to_string(),
        502 | 503 => "Server Odoo 20 belum terjangkau. Coba beberapa saat lagi.".to_string(),
        _ => format!("Permintaan gagal (HTTP {status})."),
    }
}

/// Resolve Frontend Server base URL (`http://<host>:6121` during `dx serve`,
/// or relative origin `""` when served directly by `crates/server` on port 6121).
#[cfg(target_arch = "wasm32")]
pub fn api_base_url() -> String {
    use gloo_storage::{LocalStorage, Storage};
    if let Ok(saved) = LocalStorage::get::<String>(BASE_URL_STORAGE_KEY) {
        let trimmed = saved.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(win) = web_sys::window() {
        let loc = win.location();
        let port = loc.port().unwrap_or_default();
        if port == "6121" || port.is_empty() {
            return String::new();
        }
        let protocol = loc.protocol().unwrap_or_else(|_| "http:".to_string());
        let hostname = loc.hostname().unwrap_or_else(|_| "127.0.0.1".to_string());
        return format!("{protocol}//{hostname}:6121");
    }
    "http://127.0.0.1:6121".to_string()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn api_base_url() -> String {
    let _ = BASE_URL_STORAGE_KEY;
    option_env!("IOH_SERVER_URL")
        .unwrap_or("http://127.0.0.1:6121")
        .trim_end_matches('/')
        .to_string()
}

/// Build the full `ws://` or `wss://` WebSocket stream URL for `/ws/mobile/stream?token=...`.
#[allow(dead_code)]
pub fn ws_stream_url(token: &str) -> String {
    let base = api_base_url();
    let ws_origin = if base.is_empty() {
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(win) = web_sys::window() {
                let loc = win.location();
                let proto = loc.protocol().unwrap_or_else(|_| "http:".to_string());
                let host = loc.host().unwrap_or_else(|_| "127.0.0.1:6121".to_string());
                let ws_proto = if proto == "https:" { "wss:" } else { "ws:" };
                format!("{ws_proto}//{host}")
            } else {
                "ws://127.0.0.1:6121".to_string()
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            "ws://127.0.0.1:6121".to_string()
        }
    } else if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base
    };

    format!("{ws_origin}/ws/mobile/stream?token={}", url_encode(token))
}

pub fn display_server_endpoint() -> String {
    let base = api_base_url();
    if base.is_empty() {
        "Origin saat ini (:6121)".to_string()
    } else {
        base
    }
}

#[cfg(target_arch = "wasm32")]
pub fn load_saved_token() -> Option<String> {
    use gloo_storage::{LocalStorage, Storage};
    LocalStorage::get::<String>(TOKEN_STORAGE_KEY)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_saved_token() -> Option<String> {
    let _ = TOKEN_STORAGE_KEY;
    None
}

#[cfg(target_arch = "wasm32")]
pub fn save_token(token: &str) {
    use gloo_storage::{LocalStorage, Storage};
    let _ = LocalStorage::set(TOKEN_STORAGE_KEY, token);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_token(_token: &str) {}

#[cfg(target_arch = "wasm32")]
pub fn clear_saved_token() {
    use gloo_storage::{LocalStorage, Storage};
    LocalStorage::delete(TOKEN_STORAGE_KEY);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn clear_saved_token() {}

// ---------------------------------------------------------------------------
// Low-level cross-target HTTP helpers (wasm32 gloo-net | native reqwest)
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
async fn get_json<T: DeserializeOwned>(path: &str, token: Option<&str>) -> Result<T, String> {
    use gloo_net::http::Request;

    let url = format!("{}{path}", api_base_url());
    let mut req = Request::get(&url);
    if let Some(tok) = token {
        req = req.header("Authorization", &format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Gagal terhubung ke server: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !resp.ok() {
        return Err(parse_error_message(status, &text));
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Format respons tidak valid: {e}"))
}

#[cfg(not(target_arch = "wasm32"))]
async fn get_json<T: DeserializeOwned>(path: &str, token: Option<&str>) -> Result<T, String> {
    let url = format!("{}{path}", api_base_url());
    let mut req = reqwest::Client::new().get(&url);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Gagal terhubung ke server: {e}"))?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if !ok {
        return Err(parse_error_message(status, &text));
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Format respons tidak valid: {e}"))
}

#[cfg(target_arch = "wasm32")]
async fn send_json<B: Serialize, T: DeserializeOwned>(
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &B,
) -> Result<T, String> {
    use gloo_net::http::Request;

    let url = format!("{}{path}", api_base_url());
    let mut req = if method == "PUT" {
        Request::put(&url)
    } else {
        Request::post(&url)
    };
    if let Some(tok) = token {
        req = req.header("Authorization", &format!("Bearer {tok}"));
    }
    let resp = req
        .json(body)
        .map_err(|e| format!("Gagal menyusun payload JSON: {e}"))?
        .send()
        .await
        .map_err(|e| format!("Gagal terhubung ke server ({url}): {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !resp.ok() {
        return Err(parse_error_message(status, &text));
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Format respons tidak valid: {e}"))
}

#[cfg(not(target_arch = "wasm32"))]
async fn send_json<B: Serialize, T: DeserializeOwned>(
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &B,
) -> Result<T, String> {
    let url = format!("{}{path}", api_base_url());
    let client = reqwest::Client::new();
    let mut req = if method == "PUT" {
        client.put(&url)
    } else {
        client.post(&url)
    };
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let resp = req
        .json(body)
        .send()
        .await
        .map_err(|e| format!("Gagal terhubung ke server ({url}): {e}"))?;
    let status = resp.status().as_u16();
    let ok = resp.status().is_success();
    let text = resp.text().await.unwrap_or_default();
    if !ok {
        return Err(parse_error_message(status, &text));
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Format respons tidak valid: {e}"))
}

// ---------------------------------------------------------------------------
// Public Frontend Server API Methods (PRD §4)
// ---------------------------------------------------------------------------

pub async fn login(username: &str, password: &str) -> Result<LoginResponse, String> {
    let device = if cfg!(target_arch = "wasm32") {
        "IOH Monitor Web"
    } else {
        "IOH Monitor Mobile"
    };
    let payload = LoginRequest {
        login: username.trim().to_string(),
        password: password.to_string(),
        device_name: Some(device.to_string()),
    };
    send_json("POST", "/api/mobile/auth/login", None, &payload).await
}

pub async fn fetch_me(token: &str) -> Result<ControllerProfile, String> {
    let env: MeEnvelope = get_json("/api/mobile/auth/me", Some(token)).await?;
    Ok(env.profile)
}

pub async fn fetch_sync_status(token: &str) -> Result<SyncFreshnessStatus, String> {
    get_json("/api/mobile/sync/status", Some(token)).await
}

pub async fn fetch_dashboard_summary(token: &str) -> Result<DashboardSummaryResponse, String> {
    get_json("/api/mobile/dashboard/summary", Some(token)).await
}

pub async fn fetch_workorders(
    token: &str,
    filter: &WoFilterParams,
) -> Result<WorkOrderListResponse, String> {
    let qs = filter.to_query_string();
    get_json(&format!("/api/mobile/workorders?{qs}"), Some(token)).await
}

pub async fn fetch_workorder_detail(token: &str, task_id: i64) -> Result<WorkOrderDetail, String> {
    let env: WorkOrderDetailEnvelope =
        get_json(&format!("/api/mobile/workorders/{task_id}"), Some(token)).await?;
    Ok(env.workorder)
}

pub async fn fetch_notifications(
    token: &str,
    unread_only: bool,
    sync_batch_id: Option<&str>,
    limit: i64,
) -> Result<NotificationListResponse, String> {
    let mut parts = vec![format!("limit={}", limit.clamp(1, 200))];
    if unread_only {
        parts.push("unread_only=true".to_string());
    }
    if let Some(batch) = sync_batch_id {
        if !batch.trim().is_empty() {
            parts.push(format!("sync_batch_id={}", url_encode(batch.trim())));
        }
    }
    get_json(&format!("/api/mobile/notifications?{}", parts.join("&")), Some(token)).await
}

pub async fn mark_notifications_read(
    token: &str,
    req: &MarkReadRequest,
) -> Result<i64, String> {
    let env: MarkReadEnvelope =
        send_json("POST", "/api/mobile/notifications/read", Some(token), req).await?;
    Ok(env.unread_count)
}

pub async fn fetch_notif_prefs(token: &str) -> Result<NotifFilterPrefs, String> {
    let env: PrefsEnvelope =
        get_json("/api/mobile/preferences/notifications", Some(token)).await?;
    Ok(env.preferences)
}

pub async fn save_notif_prefs(
    token: &str,
    prefs: &NotifFilterPrefs,
) -> Result<NotifFilterPrefs, String> {
    let env: PrefsEnvelope =
        send_json("PUT", "/api/mobile/preferences/notifications", Some(token), prefs).await?;
    Ok(env.preferences)
}

pub async fn logout(token: &str) {
    let _: Result<serde_json::Value, String> =
        send_json("POST", "/api/mobile/auth/logout", Some(token), &serde_json::json!({})).await;
}
