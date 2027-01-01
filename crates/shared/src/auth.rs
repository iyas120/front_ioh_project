use serde::{Deserialize, Serialize};

/// Operational role in the IOH Field Maintenance hierarchy (PRD §2 & Odoo ioh_project).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum UserRole {
    Fme,
    Rts,
    Roh,
    Rsm,
    Pm,
    Dispatcher,
    System,
}

impl UserRole {
    /// Parse lowercase or uppercase role code from Odoo `/api/v1/ioh/auth/me`.
    pub fn from_odoo_code(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fme" => Some(Self::Fme),
            "rts" => Some(Self::Rts),
            "roh" => Some(Self::Roh),
            "rsm" => Some(Self::Rsm),
            "pm" => Some(Self::Pm),
            "dispatcher" | "noc" => Some(Self::Dispatcher),
            "system" | "admin" => Some(Self::System),
            _ => None,
        }
    }

    pub fn display_badge(&self) -> &'static str {
        match self {
            Self::Fme => "FME",
            Self::Rts => "RTS",
            Self::Roh => "ROH",
            Self::Rsm => "RSM",
            Self::Pm => "PM",
            Self::Dispatcher => "NOC",
            Self::System => "ADMIN",
        }
    }

    /// True if this role is a monitoring Controller (target persona of PRD v2.1).
    pub fn is_controller(&self) -> bool {
        matches!(
            self,
            Self::Rts | Self::Roh | Self::Rsm | Self::Pm | Self::Dispatcher | Self::System
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    pub login: String,
    pub password: String,
    #[serde(default)]
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginResponse {
    pub ok: bool,
    pub token_type: String,
    pub access_token: String,
    pub expires_at_utc: Option<String>,
    pub profile: ControllerProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControllerProfile {
    pub user_id: i64,
    pub login: String,
    pub name: String,
    pub email: Option<String>,
    pub share: bool,
    pub account_type: String,
    pub roles: Vec<UserRole>,
    pub primary_role: Option<UserRole>,
    pub employee: Option<EmployeeProfile>,
    pub scope: UserScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmployeeProfile {
    pub id: i64,
    pub name: String,
    pub x_external_code: Option<String>,
    pub work_email: Option<String>,
    pub job_name: Option<String>,
    pub manager_id: Option<i64>,
    pub manager_name: Option<String>,
    pub home_region_id: Option<i64>,
    pub home_region_code: Option<String>,
    pub home_region_name: Option<String>,
    pub home_office_id: Option<i64>,
    pub home_office_name: Option<String>,
    pub direct_subordinate_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserScope {
    pub allowed_projects: Vec<ProjectScope>,
    pub managed_regions: Vec<RegionScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectScope {
    pub id: i64,
    pub name: String,
    pub code: Option<String>,
    pub level: Option<String>,
    pub region_id: Option<i64>,
    pub region_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionScope {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub level: String,
}
