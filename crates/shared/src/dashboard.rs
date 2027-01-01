use serde::{Deserialize, Serialize};

/// Data freshness metadata displayed in `FreshnessBar` (PRD §3.1, §4, §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncFreshnessStatus {
    pub last_teleows_pull_at_utc: Option<String>,
    pub last_server_sync_at_utc: Option<String>,
    pub last_sync_mode: Option<String>,
    pub last_sync_changed_count: i64,
    pub last_sync_status: String,
    pub next_expected_sync_utc: Option<String>,
    /// True when more than 120 minutes have elapsed since last TeleOWS/server sync.
    pub is_stale: bool,
}

impl Default for SyncFreshnessStatus {
    fn default() -> Self {
        Self {
            last_teleows_pull_at_utc: None,
            last_server_sync_at_utc: None,
            last_sync_mode: None,
            last_sync_changed_count: 0,
            last_sync_status: "pending".to_string(),
            next_expected_sync_utc: None,
            is_stale: false,
        }
    }
}

/// KPI summary & hierarchy breakdown for `DashboardHome` (PRD §5.3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KpiSummary {
    pub active_wo_count: i64,
    pub sla_overtime_count: i64,
    pub potential_overtime_count: i64,
    pub critical_site_count: i64,
    pub service_impacted_count: i64,
    pub need_backup_pg_count: i64,
    pub suspended_count: i64,
    pub cm_active_count: i64,
    pub plm_active_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaBreakdown {
    pub entity_id: i64,
    /// `"fme"` (for RTS dashboard) | `"rts"` (for ROH/RSM/PM dashboard) | `"region"`
    pub entity_type: String,
    pub name: String,
    pub active_count: i64,
    pub overtime_count: i64,
    pub potential_overtime_count: i64,
    pub cross_area_count: i64,
    pub overtime_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardSummaryResponse {
    pub ok: bool,
    pub kpi: KpiSummary,
    pub breakdowns: Vec<AreaBreakdown>,
    pub sync_status: SyncFreshnessStatus,
}

/// Internal payload sent by `sync_teleows_to_odoo.sh` to `POST /internal/trigger-sync` (PRD §3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerSyncRequest {
    pub mode: String,
    pub region: String,
    pub project_code: String,
    pub teleows_pulled_at_utc: String,
    pub teleows_row_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerSyncResponse {
    pub ok: bool,
    pub sync_batch_id: Option<String>,
    pub synced_count: i64,
    pub changed_count: i64,
    pub sync_status: SyncFreshnessStatus,
}
