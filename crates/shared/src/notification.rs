use serde::{Deserialize, Serialize};

/// Category of detected WO change stored in `controller_notifications` (PRD §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeType {
    NewWo,
    StageChanged,
    SlaBreach,
    SlaPotentialBreach,
    FmeReassigned,
    Suspended,
    Canceled,
}

impl ChangeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NewWo => "new_wo",
            Self::StageChanged => "stage_changed",
            Self::SlaBreach => "sla_breach",
            Self::SlaPotentialBreach => "sla_potential_breach",
            Self::FmeReassigned => "fme_reassigned",
            Self::Suspended => "suspended",
            Self::Canceled => "canceled",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw.trim() {
            "new_wo" => Self::NewWo,
            "stage_changed" => Self::StageChanged,
            "sla_breach" => Self::SlaBreach,
            "sla_potential_breach" => Self::SlaPotentialBreach,
            "fme_reassigned" => Self::FmeReassigned,
            "suspended" => Self::Suspended,
            "canceled" => Self::Canceled,
            _ => Self::StageChanged,
        }
    }
}

/// Trigger origin of a notification (PRD §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventSource {
    TriggerSync,
    FallbackPoll,
    Webhook,
    SlaWatchdog,
    DailyReconcile,
}

impl EventSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TriggerSync => "trigger_sync",
            Self::FallbackPoll => "fallback_poll",
            Self::Webhook => "webhook",
            Self::SlaWatchdog => "sla_watchdog",
            Self::DailyReconcile => "daily_reconcile",
        }
    }

    pub fn display_tag(&self) -> &'static str {
        match self {
            Self::TriggerSync => "Batch Sync",
            Self::FallbackPoll => "Poll Sync",
            Self::Webhook => "Live",
            Self::SlaWatchdog => "Proactive SLA",
            Self::DailyReconcile => "Daily Reconcile",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffField {
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

/// Individual change notification item in `controller_notifications` & Inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeNotification {
    pub id: i64,
    pub recipient_user_id: i64,
    pub sync_batch_id: Option<String>,
    pub task_id: i64,
    pub ticket_no: String,
    pub site_code: Option<String>,
    pub wo_type: Option<String>,
    pub event_source: EventSource,
    pub change_type: ChangeType,
    pub is_silent: bool,
    pub summary_text: String,
    pub diffs: Vec<DiffField>,
    pub is_read: bool,
    pub created_at_utc: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestBreakdown {
    pub new_wo: usize,
    pub stage_changed: usize,
    pub sla_breach: usize,
    pub sla_potential_breach: usize,
    pub fme_reassigned: usize,
    pub suspended: usize,
    pub canceled: usize,
}

/// Coalesced WebSocket digest payload sent when `> 3` WOs change in 1 batch (PRD §3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDigestPayload {
    pub sync_batch_id: String,
    pub synced_at_utc: String,
    pub total_changed: usize,
    pub breakdown: DigestBreakdown,
    pub summary_text: String,
    pub sample_tickets: Vec<String>,
}

/// WebSocket server-to-client push message envelope (`/ws/mobile/stream`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsServerMessage {
    Single {
        notification: ChangeNotification,
    },
    BatchDigest {
        digest: BatchDigestPayload,
    },
    SyncStatusUpdate {
        status: crate::dashboard::SyncFreshnessStatus,
    },
    Pong {
        server_time_utc: String,
    },
}

/// Per-controller notification filter preferences (`user_notif_prefs`, PRD §3.1 & §5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifFilterPrefs {
    pub only_sla_overtime: bool,
    pub only_critical_site: bool,
    pub only_impacted_service: bool,
    pub enable_proactive_sla_alert: bool,
    pub muted_stages: Vec<String>,
    pub wo_types: Vec<String>,
}

impl Default for NotifFilterPrefs {
    fn default() -> Self {
        Self {
            only_sla_overtime: false,
            only_critical_site: false,
            only_impacted_service: false,
            enable_proactive_sla_alert: true,
            muted_stages: Vec::new(),
            wo_types: vec!["CM".to_string(), "PLM".to_string()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationListResponse {
    pub ok: bool,
    pub unread_count: i64,
    pub items: Vec<ChangeNotification>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkReadRequest {
    #[serde(default)]
    pub ids: Vec<i64>,
    #[serde(default)]
    pub all: bool,
}
