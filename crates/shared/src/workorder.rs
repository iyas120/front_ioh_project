use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};

/// Active stages where proactive local SLA countdown / breach checks apply.
pub const ACTIVE_STAGES: &[&str] = &["dispatched", "accepted", "inprocess"];

/// Computed visual SLA indicator for compact mobile cards & detail headers (PRD §5.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlaDisplayState {
    /// Confirmed `SLA OverTime` or `milestone_broken` from Odoo/TeleOWS.
    OverTime { label: String },
    /// Local proactive watchdog / countdown detected target passed before next TeleOWS batch.
    PotentialOverTime { overdue_minutes: i64 },
    /// Active WO still within SLA window with remaining minutes.
    Countdown { remaining_minutes: i64 },
    /// Terminal stage (completed/closed/canceled) or no SLA target available.
    Normal,
}

impl SlaDisplayState {
    /// Compute local SLA badge state from UTC strings (`YYYY-MM-DDTHH:MM:SSZ` or `YYYY-MM-DD HH:MM:SS`).
    pub fn compute(
        stage_code: &str,
        sla_status: Option<&str>,
        sla_target_at_utc: Option<&str>,
        date_deadline_utc: Option<&str>,
        now_utc: DateTime<Utc>,
    ) -> Self {
        if let Some(status) = sla_status {
            let trimmed = status.trim();
            if trimmed.eq_ignore_ascii_case("SLA OverTime")
                || trimmed.eq_ignore_ascii_case("milestone_broken")
            {
                return Self::OverTime {
                    label: trimmed.to_string(),
                };
            }
        }

        let stage_lower = stage_code.trim().to_ascii_lowercase();
        if !ACTIVE_STAGES.contains(&stage_lower.as_str()) {
            return Self::Normal;
        }

        let target = sla_target_at_utc
            .and_then(parse_utc_str)
            .or_else(|| date_deadline_utc.and_then(parse_utc_str));

        match target {
            Some(target_dt) => {
                let diff_mins = (target_dt - now_utc).num_minutes();
                if diff_mins < 0 {
                    Self::PotentialOverTime {
                        overdue_minutes: diff_mins.abs(),
                    }
                } else {
                    Self::Countdown {
                        remaining_minutes: diff_mins,
                    }
                }
            }
            None => Self::Normal,
        }
    }

    /// Format compact Indonesian badge label (e.g., `"Sisa 1j 24m"` or `"Potensi OverTime (+15m)"`).
    pub fn short_label(&self) -> String {
        match self {
            Self::OverTime { label } => label.clone(),
            Self::PotentialOverTime { overdue_minutes } => {
                format!("Potensi OverTime (+{})", format_duration_hm(*overdue_minutes))
            }
            Self::Countdown { remaining_minutes } => {
                format!("Sisa {}", format_duration_hm(*remaining_minutes))
            }
            Self::Normal => "Normal".to_string(),
        }
    }
}

/// Format minutes compactly in Indonesian (`1j 24m`, `45m`, `2h 3j`).
pub fn format_duration_hm(total_minutes: i64) -> String {
    let mins = total_minutes.max(0);
    let days = mins / (24 * 60);
    let hours = (mins % (24 * 60)) / 60;
    let rem_m = mins % 60;
    if days > 0 {
        format!("{days}h {hours}j")
    } else if hours > 0 {
        format!("{hours}j {rem_m}m")
    } else {
        format!("{rem_m}m")
    }
}

/// Parse ISO-8601 UTC (`2026-12-20T04:25:00Z`) or Odoo naive UTC (`2026-12-20 04:25:00`).
pub fn parse_utc_str(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc));
        }
    }
    None
}

/// Format UTC timestamp string into WIB (`UTC+7`) for UI display (PRD §1 #6).
pub fn format_utc_as_wib(raw: Option<&str>, pattern: &str) -> String {
    let Some(dt_utc) = raw.and_then(parse_utc_str) else {
        return "—".to_string();
    };
    let wib = FixedOffset::east_opt(7 * 3600).expect("valid +07:00 offset");
    dt_utc.with_timezone(&wib).format(pattern).to_string()
}

/// Clean placeholder battery backup values (`xxx` / empty -> `None`, PRD §1 #7).
pub fn clean_battery_display(raw: Option<&str>) -> Option<&str> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("xxx") {
        None
    } else {
        Some(s)
    }
}

/// Compact Work Order card DTO for narrow mobile screens (`360px–430px`, max 7 indicators, PRD §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkOrderCard {
    pub task_id: i64,
    pub ticket_no: String,
    pub wo_type: String,
    pub stage_code: String,
    pub current_phase: Option<String>,
    pub sla_status: Option<String>,
    pub sla_target_at_utc: Option<String>,
    pub date_deadline_utc: Option<String>,
    pub site_code: Option<String>,
    pub site_name: Option<String>,
    pub site_priority: Option<String>,
    pub region_name: Option<String>,
    /// Display title with fallback: `name` -> `cm.alarm.name` -> `description` snippet.
    pub display_title: String,
    pub primary_fme_name: Option<String>,
    pub handling_office_name: Option<String>,
    pub site_home_office_name: Option<String>,
    pub is_cross_office: bool,
    pub is_cross_rts: bool,
    pub default_rts_emp_id: Option<i64>,
    pub suspend_state: Option<String>,
    pub need_backup_pg: bool,
    pub impacted_service: bool,
    pub event_count: i64,
    pub attachment_count: i64,
    pub odoo_write_date_utc: String,
}

/// Paginated response wrapper for `GET /api/mobile/workorders`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkOrderListResponse {
    pub ok: bool,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub has_more: bool,
    pub items: Vec<WorkOrderCard>,
}

/// Read-only full Work Order detail for 3-tab mobile screen (`Kerja`, `Site`, `Riwayat`, PRD §5.5).
/// Intentionally omits binary photo payloads (text-only attachment count indicator).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkOrderDetail {
    pub id: i64,
    pub ticket_no: String,
    pub source_uuid: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub wo_type: String,
    pub project_id: i64,
    pub project_name: Option<String>,
    pub project_code: Option<String>,
    pub stage_code: String,
    pub current_phase: Option<String>,
    pub suspend_state: Option<String>,
    pub sla_status: Option<String>,
    pub sla_minutes: i64,
    pub sla_target_at_utc: Option<String>,
    pub date_deadline_utc: Option<String>,
    pub schedule_type: Option<String>,
    pub eta_bucket: Option<String>,
    pub is_read: bool,
    pub category_name: Option<String>,
    pub required_skill: Option<String>,
    pub handling_office_name: Option<String>,
    pub assigned_fmes: Vec<AssignedFme>,
    pub site: Option<SiteInfo>,
    pub timestamps: WoTimestamps,
    pub cm: Option<CmDetail>,
    pub plm: Option<PlmDetail>,
    pub score: Option<WoScore>,
    pub events: Vec<WoEvent>,
    /// Text-only count of attachments stored in Odoo (photos are NOT rendered in MVP).
    pub attachment_count: i64,
    pub write_date_utc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignedFme {
    pub id: i64,
    pub name: String,
    pub user_id: Option<i64>,
    pub login: Option<String>,
    pub x_external_code: Option<String>,
    pub home_office: Option<String>,
    pub manager_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteInfo {
    pub id: i64,
    pub site_code: String,
    pub name: String,
    pub province_code: Option<String>,
    pub province_name: Option<String>,
    pub region_code: Option<String>,
    pub region_name: Option<String>,
    pub priority_code: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub hub_type: Option<String>,
    pub power_type: Option<String>,
    pub is_platinum: bool,
    pub is_vip: bool,
    pub is_sdp: bool,
    pub home_office_name: Option<String>,
    pub maintenance_center_name: Option<String>,
    pub default_rts_emp_id: Option<i64>,
    pub default_rts_name: Option<String>,
    pub default_roh_emp_id: Option<i64>,
    pub default_roh_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WoTimestamps {
    pub earliest_start_utc: Option<String>,
    pub planned_start_travel_utc: Option<String>,
    pub planned_start_work_utc: Option<String>,
    pub planned_finish_work_utc: Option<String>,
    pub planned_travel_km: Option<f64>,
    pub actual_start_travel_utc: Option<String>,
    pub actual_start_work_utc: Option<String>,
    pub actual_finish_work_utc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmDetail {
    pub alarm_name: Option<String>,
    pub alarm_tag: Option<String>,
    pub ems_name: Option<String>,
    pub ems_vendor: Option<String>,
    pub network_type_name: Option<String>,
    pub fault_level: Option<String>,
    pub fault_type: Option<String>,
    pub parent_ticket_no: Option<String>,
    pub associate_ticket_no: Option<String>,
    pub source_ticket_no: Option<String>,
    pub tt_type: Option<String>,
    pub create_mode: Option<String>,
    pub root_cause_name: Option<String>,
    pub sub_root_cause_name: Option<String>,
    pub power_status: Option<String>,
    pub battery_backup: Option<String>,
    pub action_taken: Option<String>,
    pub update_description: Option<String>,
    pub impacted_service: bool,
    pub need_backup_pg: bool,
    pub has_dependency_site: bool,
    pub fault_first_occur_at_utc: Option<String>,
    pub fault_recovered_at_utc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlmDetail {
    pub template_name: Option<String>,
    pub template_version: Option<i64>,
    pub is_checklist: bool,
    pub checklist_version: i64,
    /// Raw JSON string from Odoo; rendered as read-only key-value list when non-empty.
    pub additional_data: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WoScore {
    pub rule_code: Option<String>,
    pub final_score: f64,
    pub matrix_score: f64,
    pub rank: i64,
    pub logic: Option<String>,
    pub scored_at_utc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WoEvent {
    pub id: i64,
    pub event_type: String,
    pub event_time_utc: String,
    pub operator_name: Option<String>,
    pub reason_name: Option<String>,
    pub description: Option<String>,
    pub geo_direction: Option<String>,
    pub target_user_name: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    /// Text-only count of photos attached to this event in Odoo (no image rendering).
    pub attachment_count: i64,
}
