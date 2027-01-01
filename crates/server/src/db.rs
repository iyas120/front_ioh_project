use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use shared::{
    ChangeNotification, ChangeType, ControllerProfile, DiffField, EventSource, NotifFilterPrefs,
    SyncFreshnessStatus, WorkOrderDetail, parse_utc_str,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OrgEmployeeRow {
    pub employee_id: i64,
    pub user_id: Option<i64>,
    pub name: String,
    pub role: String,
    pub parent_employee_id: Option<i64>,
    #[allow(dead_code)]
    pub home_region_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct SnapshotBrief {
    pub stage_code: String,
    pub sla_status: Option<String>,
    pub sla_target_at_utc: Option<String>,
    pub suspend_state: Option<String>,
    pub assigned_fme_ids: Vec<i64>,
    pub odoo_write_date_utc: String,
}

#[derive(Debug, Clone)]
pub struct StoredSession {
    pub token: String,
    pub profile: ControllerProfile,
    pub odoo_bearer_token: String,
    pub expires_at_utc: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneStats {
    pub deleted_notifications: u64,
    pub deleted_snapshots: u64,
    pub deleted_sessions: u64,
}

/// Initialize SQLite pool in WAL mode with foreign keys enabled and run idempotent schema migrations.
pub async fn init_pool(sqlite_path: &str) -> Result<SqlitePool> {
    let is_memory = sqlite_path == ":memory:" || sqlite_path.starts_with("sqlite::memory:");
    let url = if sqlite_path.starts_with("sqlite:") {
        sqlite_path.to_string()
    } else {
        if !is_memory {
            if let Some(parent) = Path::new(sqlite_path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)
                        .with_context(|| format!("Failed to create SQLite dir {:?}", parent))?;
                }
            }
        }
        format!("sqlite://{sqlite_path}")
    };

    let mut opts = SqliteConnectOptions::from_str(&url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Normal);

    if !is_memory {
        opts = opts.journal_mode(SqliteJournalMode::Wal);
    }

    let pool = SqlitePoolOptions::new()
        .max_connections(if is_memory { 1 } else { 8 })
        .connect_with(opts)
        .await
        .with_context(|| format!("Failed to open SQLite database at {url}"))?;

    run_migrations(&pool).await?;
    Ok(pool)
}

/// Idempotent schema creation matching PRD v2.1 §3.1 + session mapping table.
pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    let ddl_statements = [
        // 1. Organization hierarchy cache (synced from Odoo hr.employee)
        r#"
        CREATE TABLE IF NOT EXISTS org_employees (
            employee_id INTEGER PRIMARY KEY,
            user_id INTEGER,
            name TEXT NOT NULL,
            external_code TEXT,
            role TEXT NOT NULL,
            parent_employee_id INTEGER,
            home_region_id INTEGER,
            updated_at_utc TEXT NOT NULL
        );
        "#,
        "CREATE INDEX IF NOT EXISTS idx_org_emp_parent ON org_employees(parent_employee_id);",
        "CREATE INDEX IF NOT EXISTS idx_org_emp_user ON org_employees(user_id);",
        // 2. Work Order snapshot cache (30-day retention, diffing & SLA watchdog)
        r#"
        CREATE TABLE IF NOT EXISTS wo_snapshots (
            task_id INTEGER PRIMARY KEY,
            ticket_no TEXT UNIQUE NOT NULL,
            project_id INTEGER NOT NULL,
            wo_type TEXT NOT NULL,
            stage_code TEXT NOT NULL,
            sla_status TEXT,
            sla_target_at_utc TEXT,
            date_deadline_utc TEXT,
            proactive_sla_alerted INTEGER NOT NULL DEFAULT 0,
            site_code TEXT,
            site_priority TEXT,
            default_rts_emp_id INTEGER,
            assigned_fme_ids_json TEXT NOT NULL DEFAULT '[]',
            suspend_state TEXT,
            need_backup_pg INTEGER NOT NULL DEFAULT 0,
            impacted_service INTEGER NOT NULL DEFAULT 0,
            payload_json TEXT NOT NULL,
            odoo_write_date_utc TEXT NOT NULL,
            cached_at_utc TEXT NOT NULL
        );
        "#,
        "CREATE INDEX IF NOT EXISTS idx_wo_cached_at ON wo_snapshots(cached_at_utc);",
        "CREATE INDEX IF NOT EXISTS idx_wo_stage_sla ON wo_snapshots(stage_code, sla_status, sla_target_at_utc);",
        "CREATE INDEX IF NOT EXISTS idx_wo_project_type ON wo_snapshots(project_id, wo_type);",
        // 3. Per-controller change notification inbox (30-day retention)
        r#"
        CREATE TABLE IF NOT EXISTS controller_notifications (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            recipient_user_id INTEGER NOT NULL,
            sync_batch_id TEXT,
            task_id INTEGER NOT NULL,
            ticket_no TEXT NOT NULL,
            site_code TEXT,
            wo_type TEXT,
            event_source TEXT NOT NULL,
            change_type TEXT NOT NULL,
            is_silent INTEGER NOT NULL DEFAULT 0,
            summary_text TEXT NOT NULL,
            diff_json TEXT NOT NULL,
            is_read INTEGER NOT NULL DEFAULT 0,
            created_at_utc TEXT NOT NULL
        );
        "#,
        "CREATE INDEX IF NOT EXISTS idx_notif_user_time ON controller_notifications(recipient_user_id, created_at_utc DESC);",
        "CREATE INDEX IF NOT EXISTS idx_notif_batch ON controller_notifications(sync_batch_id);",
        // 4. Per-controller notification filter preferences
        r#"
        CREATE TABLE IF NOT EXISTS user_notif_prefs (
            user_id INTEGER PRIMARY KEY,
            only_sla_overtime INTEGER NOT NULL DEFAULT 0,
            only_critical_site INTEGER NOT NULL DEFAULT 0,
            only_impacted_service INTEGER NOT NULL DEFAULT 0,
            enable_proactive_sla_alert INTEGER NOT NULL DEFAULT 1,
            muted_stages_json TEXT NOT NULL DEFAULT '[]',
            wo_types_json TEXT NOT NULL DEFAULT '["CM","PLM"]',
            updated_at_utc TEXT NOT NULL
        );
        "#,
        // 5. Sync cursor & Data Freshness metadata
        r#"
        CREATE TABLE IF NOT EXISTS sync_state (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        "#,
        // 6. Session mapping (Client Bearer token -> Odoo user profile & Odoo Bearer token)
        r#"
        CREATE TABLE IF NOT EXISTS user_sessions (
            token TEXT PRIMARY KEY,
            user_id INTEGER NOT NULL,
            employee_id INTEGER,
            login TEXT NOT NULL,
            primary_role TEXT,
            allowed_projects_json TEXT NOT NULL DEFAULT '[]',
            profile_json TEXT NOT NULL,
            odoo_bearer_token TEXT NOT NULL,
            expires_at_utc TEXT,
            created_at_utc TEXT NOT NULL
        );
        "#,
        "CREATE INDEX IF NOT EXISTS idx_sessions_user ON user_sessions(user_id);",
    ];

    for sql in ddl_statements {
        sqlx::query(sql).execute(pool).await?;
    }

    // Seed initial sync_state keys if absent
    for (k, v) in [
        ("last_sync_status", "pending"),
        ("last_sync_changed_count", "0"),
    ] {
        sqlx::query("INSERT OR IGNORE INTO sync_state (key, value) VALUES (?, ?)")
            .bind(k)
            .bind(v)
            .execute(pool)
            .await?;
    }

    Ok(())
}

/// 30-day rolling retention pruning job (PRD §3.2).
pub async fn prune_old_records(pool: &SqlitePool, retention_days: i64) -> Result<PruneStats> {
    let cutoff = (Utc::now() - Duration::days(retention_days.max(1)))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let now_str = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let n_res = sqlx::query("DELETE FROM controller_notifications WHERE created_at_utc < ?")
        .bind(&cutoff)
        .execute(pool)
        .await?;

    let w_res = sqlx::query("DELETE FROM wo_snapshots WHERE cached_at_utc < ?")
        .bind(&cutoff)
        .execute(pool)
        .await?;

    let s_res = sqlx::query(
        "DELETE FROM user_sessions WHERE expires_at_utc IS NOT NULL AND expires_at_utc < ?",
    )
    .bind(&now_str)
    .execute(pool)
    .await?;

    sqlx::query("PRAGMA optimize;").execute(pool).await?;

    Ok(PruneStats {
        deleted_notifications: n_res.rows_affected(),
        deleted_snapshots: w_res.rows_affected(),
        deleted_sessions: s_res.rows_affected(),
    })
}

/// Load current `SyncFreshnessStatus` from `sync_state` table.
pub async fn get_sync_freshness(pool: &SqlitePool) -> Result<SyncFreshnessStatus> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM sync_state")
        .fetch_all(pool)
        .await?;
    let map: HashMap<String, String> = rows.into_iter().collect();

    let last_teleows = map.get("last_teleows_pull_at_utc").cloned();
    let last_server = map.get("last_server_sync_at_utc").cloned();
    let last_mode = map.get("last_sync_mode").cloned();
    let changed_cnt = map
        .get("last_sync_changed_count")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    let status = map
        .get("last_sync_status")
        .cloned()
        .unwrap_or_else(|| "pending".to_string());

    let reference_ts = last_teleows
        .as_deref()
        .and_then(parse_utc_str)
        .or_else(|| last_server.as_deref().and_then(parse_utc_str));

    let (next_expected, is_stale) = match reference_ts {
        Some(dt) => {
            let next = (dt + Duration::minutes(60))
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string();
            let elapsed_mins = (Utc::now() - dt).num_minutes();
            (Some(next), elapsed_mins > 120)
        }
        None => (None, false),
    };

    Ok(SyncFreshnessStatus {
        last_teleows_pull_at_utc: last_teleows,
        last_server_sync_at_utc: last_server,
        last_sync_mode: last_mode,
        last_sync_changed_count: changed_cnt,
        last_sync_status: status,
        next_expected_sync_utc: next_expected,
        is_stale,
    })
}

pub async fn count_wo_snapshots(pool: &SqlitePool) -> Result<i64> {
    let (cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM wo_snapshots")
        .fetch_one(pool)
        .await?;
    Ok(cnt)
}

pub async fn count_org_employees(pool: &SqlitePool) -> Result<i64> {
    let (cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM org_employees")
        .fetch_one(pool)
        .await?;
    Ok(cnt)
}

pub async fn get_sync_state_value(pool: &SqlitePool, key: &str) -> Result<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM sync_state WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.0))
}

pub async fn set_sync_state_value(pool: &SqlitePool, key: &str, value: &str) -> Result<()> {
    sqlx::query("INSERT OR REPLACE INTO sync_state (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn upsert_org_employee(
    pool: &SqlitePool,
    employee_id: i64,
    user_id: Option<i64>,
    name: &str,
    external_code: Option<&str>,
    role: &str,
    parent_employee_id: Option<i64>,
    home_region_id: Option<i64>,
) -> Result<()> {
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    sqlx::query(
        r#"
        INSERT OR REPLACE INTO org_employees (
            employee_id, user_id, name, external_code, role,
            parent_employee_id, home_region_id, updated_at_utc
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(employee_id)
    .bind(user_id)
    .bind(name)
    .bind(external_code)
    .bind(role)
    .bind(parent_employee_id)
    .bind(home_region_id)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn load_wo_snapshot_brief(
    pool: &SqlitePool,
    task_id: i64,
) -> Result<Option<SnapshotBrief>> {
    let row: Option<(String, Option<String>, Option<String>, Option<String>, String, String)> =
        sqlx::query_as(
            r#"
            SELECT stage_code, sla_status, sla_target_at_utc, suspend_state,
                   assigned_fme_ids_json, odoo_write_date_utc
            FROM wo_snapshots
            WHERE task_id = ?
            "#,
        )
        .bind(task_id)
        .fetch_optional(pool)
        .await?;

    Ok(row.map(
        |(stage_code, sla_status, sla_target_at_utc, suspend_state, fmes_json, odoo_write_date_utc)| {
            let assigned_fme_ids: Vec<i64> = serde_json::from_str(&fmes_json).unwrap_or_default();
            SnapshotBrief {
                stage_code,
                sla_status,
                sla_target_at_utc,
                suspend_state,
                assigned_fme_ids,
                odoo_write_date_utc,
            }
        },
    ))
}

pub async fn upsert_wo_snapshot(
    pool: &SqlitePool,
    detail: &WorkOrderDetail,
    reset_proactive_alert: bool,
) -> Result<()> {
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let fme_ids: Vec<i64> = detail.assigned_fmes.iter().map(|f| f.id).collect();
    let fme_ids_json = serde_json::to_string(&fme_ids)?;
    let payload_json = serde_json::to_string(detail)?;

    let site_code = detail.site.as_ref().map(|s| s.site_code.as_str());
    let site_priority = detail
        .site
        .as_ref()
        .and_then(|s| s.priority_code.as_deref());
    let default_rts = detail.site.as_ref().and_then(|s| s.default_rts_emp_id);
    let need_pg = detail.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false) as i64;
    let impacted = detail
        .cm
        .as_ref()
        .map(|c| c.impacted_service)
        .unwrap_or(false) as i64;

    sqlx::query(
        r#"
        INSERT INTO wo_snapshots (
            task_id, ticket_no, project_id, wo_type, stage_code,
            sla_status, sla_target_at_utc, date_deadline_utc, proactive_sla_alerted,
            site_code, site_priority, default_rts_emp_id, assigned_fme_ids_json,
            suspend_state, need_backup_pg, impacted_service,
            payload_json, odoo_write_date_utc, cached_at_utc
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(task_id) DO UPDATE SET
            ticket_no = excluded.ticket_no,
            project_id = excluded.project_id,
            wo_type = excluded.wo_type,
            stage_code = excluded.stage_code,
            sla_status = excluded.sla_status,
            sla_target_at_utc = excluded.sla_target_at_utc,
            date_deadline_utc = excluded.date_deadline_utc,
            proactive_sla_alerted = CASE WHEN ? THEN 0 ELSE wo_snapshots.proactive_sla_alerted END,
            site_code = excluded.site_code,
            site_priority = excluded.site_priority,
            default_rts_emp_id = excluded.default_rts_emp_id,
            assigned_fme_ids_json = excluded.assigned_fme_ids_json,
            suspend_state = excluded.suspend_state,
            need_backup_pg = excluded.need_backup_pg,
            impacted_service = excluded.impacted_service,
            payload_json = excluded.payload_json,
            odoo_write_date_utc = excluded.odoo_write_date_utc,
            cached_at_utc = excluded.cached_at_utc
        "#,
    )
    .bind(detail.id)
    .bind(&detail.ticket_no)
    .bind(detail.project_id)
    .bind(&detail.wo_type)
    .bind(&detail.stage_code)
    .bind(detail.sla_status.as_deref())
    .bind(detail.sla_target_at_utc.as_deref())
    .bind(detail.date_deadline_utc.as_deref())
    .bind(site_code)
    .bind(site_priority)
    .bind(default_rts)
    .bind(fme_ids_json)
    .bind(detail.suspend_state.as_deref())
    .bind(need_pg)
    .bind(impacted)
    .bind(payload_json)
    .bind(&detail.write_date_utc)
    .bind(now)
    .bind(if reset_proactive_alert { 1_i64 } else { 0_i64 })
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn save_session(
    pool: &SqlitePool,
    token: &str,
    profile: &ControllerProfile,
    odoo_bearer_token: &str,
    expires_at_utc: Option<&str>,
) -> Result<()> {
    let now_str = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let emp_id = profile.employee.as_ref().map(|e| e.id);
    let primary_role = profile.primary_role.map(|r| r.display_badge().to_string());
    let allowed_proj_ids: Vec<i64> = profile.scope.allowed_projects.iter().map(|p| p.id).collect();
    let allowed_proj_json = serde_json::to_string(&allowed_proj_ids)?;
    let profile_json = serde_json::to_string(profile)?;

    sqlx::query(
        r#"
        INSERT OR REPLACE INTO user_sessions (
            token, user_id, employee_id, login, primary_role,
            allowed_projects_json, profile_json, odoo_bearer_token,
            expires_at_utc, created_at_utc
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(token)
    .bind(profile.user_id)
    .bind(emp_id)
    .bind(&profile.login)
    .bind(primary_role)
    .bind(allowed_proj_json)
    .bind(profile_json)
    .bind(odoo_bearer_token)
    .bind(expires_at_utc)
    .bind(now_str)
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn load_session(pool: &SqlitePool, token: &str) -> Result<Option<StoredSession>> {
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT profile_json, odoo_bearer_token, expires_at_utc
        FROM user_sessions
        WHERE token = ?
        "#,
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;

    let Some((profile_json, odoo_bearer_token, expires_at_utc)) = row else {
        return Ok(None);
    };

    if let Some(ref exp) = expires_at_utc {
        if let Some(exp_dt) = parse_utc_str(exp) {
            if exp_dt < Utc::now() {
                let _ = delete_session(pool, token).await;
                return Ok(None);
            }
        }
    }

    let profile: ControllerProfile = serde_json::from_str(&profile_json)
        .context("Corrupt profile_json in user_sessions")?;

    Ok(Some(StoredSession {
        token: token.to_string(),
        profile,
        odoo_bearer_token,
        expires_at_utc,
    }))
}

pub async fn delete_session(pool: &SqlitePool, token: &str) -> Result<bool> {
    let res = sqlx::query("DELETE FROM user_sessions WHERE token = ?")
        .bind(token)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn load_all_org_employees(pool: &SqlitePool) -> Result<Vec<OrgEmployeeRow>> {
    let rows: Vec<OrgEmployeeRow> = sqlx::query_as(
        r#"
        SELECT employee_id, user_id, name, role, parent_employee_id, home_region_id
        FROM org_employees
        "#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Returns a map of `user_id -> allowed_project_ids` for active Dispatcher/NOC sessions.
pub async fn load_dispatcher_project_scopes(pool: &SqlitePool) -> Result<HashMap<i64, Vec<i64>>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        r#"
        SELECT user_id, allowed_projects_json
        FROM user_sessions
        WHERE UPPER(COALESCE(primary_role, '')) IN ('DISPATCHER', 'NOC')
        "#,
    )
    .fetch_all(pool)
    .await?;

    let mut map = HashMap::new();
    for (uid, json_str) in rows {
        let proj_ids: Vec<i64> = serde_json::from_str(&json_str).unwrap_or_default();
        map.insert(uid, proj_ids);
    }
    Ok(map)
}

pub async fn load_user_notif_prefs(pool: &SqlitePool, user_id: i64) -> Result<NotifFilterPrefs> {
    let row: Option<(i64, i64, i64, i64, String, String)> = sqlx::query_as(
        r#"
        SELECT
            only_sla_overtime, only_critical_site, only_impacted_service,
            enable_proactive_sla_alert, muted_stages_json, wo_types_json
        FROM user_notif_prefs
        WHERE user_id = ?
        "#,
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;

    let Some((only_sla, only_crit, only_imp, enable_proactive, muted_json, types_json)) = row
    else {
        return Ok(NotifFilterPrefs::default());
    };

    Ok(NotifFilterPrefs {
        only_sla_overtime: only_sla != 0,
        only_critical_site: only_crit != 0,
        only_impacted_service: only_imp != 0,
        enable_proactive_sla_alert: enable_proactive != 0,
        muted_stages: serde_json::from_str(&muted_json).unwrap_or_default(),
        wo_types: serde_json::from_str(&types_json)
            .unwrap_or_else(|_| vec!["CM".to_string(), "PLM".to_string()]),
    })
}

pub async fn save_user_notif_prefs(
    pool: &SqlitePool,
    user_id: i64,
    prefs: &NotifFilterPrefs,
) -> Result<()> {
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let muted_json = serde_json::to_string(&prefs.muted_stages)?;
    let types_json = serde_json::to_string(&prefs.wo_types)?;
    sqlx::query(
        r#"
        INSERT OR REPLACE INTO user_notif_prefs (
            user_id, only_sla_overtime, only_critical_site, only_impacted_service,
            enable_proactive_sla_alert, muted_stages_json, wo_types_json, updated_at_utc
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(user_id)
    .bind(if prefs.only_sla_overtime { 1_i64 } else { 0_i64 })
    .bind(if prefs.only_critical_site { 1_i64 } else { 0_i64 })
    .bind(if prefs.only_impacted_service { 1_i64 } else { 0_i64 })
    .bind(if prefs.enable_proactive_sla_alert { 1_i64 } else { 0_i64 })
    .bind(muted_json)
    .bind(types_json)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_notification(
    pool: &SqlitePool,
    recipient_user_id: i64,
    sync_batch_id: Option<&str>,
    task_id: i64,
    ticket_no: &str,
    site_code: Option<&str>,
    wo_type: Option<&str>,
    event_source: &str,
    change_type: &str,
    is_silent: bool,
    summary_text: &str,
    diff_json: &str,
    created_at_utc: &str,
) -> Result<i64> {
    let res = sqlx::query(
        r#"
        INSERT INTO controller_notifications (
            recipient_user_id, sync_batch_id, task_id, ticket_no, site_code, wo_type,
            event_source, change_type, is_silent, summary_text, diff_json, is_read, created_at_utc
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)
        "#,
    )
    .bind(recipient_user_id)
    .bind(sync_batch_id)
    .bind(task_id)
    .bind(ticket_no)
    .bind(site_code)
    .bind(wo_type)
    .bind(event_source)
    .bind(change_type)
    .bind(if is_silent { 1_i64 } else { 0_i64 })
    .bind(summary_text)
    .bind(diff_json)
    .bind(created_at_utc)
    .execute(pool)
    .await?;

    Ok(res.last_insert_rowid())
}

pub async fn load_all_wo_details(pool: &SqlitePool) -> Result<Vec<WorkOrderDetail>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT payload_json FROM wo_snapshots ORDER BY odoo_write_date_utc DESC, task_id DESC",
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for (raw,) in rows {
        if let Ok(detail) = serde_json::from_str::<WorkOrderDetail>(&raw) {
            out.push(detail);
        }
    }
    Ok(out)
}

pub async fn load_wo_detail_by_id(
    pool: &SqlitePool,
    task_id: i64,
) -> Result<Option<WorkOrderDetail>> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT payload_json FROM wo_snapshots WHERE task_id = ?")
            .bind(task_id)
            .fetch_optional(pool)
            .await?;

    let Some((raw,)) = row else {
        return Ok(None);
    };
    let detail: WorkOrderDetail =
        serde_json::from_str(&raw).context("Corrupt payload_json in wo_snapshots")?;
    Ok(Some(detail))
}

#[derive(sqlx::FromRow)]
struct NotifDbRow {
    id: i64,
    recipient_user_id: i64,
    sync_batch_id: Option<String>,
    task_id: i64,
    ticket_no: String,
    site_code: Option<String>,
    wo_type: Option<String>,
    event_source: String,
    change_type: String,
    is_silent: i64,
    summary_text: String,
    diff_json: String,
    is_read: i64,
    created_at_utc: String,
}

fn parse_event_source(raw: &str) -> EventSource {
    match raw.trim() {
        "trigger_sync" => EventSource::TriggerSync,
        "fallback_poll" => EventSource::FallbackPoll,
        "webhook" => EventSource::Webhook,
        "sla_watchdog" => EventSource::SlaWatchdog,
        "daily_reconcile" => EventSource::DailyReconcile,
        _ => EventSource::FallbackPoll,
    }
}

pub async fn list_notifications_for_user(
    pool: &SqlitePool,
    user_id: i64,
    unread_only: bool,
    sync_batch_id: Option<&str>,
    limit: i64,
) -> Result<Vec<ChangeNotification>> {
    let clamped_limit = limit.clamp(1, 200);
    let rows: Vec<NotifDbRow> = sqlx::query_as(
        r#"
        SELECT
            id, recipient_user_id, sync_batch_id, task_id, ticket_no, site_code, wo_type,
            event_source, change_type, is_silent, summary_text, diff_json, is_read, created_at_utc
        FROM controller_notifications
        WHERE recipient_user_id = ?
          AND (? = 0 OR is_read = 0)
          AND (? IS NULL OR sync_batch_id = ?)
        ORDER BY created_at_utc DESC, id DESC
        LIMIT ?
        "#,
    )
    .bind(user_id)
    .bind(if unread_only { 1_i64 } else { 0_i64 })
    .bind(sync_batch_id)
    .bind(sync_batch_id)
    .bind(clamped_limit)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let diffs: Vec<DiffField> = serde_json::from_str(&r.diff_json).unwrap_or_default();
            ChangeNotification {
                id: r.id,
                recipient_user_id: r.recipient_user_id,
                sync_batch_id: r.sync_batch_id,
                task_id: r.task_id,
                ticket_no: r.ticket_no,
                site_code: r.site_code,
                wo_type: r.wo_type,
                event_source: parse_event_source(&r.event_source),
                change_type: ChangeType::from_db_str(&r.change_type),
                is_silent: r.is_silent != 0,
                summary_text: r.summary_text,
                diffs,
                is_read: r.is_read != 0,
                created_at_utc: r.created_at_utc,
            }
        })
        .collect())
}

pub async fn count_unread_notifications(pool: &SqlitePool, user_id: i64) -> Result<i64> {
    let (cnt,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM controller_notifications WHERE recipient_user_id = ? AND is_read = 0",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    Ok(cnt)
}

pub async fn mark_notifications_read(
    pool: &SqlitePool,
    user_id: i64,
    ids: &[i64],
    all: bool,
) -> Result<u64> {
    if all {
        let res = sqlx::query(
            "UPDATE controller_notifications SET is_read = 1 WHERE recipient_user_id = ? AND is_read = 0",
        )
        .bind(user_id)
        .execute(pool)
        .await?;
        return Ok(res.rows_affected());
    }

    let mut updated = 0u64;
    for &id in ids {
        let res = sqlx::query(
            "UPDATE controller_notifications SET is_read = 1 WHERE id = ? AND recipient_user_id = ? AND is_read = 0",
        )
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
        updated += res.rows_affected();
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_migrations_and_30_day_pruning() {
        let pool = init_pool(":memory:").await.expect("in-memory sqlite init");

        let old_ts = (Utc::now() - Duration::days(31))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let fresh_ts = (Utc::now() - Duration::days(29))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();

        // Insert 1 old (>30d) and 1 fresh (<30d) WO snapshot
        for (id, tno, ts) in [
            (1_i64, "CM-OLD-001", &old_ts),
            (2_i64, "CM-NEW-002", &fresh_ts),
        ] {
            sqlx::query(
                r#"
                INSERT INTO wo_snapshots (
                    task_id, ticket_no, project_id, wo_type, stage_code,
                    payload_json, odoo_write_date_utc, cached_at_utc
                ) VALUES (?, ?, 3, 'CM', 'dispatched', '{}', ?, ?)
                "#,
            )
            .bind(id)
            .bind(tno)
            .bind(ts)
            .bind(ts)
            .execute(&pool)
            .await
            .unwrap();
        }

        // Insert 1 old (>30d) and 1 fresh (<30d) notification
        for (tno, ts) in [("CM-OLD-001", &old_ts), ("CM-NEW-002", &fresh_ts)] {
            sqlx::query(
                r#"
                INSERT INTO controller_notifications (
                    recipient_user_id, task_id, ticket_no, event_source,
                    change_type, summary_text, diff_json, created_at_utc
                ) VALUES (2, 1, ?, 'trigger_sync', 'new_wo', 'test', '[]', ?)
                "#,
            )
            .bind(tno)
            .bind(ts)
            .execute(&pool)
            .await
            .unwrap();
        }

        let stats = prune_old_records(&pool, 30).await.unwrap();
        assert_eq!(stats.deleted_snapshots, 1);
        assert_eq!(stats.deleted_notifications, 1);
        assert_eq!(count_wo_snapshots(&pool).await.unwrap(), 1);

        let freshness = get_sync_freshness(&pool).await.unwrap();
        assert_eq!(freshness.last_sync_status, "pending");
    }
}
