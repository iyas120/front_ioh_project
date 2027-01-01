use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::json;
use shared::{
    AssignedFme, CmDetail, ControllerProfile, EmployeeProfile, PlmDetail, ProjectScope,
    RegionScope, SiteInfo, UserRole, UserScope, WoEvent, WoScore, WoTimestamps, WorkOrderDetail,
};
use tokio::sync::RwLock;

use crate::config::AppConfig;

#[derive(Debug, Clone)]
pub enum OdooError {
    Unauthorized(String),
    BadRequest(String),
    Upstream(String),
}

impl std::fmt::Display for OdooError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(m) => write!(f, "Odoo unauthorized: {m}"),
            Self::BadRequest(m) => write!(f, "Odoo bad request: {m}"),
            Self::Upstream(m) => write!(f, "Odoo upstream error: {m}"),
        }
    }
}

impl std::error::Error for OdooError {}

#[derive(Debug, Clone)]
pub struct OdooLoginResult {
    pub access_token: String,
    pub expires_at_utc: Option<String>,
    pub profile: ControllerProfile,
}

#[derive(Debug, Clone)]
pub struct OdooOrgEmployee {
    pub employee_id: i64,
    pub user_id: Option<i64>,
    pub name: String,
    pub external_code: Option<String>,
    pub role: String,
    pub parent_employee_id: Option<i64>,
    pub home_region_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct OdooWoSummaryItem {
    pub id: i64,
    pub write_date_utc: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OdooWoListPage {
    pub has_more: bool,
    pub server_time_utc: Option<String>,
    pub items: Vec<OdooWoSummaryItem>,
}

#[derive(Clone)]
pub struct OdooClient {
    base_url: String,
    http: reqwest::Client,
    service_api_key: Option<String>,
    fallback_login: Option<String>,
    fallback_password: Option<String>,
    cached_fallback_token: Arc<RwLock<Option<String>>>,
}

impl OdooClient {
    pub fn from_config(config: &AppConfig) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            base_url: config.odoo_base_url.clone(),
            http,
            service_api_key: config.odoo_service_api_key.clone(),
            fallback_login: config.odoo_service_login.clone(),
            fallback_password: config.odoo_service_password.clone(),
            cached_fallback_token: Arc::new(RwLock::new(None)),
        })
    }

    /// Resolve Bearer token for server-to-Odoo background calls.
    /// Priority 1: `ODOO_SERVICE_API_KEY` (no password needed in `.env`).
    /// Fallback (dev): login once via `ODOO_SERVICE_LOGIN` / `ODOO_SERVICE_PASSWORD` & cache key.
    pub async fn get_service_token(&self) -> Result<String, OdooError> {
        if let Some(ref key) = self.service_api_key {
            return Ok(key.clone());
        }
        if let Some(ref cached) = *self.cached_fallback_token.read().await {
            return Ok(cached.clone());
        }
        let (Some(login), Some(password)) = (&self.fallback_login, &self.fallback_password) else {
            return Err(OdooError::Unauthorized(
                "Neither ODOO_SERVICE_API_KEY nor ODOO_SERVICE_LOGIN/PASSWORD is configured.".into(),
            ));
        };
        let res = self
            .login_user(login, password, Some("IOH Monitor Server (Service Sync)"))
            .await?;
        let mut guard = self.cached_fallback_token.write().await;
        *guard = Some(res.access_token.clone());
        Ok(res.access_token)
    }

    /// Verify service API key / fallback credentials against Odoo `GET /api/v1/ioh/auth/me`.
    pub async fn verify_service_auth(&self) -> Result<ControllerProfile, OdooError> {
        let tok = self.get_service_token().await?;
        self.fetch_me(&tok).await
    }

    /// Proxy user login to Odoo `POST /api/v1/ioh/auth/login` (issues native `res.users.apikeys`).
    pub async fn login_user(
        &self,
        login: &str,
        password: &str,
        device_name: Option<&str>,
    ) -> Result<OdooLoginResult, OdooError> {
        let url = format!("{}/api/v1/ioh/auth/login", self.base_url);
        let body = json!({
            "login": login,
            "password": password,
            "device_name": device_name.unwrap_or("IOH Controller App"),
            "expires_in_days": 30
        });

        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OdooError::Upstream(format!("Failed reading Odoo response: {e}")))?;

        if !status.is_success() {
            return Err(map_odoo_error(status, &text));
        }

        let parsed: RawLoginResponse = serde_json::from_str(&text)
            .map_err(|e| OdooError::Upstream(format!("Invalid Odoo login JSON: {e}")))?;
        if !parsed.ok {
            return Err(OdooError::Unauthorized("Odoo rejected credentials.".into()));
        }

        Ok(OdooLoginResult {
            access_token: parsed.access_token,
            expires_at_utc: parsed.expires_at,
            profile: parsed.profile.into_shared(),
        })
    }

    /// Fetch active user profile from Odoo `GET /api/v1/ioh/auth/me` using an Odoo Bearer API key.
    pub async fn fetch_me(&self, odoo_token: &str) -> Result<ControllerProfile, OdooError> {
        let url = format!("{}/api/v1/ioh/auth/me", self.base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(odoo_token)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OdooError::Upstream(format!("Failed reading Odoo /me response: {e}")))?;

        if !status.is_success() {
            return Err(map_odoo_error(status, &text));
        }

        let parsed: RawMeResponse = serde_json::from_str(&text)
            .map_err(|e| OdooError::Upstream(format!("Invalid Odoo /me JSON: {e}")))?;
        Ok(parsed.profile.into_shared())
    }

    /// Revoke an Odoo Bearer API key via `POST /api/v1/ioh/auth/logout`.
    pub async fn logout_user(&self, odoo_token: &str) -> Result<bool, OdooError> {
        let url = format!("{}/api/v1/ioh/auth/logout", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(odoo_token)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        if resp.status() == StatusCode::UNAUTHORIZED {
            return Ok(false);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_odoo_error(status, &text));
        }
        let parsed: RawLogoutResponse = resp.json().await.unwrap_or(RawLogoutResponse {
            revoked: true,
        });
        Ok(parsed.revoked)
    }

    /// Pull organization hierarchy from Odoo 20 native `/json/2/hr.employee/search_read`
    /// using the service API key (`scope='rpc'`).
    pub async fn fetch_org_employees(&self) -> Result<Vec<OdooOrgEmployee>, OdooError> {
        let token = self.get_service_token().await?;
        let url = format!("{}/json/2/hr.employee/search_read", self.base_url);
        let body = json!({
            "domain": [],
            "fields": ["id", "name", "user_id", "job_id", "parent_id", "x_external_code", "x_home_region_id"]
        });

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OdooError::Upstream(format!("Failed reading hr.employee response: {e}")))?;

        if !status.is_success() {
            return Err(map_odoo_error(status, &text));
        }

        let rows: Vec<RawJson2Employee> = serde_json::from_str(&text)
            .map_err(|e| OdooError::Upstream(format!("Invalid hr.employee JSON: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let job_name = r.job_id.name();
                let role = infer_org_role(job_name.as_deref());
                OdooOrgEmployee {
                    employee_id: r.id,
                    user_id: r.user_id.id(),
                    name: r.name,
                    external_code: r.x_external_code.into_opt(),
                    role,
                    parent_employee_id: r.parent_id.id(),
                    home_region_id: r.x_home_region_id.id(),
                }
            })
            .collect())
    }

    /// Pull one page of Work Orders from Odoo `/api/v1/ioh/workorders` (supports `updated_since`).
    pub async fn fetch_workorders_page(
        &self,
        updated_since: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<OdooWoListPage, OdooError> {
        let token = self.get_service_token().await?;
        let url = format!("{}/api/v1/ioh/workorders", self.base_url);
        let mut query: Vec<(&str, String)> = vec![
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
            ("order", "write_date_asc".to_string()),
            ("include_archived", "true".to_string()),
        ];
        if let Some(since) = updated_since {
            if !since.trim().is_empty() {
                query.push(("updated_since", since.trim().to_string()));
            }
        }

        let resp = self
            .http
            .get(&url)
            .bearer_auth(&token)
            .query(&query)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OdooError::Upstream(format!("Failed reading workorders list: {e}")))?;

        if !status.is_success() {
            return Err(map_odoo_error(status, &text));
        }

        let parsed: RawWoListResponse = serde_json::from_str(&text)
            .map_err(|e| OdooError::Upstream(format!("Invalid workorders list JSON: {e}")))?;

        Ok(OdooWoListPage {
            has_more: parsed.meta.has_more,
            server_time_utc: parsed.meta.server_time_utc,
            items: parsed
                .items
                .into_iter()
                .map(|i| OdooWoSummaryItem {
                    id: i.id,
                    write_date_utc: i.write_date,
                })
                .collect(),
        })
    }

    /// Pull full read-only WorkOrderDetail for 1 Work Order from `/api/v1/ioh/workorders/{id}`.
    pub async fn fetch_workorder_detail(&self, task_id: i64) -> Result<WorkOrderDetail, OdooError> {
        let token = self.get_service_token().await?;
        let url = format!("{}/api/v1/ioh/workorders/{task_id}", self.base_url);

        let resp = self
            .http
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| OdooError::Upstream(format!("Cannot reach Odoo at {url}: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OdooError::Upstream(format!("Failed reading WO {task_id} detail: {e}")))?;

        if !status.is_success() {
            return Err(map_odoo_error(status, &text));
        }

        let parsed: RawWoDetailEnvelope = serde_json::from_str(&text)
            .map_err(|e| OdooError::Upstream(format!("Invalid WO {task_id} detail JSON: {e}")))?;

        Ok(parsed.workorder.into_shared())
    }
}

fn infer_org_role(job_name: Option<&str>) -> String {
    let Some(j) = job_name else {
        return "FME".to_string();
    };
    let u = j.trim().to_ascii_uppercase();
    if u.contains("DISPATCH") || u.contains("NOC") {
        "DISPATCHER".to_string()
    } else if u == "PM" || u.contains("PROJECT MANAGER") {
        "PM".to_string()
    } else if u == "RSM" || u.contains("REGIONAL SERVICE") {
        "RSM".to_string()
    } else if u == "ROH" || u.contains("OPERATION HEAD") {
        "ROH".to_string()
    } else if u == "RTS" || u.contains("TERRITORY SUPERVISOR") {
        "RTS".to_string()
    } else {
        "FME".to_string()
    }
}

fn map_odoo_error(status: StatusCode, body: &str) -> OdooError {
    let msg = serde_json::from_str::<RawErrorEnvelope>(body)
        .ok()
        .and_then(|e| e.error.map(|inner| inner.message))
        .unwrap_or_else(|| format!("HTTP {status}: {body}"));
    match status {
        StatusCode::UNAUTHORIZED => OdooError::Unauthorized(msg),
        StatusCode::BAD_REQUEST => OdooError::BadRequest(msg),
        _ => OdooError::Upstream(msg),
    }
}

// ==================== Raw Odoo /api/v1/ioh/auth/* JSON structs ====================

#[derive(Deserialize)]
struct RawErrorEnvelope {
    error: Option<RawErrorInner>,
}

#[derive(Deserialize)]
struct RawErrorInner {
    message: String,
}

#[derive(Deserialize)]
struct RawLoginResponse {
    ok: bool,
    access_token: String,
    expires_at: Option<String>,
    profile: RawProfile,
}

#[derive(Deserialize)]
struct RawMeResponse {
    profile: RawProfile,
}

#[derive(Deserialize)]
struct RawLogoutResponse {
    #[serde(default)]
    revoked: bool,
}

#[derive(Deserialize)]
struct RawProfile {
    user_id: i64,
    login: String,
    name: String,
    email: Option<String>,
    #[serde(default)]
    share: bool,
    #[serde(default)]
    account_type: String,
    #[serde(default)]
    roles: Vec<String>,
    primary_role: Option<String>,
    employee: Option<RawEmployee>,
    #[serde(default)]
    scope: RawScope,
}

#[derive(Deserialize)]
struct RawEmployee {
    id: i64,
    name: String,
    x_external_code: Option<String>,
    work_email: Option<String>,
    job: Option<RawIdName>,
    manager: Option<RawManager>,
    home_region: Option<RawRegion>,
    home_office: Option<RawIdName>,
    #[serde(default)]
    direct_subordinate_count: i64,
}

#[derive(Deserialize)]
struct RawIdName {
    id: i64,
    name: String,
}

#[derive(Deserialize)]
struct RawManager {
    id: i64,
    name: String,
}

#[derive(Deserialize)]
struct RawRegion {
    id: i64,
    code: String,
    name: String,
    level: String,
}

#[derive(Default, Deserialize)]
struct RawScope {
    #[serde(default)]
    allowed_projects: Vec<ProjectScope>,
    #[serde(default)]
    managed_regions: Vec<RawRegion>,
}

impl RawProfile {
    fn into_shared(self) -> ControllerProfile {
        let roles: Vec<UserRole> = self
            .roles
            .iter()
            .filter_map(|r| UserRole::from_odoo_code(r))
            .collect();
        let primary_role = self
            .primary_role
            .as_deref()
            .and_then(UserRole::from_odoo_code)
            .or_else(|| roles.first().copied());

        let employee = self.employee.map(|e| EmployeeProfile {
            id: e.id,
            name: e.name,
            x_external_code: e.x_external_code,
            work_email: e.work_email,
            job_name: e.job.map(|j| j.name),
            manager_id: e.manager.as_ref().map(|m| m.id),
            manager_name: e.manager.map(|m| m.name),
            home_region_id: e.home_region.as_ref().map(|r| r.id),
            home_region_code: e.home_region.as_ref().map(|r| r.code.clone()),
            home_region_name: e.home_region.map(|r| r.name),
            home_office_id: e.home_office.as_ref().map(|o| o.id),
            home_office_name: e.home_office.map(|o| o.name),
            direct_subordinate_count: e.direct_subordinate_count,
        });

        let managed_regions = self
            .scope
            .managed_regions
            .into_iter()
            .map(|r| RegionScope {
                id: r.id,
                code: r.code,
                name: r.name,
                level: r.level,
            })
            .collect();

        ControllerProfile {
            user_id: self.user_id,
            login: self.login,
            name: self.name,
            email: self.email,
            share: self.share,
            account_type: self.account_type,
            roles,
            primary_role,
            employee,
            scope: UserScope {
                allowed_projects: self.scope.allowed_projects,
                managed_regions,
            },
        }
    }
}

// ==================== Raw Odoo /json/2 & /api/v1/ioh/workorders JSON structs ====================

/// Handles Odoo ORM Many2one JSON value: either `false`/`null` or `[id, "Name"]`.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum OdooM2o {
    Pair(i64, String),
    #[allow(dead_code)]
    Bool(bool),
    #[default]
    Null,
}

impl OdooM2o {
    fn id(&self) -> Option<i64> {
        match self {
            Self::Pair(id, _) => Some(*id),
            _ => None,
        }
    }
    fn name(&self) -> Option<String> {
        match self {
            Self::Pair(_, name) => Some(name.clone()),
            _ => None,
        }
    }
}

/// Handles Odoo ORM Char JSON value: either `false`/`null` or `"string"`.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum OdooStr {
    Text(String),
    #[allow(dead_code)]
    Bool(bool),
    #[default]
    Null,
}

impl OdooStr {
    fn into_opt(self) -> Option<String> {
        match self {
            Self::Text(s) if !s.trim().is_empty() => Some(s),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct RawJson2Employee {
    id: i64,
    name: String,
    #[serde(default)]
    user_id: OdooM2o,
    #[serde(default)]
    job_id: OdooM2o,
    #[serde(default)]
    parent_id: OdooM2o,
    #[serde(default)]
    x_external_code: OdooStr,
    #[serde(default)]
    x_home_region_id: OdooM2o,
}

#[derive(Deserialize)]
struct RawWoListResponse {
    meta: RawWoListMeta,
    #[serde(default)]
    items: Vec<RawWoSummaryItem>,
}

#[derive(Deserialize)]
struct RawWoListMeta {
    #[serde(default)]
    has_more: bool,
    server_time_utc: Option<String>,
}

#[derive(Deserialize)]
struct RawWoSummaryItem {
    id: i64,
    write_date: Option<String>,
}

#[derive(Deserialize)]
struct RawWoDetailEnvelope {
    workorder: RawWoDetail,
}

#[derive(Deserialize)]
struct RawCodeName {
    #[allow(dead_code)]
    id: Option<i64>,
    code: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawNamedRef {
    id: i64,
    name: String,
}

#[derive(Deserialize)]
struct RawEmsRef {
    name: String,
    vendor: Option<String>,
}

#[derive(Deserialize)]
struct RawTemplateRef {
    name: String,
    version: Option<i64>,
}

#[derive(Deserialize)]
struct RawRuleRef {
    rule_code: Option<String>,
}

#[derive(Deserialize)]
struct RawSiteDetail {
    id: i64,
    site_code: String,
    name: String,
    province: Option<RawCodeName>,
    region: Option<RawCodeName>,
    priority: Option<RawCodeName>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    hub_type: Option<String>,
    power_type: Option<String>,
    #[serde(default)]
    is_platinum: bool,
    #[serde(default)]
    is_vip: bool,
    #[serde(default)]
    is_sdp: bool,
    home_office: Option<RawNamedRef>,
    maintenance_center: Option<RawNamedRef>,
    default_rts: Option<RawNamedRef>,
    default_roh: Option<RawNamedRef>,
}

#[derive(Default, Deserialize)]
struct RawTimestamps {
    earliest_start: Option<String>,
    planned_start_travel: Option<String>,
    planned_start_work: Option<String>,
    planned_finish_work: Option<String>,
    planned_travel_km: Option<f64>,
    actual_start_travel: Option<String>,
    actual_start_work: Option<String>,
    actual_finish_work: Option<String>,
}

#[derive(Deserialize)]
struct RawCmDetail {
    alarm: Option<RawNamedRef>,
    alarm_tag: Option<String>,
    ems: Option<RawEmsRef>,
    network_type: Option<RawNamedRef>,
    fault_level: Option<String>,
    fault_type: Option<String>,
    parent_ticket_no: Option<String>,
    associate_ticket_no: Option<String>,
    source_ticket_no: Option<String>,
    tt_type: Option<String>,
    create_mode: Option<String>,
    root_cause: Option<RawNamedRef>,
    sub_root_cause: Option<RawNamedRef>,
    power_status: Option<String>,
    battery_backup: Option<String>,
    action_taken: Option<String>,
    update_description: Option<String>,
    #[serde(default)]
    impacted_service: bool,
    #[serde(default)]
    need_backup_pg: bool,
    #[serde(default)]
    has_dependency_site: bool,
    fault_first_occur_at: Option<String>,
    fault_recovered_at: Option<String>,
}

#[derive(Deserialize)]
struct RawPlmDetail {
    template: Option<RawTemplateRef>,
    #[serde(default)]
    is_checklist: bool,
    #[serde(default = "default_one")]
    checklist_version: i64,
    additional_data: Option<String>,
}

fn default_one() -> i64 {
    1
}

#[derive(Deserialize)]
struct RawScoreDetail {
    rule: Option<RawRuleRef>,
    #[serde(default)]
    final_score: f64,
    #[serde(default)]
    matrix_score: f64,
    #[serde(default)]
    rank: i64,
    logic: Option<String>,
    scored_at: Option<String>,
}

#[derive(Deserialize)]
struct RawEventItem {
    id: i64,
    event_type: String,
    event_time: Option<String>,
    operator_user: Option<RawNamedRef>,
    operator_employee: Option<RawNamedRef>,
    reason: Option<RawNamedRef>,
    description: Option<String>,
    geo_direction: Option<String>,
    target_user: Option<RawNamedRef>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    #[serde(default)]
    attachments: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawWoDetail {
    id: i64,
    ticket_no: Option<String>,
    source_uuid: Option<String>,
    name: String,
    description: Option<String>,
    wo_type: Option<RawCodeName>,
    project: Option<RawCodeName>,
    stage: Option<RawCodeName>,
    current_phase: Option<String>,
    suspend_state: Option<String>,
    sla_status: Option<String>,
    #[serde(default)]
    sla_minutes: i64,
    sla_target_at: Option<String>,
    date_deadline: Option<String>,
    schedule_type: Option<String>,
    eta_bucket: Option<String>,
    #[serde(default)]
    is_read: bool,
    category: Option<RawNamedRef>,
    required_skill: Option<String>,
    handling_office: Option<RawNamedRef>,
    #[serde(default)]
    assigned_fmes: Vec<AssignedFme>,
    site: Option<RawSiteDetail>,
    #[serde(default)]
    timestamps: RawTimestamps,
    cm: Option<RawCmDetail>,
    plm: Option<RawPlmDetail>,
    score: Option<RawScoreDetail>,
    #[serde(default)]
    events: Vec<RawEventItem>,
    #[serde(default)]
    attachments: Vec<serde_json::Value>,
    write_date: Option<String>,
}

impl RawWoDetail {
    fn into_shared(self) -> WorkOrderDetail {
        let wo_type = self
            .wo_type
            .and_then(|w| w.code)
            .unwrap_or_else(|| "CM".to_string());
        let (project_id, project_name, project_code) = match self.project {
            Some(p) => (p.id.unwrap_or(0), p.name, p.code),
            None => (0, None, None),
        };
        let stage_code = self
            .stage
            .and_then(|s| s.code.or(s.name))
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "unscheduled".to_string());

        let site = self.site.map(|s| SiteInfo {
            id: s.id,
            site_code: s.site_code,
            name: s.name,
            province_code: s.province.as_ref().and_then(|p| p.code.clone()),
            province_name: s.province.and_then(|p| p.name),
            region_code: s.region.as_ref().and_then(|r| r.code.clone()),
            region_name: s.region.and_then(|r| r.name),
            priority_code: s.priority.and_then(|p| p.code),
            latitude: s.latitude,
            longitude: s.longitude,
            hub_type: s.hub_type,
            power_type: s.power_type,
            is_platinum: s.is_platinum,
            is_vip: s.is_vip,
            is_sdp: s.is_sdp,
            home_office_name: s.home_office.map(|o| o.name),
            maintenance_center_name: s.maintenance_center.map(|m| m.name),
            default_rts_emp_id: s.default_rts.as_ref().map(|r| r.id),
            default_rts_name: s.default_rts.map(|r| r.name),
            default_roh_emp_id: s.default_roh.as_ref().map(|r| r.id),
            default_roh_name: s.default_roh.map(|r| r.name),
        });

        let cm = self.cm.map(|c| CmDetail {
            alarm_name: c.alarm.map(|a| a.name),
            alarm_tag: c.alarm_tag,
            ems_name: c.ems.as_ref().map(|e| e.name.clone()),
            ems_vendor: c.ems.and_then(|e| e.vendor),
            network_type_name: c.network_type.map(|n| n.name),
            fault_level: c.fault_level,
            fault_type: c.fault_type,
            parent_ticket_no: c.parent_ticket_no,
            associate_ticket_no: c.associate_ticket_no,
            source_ticket_no: c.source_ticket_no,
            tt_type: c.tt_type,
            create_mode: c.create_mode,
            root_cause_name: c.root_cause.map(|r| r.name),
            sub_root_cause_name: c.sub_root_cause.map(|r| r.name),
            power_status: c.power_status,
            battery_backup: c.battery_backup,
            action_taken: c.action_taken,
            update_description: c.update_description,
            impacted_service: c.impacted_service,
            need_backup_pg: c.need_backup_pg,
            has_dependency_site: c.has_dependency_site,
            fault_first_occur_at_utc: c.fault_first_occur_at,
            fault_recovered_at_utc: c.fault_recovered_at,
        });

        let plm = self.plm.map(|p| PlmDetail {
            template_name: p.template.as_ref().map(|t| t.name.clone()),
            template_version: p.template.and_then(|t| t.version),
            is_checklist: p.is_checklist,
            checklist_version: p.checklist_version,
            additional_data: p.additional_data,
        });

        let score = self.score.map(|sc| WoScore {
            rule_code: sc.rule.and_then(|r| r.rule_code),
            final_score: sc.final_score,
            matrix_score: sc.matrix_score,
            rank: sc.rank,
            logic: sc.logic,
            scored_at_utc: sc.scored_at,
        });

        let events = self
            .events
            .into_iter()
            .map(|e| WoEvent {
                id: e.id,
                event_type: e.event_type,
                event_time_utc: e.event_time.unwrap_or_default(),
                operator_name: e
                    .operator_employee
                    .map(|em| em.name)
                    .or_else(|| e.operator_user.map(|u| u.name)),
                reason_name: e.reason.map(|r| r.name),
                description: e.description,
                geo_direction: e.geo_direction,
                target_user_name: e.target_user.map(|t| t.name),
                latitude: e.latitude,
                longitude: e.longitude,
                attachment_count: e.attachments.len() as i64,
            })
            .collect();

        WorkOrderDetail {
            id: self.id,
            ticket_no: self.ticket_no.unwrap_or_else(|| format!("WO-{}", self.id)),
            source_uuid: self.source_uuid,
            name: self.name,
            description: self.description,
            wo_type,
            project_id,
            project_name,
            project_code,
            stage_code,
            current_phase: self.current_phase,
            suspend_state: self.suspend_state,
            sla_status: self.sla_status,
            sla_minutes: self.sla_minutes,
            sla_target_at_utc: self.sla_target_at,
            date_deadline_utc: self.date_deadline,
            schedule_type: self.schedule_type,
            eta_bucket: self.eta_bucket,
            is_read: self.is_read,
            category_name: self.category.map(|c| c.name),
            required_skill: self.required_skill,
            handling_office_name: self.handling_office.map(|o| o.name),
            assigned_fmes: self.assigned_fmes,
            site,
            timestamps: WoTimestamps {
                earliest_start_utc: self.timestamps.earliest_start,
                planned_start_travel_utc: self.timestamps.planned_start_travel,
                planned_start_work_utc: self.timestamps.planned_start_work,
                planned_finish_work_utc: self.timestamps.planned_finish_work,
                planned_travel_km: self.timestamps.planned_travel_km,
                actual_start_travel_utc: self.timestamps.actual_start_travel,
                actual_start_work_utc: self.timestamps.actual_start_work,
                actual_finish_work_utc: self.timestamps.actual_finish_work,
            },
            cm,
            plm,
            score,
            events,
            attachment_count: self.attachments.len() as i64,
            write_date_utc: self
                .write_date
                .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()),
        }
    }
}
