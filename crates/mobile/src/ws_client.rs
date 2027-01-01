use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use shared::{ChangeType, WsServerMessage};

#[cfg(target_arch = "wasm32")]
use crate::api;
use crate::state::{AppContext, WsConnState};
#[cfg(target_arch = "wasm32")]
use crate::state::ActiveToast;

#[cfg(target_arch = "wasm32")]
fn show_toast_for_4s(mut ctx: AppContext, toast: ActiveToast) {
    let expected_seq = toast.seq();
    ctx.active_toast.set(Some(toast));
    spawn(async move {
        gloo_timers::future::TimeoutFuture::new(4_000).await;
        let still_same = ctx
            .active_toast
            .read()
            .as_ref()
            .map(|t| t.seq() == expected_seq)
            .unwrap_or(false);
        if still_same {
            ctx.active_toast.set(None);
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn handle_ws_message(mut ctx: AppContext, msg: WsServerMessage) {
    match msg {
        WsServerMessage::SyncStatusUpdate { status } => {
            ctx.sync_status.set(status);
            ctx.bump_data_revision();
        }
        WsServerMessage::Single { notification } => {
            let next_unread = *ctx.unread_count.read() + 1;
            ctx.unread_count.set(next_unread);
            ctx.bump_data_revision();

            if !notification.is_silent {
                let seq = ctx.next_toast_seq();
                let is_urgent = matches!(
                    notification.change_type,
                    ChangeType::SlaBreach | ChangeType::SlaPotentialBreach | ChangeType::Canceled
                );
                show_toast_for_4s(
                    ctx,
                    ActiveToast::Single {
                        seq,
                        task_id: notification.task_id,
                        ticket_no: notification.ticket_no,
                        summary: notification.summary_text,
                        is_urgent,
                    },
                );
            }
        }
        WsServerMessage::BatchDigest { digest } => {
            let next_unread = *ctx.unread_count.read() + (digest.total_changed as i64);
            ctx.unread_count.set(next_unread);
            ctx.bump_data_revision();

            let seq = ctx.next_toast_seq();
            let has_breach =
                digest.breakdown.sla_breach > 0 || digest.breakdown.sla_potential_breach > 0;
            show_toast_for_4s(
                ctx,
                ActiveToast::BatchDigest {
                    seq,
                    sync_batch_id: digest.sync_batch_id,
                    total_changed: digest.total_changed,
                    summary: digest.summary_text,
                    has_breach,
                },
            );
        }
        WsServerMessage::Pong { .. } => {
            ctx.ws_state.set(WsConnState::Live);
        }
    }
}

/// Start WebSocket connection loop with automatic exponential backoff reconnect & 30s heartbeat.
/// Automatically exits when the user logs out or the session token changes.
#[cfg(target_arch = "wasm32")]
pub fn start_ws_loop(mut ctx: AppContext, token: String) {
    use futures_util::{FutureExt, SinkExt, StreamExt};
    use gloo_net::websocket::futures::WebSocket;
    use gloo_net::websocket::Message;
    use gloo_timers::future::TimeoutFuture;

    spawn(async move {
        let mut backoff_ms: u32 = 2_000;
        let mut first_attempt = true;

        loop {
            if ctx.token.read().as_deref() != Some(token.as_str()) {
                ctx.ws_state.set(WsConnState::Disconnected);
                break;
            }

            ctx.ws_state.set(if first_attempt {
                WsConnState::Connecting
            } else {
                WsConnState::Reconnecting
            });
            first_attempt = false;

            let url = api::ws_stream_url(&token);
            match WebSocket::open(&url) {
                Ok(ws) => {
                    let (mut sink, mut stream) = ws.split();
                    ctx.ws_state.set(WsConnState::Live);
                    backoff_ms = 2_000;

                    loop {
                        if ctx.token.read().as_deref() != Some(token.as_str()) {
                            let _ = sink.close().await;
                            ctx.ws_state.set(WsConnState::Disconnected);
                            return;
                        }

                        let mut next_frame = stream.next().fuse();
                        let mut ping_timer = TimeoutFuture::new(30_000).fuse();

                        futures_util::select! {
                            frame_opt = next_frame => {
                                match frame_opt {
                                    Some(Ok(Message::Text(txt))) => {
                                        if let Ok(parsed) = serde_json::from_str::<WsServerMessage>(&txt) {
                                            handle_ws_message(ctx, parsed);
                                        }
                                    }
                                    Some(Ok(Message::Bytes(_))) => {}
                                    Some(Err(_)) | None => {
                                        break;
                                    }
                                }
                            }
                            _ = ping_timer => {
                                if sink.send(Message::Text("ping".to_string())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(_) => {}
            }

            if ctx.token.read().as_deref() != Some(token.as_str()) {
                ctx.ws_state.set(WsConnState::Disconnected);
                break;
            }

            ctx.ws_state.set(WsConnState::Reconnecting);
            TimeoutFuture::new(backoff_ms).await;
            backoff_ms = (backoff_ms * 2).min(15_000);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn start_ws_loop(mut ctx: AppContext, _token: String) {
    ctx.ws_state.set(WsConnState::Connecting);
}

/// 60-second local clock ticker so all `SlaBadge` countdown pills refresh automatically.
#[cfg(target_arch = "wasm32")]
pub fn start_minute_clock(mut ctx: AppContext, token: String) {
    use gloo_timers::future::TimeoutFuture;

    spawn(async move {
        loop {
            TimeoutFuture::new(60_000).await;
            if ctx.token.read().as_deref() != Some(token.as_str()) {
                break;
            }
            let next = *ctx.clock_tick.read() + 1;
            ctx.clock_tick.set(next);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn start_minute_clock(_ctx: AppContext, _token: String) {}
