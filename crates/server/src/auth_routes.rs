use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use shared::{LoginRequest, LoginResponse};
use tracing::{info, warn};
use uuid::Uuid;

use crate::db::{self, StoredSession};
use crate::odoo_client::OdooError;
use crate::AppState;

pub fn api_error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({
            "ok": false,
            "error": {
                "code": code,
                "message": message.into()
            }
        })),
    )
        .into_response()
}

pub fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let trimmed = auth.trim();
        if let Some(rest) = trimmed.strip_prefix("Bearer ").or_else(|| trimmed.strip_prefix("bearer ")) {
            let tok = rest.trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }
    if let Some(key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let tok = key.trim();
        if !tok.is_empty() {
            return Some(tok.to_string());
        }
    }
    None
}

pub async fn require_session(state: &AppState, headers: &HeaderMap) -> Result<StoredSession, Response> {
    let Some(token) = extract_bearer_token(headers) else {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing Authorization: Bearer <token> header.",
        ));
    };

    match db::load_session(&state.pool, &token).await {
        Ok(Some(sess)) => Ok(sess),
        Ok(None) => Err(api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_token",
            "Session token is invalid or expired.",
        )),
        Err(err) => {
            warn!(?err, "Failed loading session from SQLite");
            Err(api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "session_error",
                "Failed to validate session.",
            ))
        }
    }
}

/// `POST /api/mobile/auth/login` — Proxies credentials to Odoo 20 `/api/v1/ioh/auth/login`.
/// Never stores passwords; maps an opaque Frontend session token to the Odoo API key in SQLite.
pub async fn login_handler(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Response {
    let login = req.login.trim();
    if login.is_empty() || req.password.is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "missing_credentials",
            "Both login and password are required.",
        );
    }

    let odoo_res = match state
        .odoo
        .login_user(login, &req.password, req.device_name.as_deref())
        .await
    {
        Ok(res) => res,
        Err(OdooError::Unauthorized(msg)) => {
            return api_error(StatusCode::UNAUTHORIZED, "invalid_credentials", msg);
        }
        Err(OdooError::BadRequest(msg)) => {
            return api_error(StatusCode::BAD_REQUEST, "bad_request", msg);
        }
        Err(OdooError::Upstream(msg)) => {
            warn!(%msg, "Odoo login upstream failure");
            return api_error(StatusCode::BAD_GATEWAY, "odoo_unreachable", msg);
        }
    };

    let session_token = format!("ioh_sess_{}", Uuid::new_v4().simple());
    if let Err(err) = db::save_session(
        &state.pool,
        &session_token,
        &odoo_res.profile,
        &odoo_res.access_token,
        odoo_res.expires_at_utc.as_deref(),
    )
    .await
    {
        warn!(?err, "Failed saving session to SQLite");
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            "Could not persist user session.",
        );
    }

    info!(
        user_id = odoo_res.profile.user_id,
        login = %odoo_res.profile.login,
        role = ?odoo_res.profile.primary_role,
        "Controller login succeeded via Odoo 20 API key"
    );

    (
        StatusCode::OK,
        Json(LoginResponse {
            ok: true,
            token_type: "Bearer".to_string(),
            access_token: session_token,
            expires_at_utc: odoo_res.expires_at_utc,
            profile: odoo_res.profile,
        }),
    )
        .into_response()
}

#[derive(Deserialize, Default)]
pub struct MeQuery {
    #[serde(default)]
    pub refresh: bool,
}

/// `GET /api/mobile/auth/me` — Returns active ControllerProfile (optionally refreshed from Odoo).
pub async fn me_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<MeQuery>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    if query.refresh {
        match state.odoo.fetch_me(&sess.odoo_bearer_token).await {
            Ok(fresh_profile) => {
                let _ = db::save_session(
                    &state.pool,
                    &sess.token,
                    &fresh_profile,
                    &sess.odoo_bearer_token,
                    sess.expires_at_utc.as_deref(),
                )
                .await;
                return (
                    StatusCode::OK,
                    Json(json!({ "ok": true, "profile": fresh_profile })),
                )
                    .into_response();
            }
            Err(OdooError::Unauthorized(msg)) => {
                let _ = db::delete_session(&state.pool, &sess.token).await;
    state
        .ws_hub
        .disconnect_token(sess.profile.user_id, &sess.token)
        .await;
                return api_error(StatusCode::UNAUTHORIZED, "session_revoked", msg);
            }
            Err(err) => {
                warn!(?err, "Could not refresh profile from Odoo; serving cached profile");
            }
        }
    }

    (
        StatusCode::OK,
        Json(json!({ "ok": true, "profile": sess.profile })),
    )
        .into_response()
}

/// `POST /api/mobile/auth/logout` — Revokes the Odoo API key & deletes local SQLite session.
pub async fn logout_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let odoo_revoked = match state.odoo.logout_user(&sess.odoo_bearer_token).await {
        Ok(v) => v,
        Err(err) => {
            warn!(?err, "Failed revoking Odoo API key on logout; removing local session anyway");
            false
        }
    };
    let _ = db::delete_session(&state.pool, &sess.token).await;
    state
        .ws_hub
        .disconnect_token(sess.profile.user_id, &sess.token)
        .await;

    info!(
        user_id = sess.profile.user_id,
        login = %sess.profile.login,
        odoo_revoked,
        "Controller logged out"
    );

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "revoked": true,
            "odoo_api_key_revoked": odoo_revoked
        })),
    )
        .into_response()
}
