use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use shared::{SyncFreshnessStatus, WsServerMessage};
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, info};

use crate::auth_routes::{api_error, extract_bearer_token};
use crate::fanout::FanoutResult;
use crate::{db, AppState};

struct ConnEntry {
    id: u64,
    token: String,
    tx: mpsc::UnboundedSender<WsServerMessage>,
}

/// Multi-device WebSocket Hub indexed by `user_id`.
/// A single Controller can stay connected simultaneously on mobile + desktop NOC browser.
#[derive(Clone, Default)]
pub struct WsHub {
    next_id: Arc<AtomicU64>,
    conns: Arc<RwLock<HashMap<i64, Vec<ConnEntry>>>>,
}

impl WsHub {
    pub fn new() -> Self {
        Self {
            next_id: Arc::new(AtomicU64::new(1)),
            conns: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn register(
        &self,
        user_id: i64,
        token: String,
    ) -> (u64, mpsc::UnboundedReceiver<WsServerMessage>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut map = self.conns.write().await;
        map.entry(user_id).or_default().push(ConnEntry { id, token, tx });
        (id, rx)
    }

    pub async fn unregister(&self, user_id: i64, conn_id: u64) {
        let mut map = self.conns.write().await;
        if let Some(list) = map.get_mut(&user_id) {
            list.retain(|c| c.id != conn_id);
            if list.is_empty() {
                map.remove(&user_id);
            }
        }
    }

    /// Close all active WebSocket connections bound to a revoked session token (called on logout).
    pub async fn disconnect_token(&self, user_id: i64, token: &str) {
        let mut map = self.conns.write().await;
        if let Some(list) = map.get_mut(&user_id) {
            list.retain(|c| c.token != token);
            if list.is_empty() {
                map.remove(&user_id);
            }
        }
    }

    /// Send a single `WsServerMessage` to every live connection belonging to `user_id`.
    pub async fn send_to_user(&self, user_id: i64, msg: WsServerMessage) {
        let mut dead_ids = Vec::new();
        {
            let map = self.conns.read().await;
            if let Some(list) = map.get(&user_id) {
                for entry in list {
                    if entry.tx.send(msg.clone()).is_err() {
                        dead_ids.push(entry.id);
                    }
                }
            }
        }
        if !dead_ids.is_empty() {
            let mut map = self.conns.write().await;
            if let Some(list) = map.get_mut(&user_id) {
                list.retain(|c| !dead_ids.contains(&c.id));
                if list.is_empty() {
                    map.remove(&user_id);
                }
            }
        }
    }

    /// Push all coalesced `Single` / `BatchDigest` messages produced by `fanout::process_changes`.
    pub async fn dispatch_fanout(&self, fanout: &FanoutResult) {
        for (&uid, msgs) in &fanout.ws_messages {
            for msg in msgs {
                self.send_to_user(uid, msg.clone()).await;
            }
        }
    }

    /// Broadcast updated `SyncFreshnessStatus` to every connected client (`FreshnessBar`).
    pub async fn broadcast_sync_status(&self, status: SyncFreshnessStatus) {
        let msg = WsServerMessage::SyncStatusUpdate { status };
        let user_ids: Vec<i64> = {
            let map = self.conns.read().await;
            map.keys().copied().collect()
        };
        for uid in user_ids {
            self.send_to_user(uid, msg.clone()).await;
        }
    }
}

#[derive(Deserialize, Default)]
pub struct WsStreamQuery {
    pub token: Option<String>,
}

/// `GET /ws/mobile/stream?token=<ioh_sess_*>` (PRD §4).
/// Authenticates via `token` query param (or `Authorization: Bearer` header), upgrades to WS,
/// pushes initial `SyncStatusUpdate`, and streams real-time notifications (`Single` / `BatchDigest`).
pub async fn ws_stream_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WsStreamQuery>,
) -> Response {
    let token = query
        .token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| extract_bearer_token(&headers));

    let Some(token) = token else {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing WebSocket session token (?token=<access_token>).",
        );
    };

    let sess = match db::load_session(&state.pool, &token).await {
        Ok(Some(s)) => s,
        Ok(None) => {
            return api_error(
                StatusCode::UNAUTHORIZED,
                "invalid_token",
                "WebSocket session token is invalid or expired.",
            );
        }
        Err(_) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "session_error",
                "Failed to validate WebSocket session.",
            );
        }
    };

    let user_id = sess.profile.user_id;
    let login = sess.profile.login.clone();

    ws.on_upgrade(move |socket| handle_socket(socket, state, user_id, login, token))
        .into_response()
}

async fn handle_socket(
    socket: WebSocket,
    state: AppState,
    user_id: i64,
    login: String,
    token: String,
) {
    let (conn_id, mut rx) = state.ws_hub.register(user_id, token).await;
    info!(user_id, %login, conn_id, "WebSocket client connected");

    // Push immediate SyncStatusUpdate so FreshnessBar renders right away
    if let Ok(freshness) = db::get_sync_freshness(&state.pool).await {
        state
            .ws_hub
            .send_to_user(user_id, WsServerMessage::SyncStatusUpdate { status: freshness })
            .await;
    }

    let (mut sender, mut receiver) = socket.split();

    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let Ok(text) = serde_json::to_string(&msg) else {
                continue;
            };
            if sender.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    let hub_for_recv = state.ws_hub.clone();
    let recv_task = tokio::spawn(async move {
        while let Some(Ok(frame)) = receiver.next().await {
            match frame {
                Message::Text(txt) => {
                    let trimmed = txt.trim();
                    if trimmed.eq_ignore_ascii_case("ping")
                        || trimmed.contains("\"ping\"")
                    {
                        let pong = WsServerMessage::Pong {
                            server_time_utc: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                        };
                        hub_for_recv.send_to_user(user_id, pong).await;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    tokio::select! {
        _ = send_task => {},
        _ = recv_task => {},
    }

    state.ws_hub.unregister(user_id, conn_id).await;
    debug!(user_id, %login, conn_id, "WebSocket client disconnected");
}
