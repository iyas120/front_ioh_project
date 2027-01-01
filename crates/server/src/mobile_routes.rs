use std::collections::{HashMap, HashSet, VecDeque};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use shared::{
    ACTIVE_STAGES, AreaBreakdown, ControllerProfile, DashboardSummaryResponse, KpiSummary,
    MarkReadRequest, NotifFilterPrefs, NotificationListResponse, SlaDisplayState, UserRole,
    WorkOrderCard, WorkOrderDetail, WorkOrderListResponse,
};
use sqlx::SqlitePool;
use tracing::warn;

use crate::auth_routes::{api_error, require_session};
use crate::db::{self, OrgEmployeeRow};
use crate::AppState;

/// Resolved hierarchical visibility scope for the logged-in Controller (PRD §2 & §4).
struct ControllerScope {
    role: UserRole,
    allowed_projects: HashSet<i64>,
    subtree_emp_ids: HashSet<i64>,
    self_emp_id: Option<i64>,
    self_user_id: i64,
    org_by_emp: HashMap<i64, OrgEmployeeRow>,
}

impl ControllerScope {
    async fn resolve(pool: &SqlitePool, profile: &ControllerProfile) -> anyhow::Result<Self> {
        let org_rows = db::load_all_org_employees(pool).await?;
        let mut org_by_emp = HashMap::with_capacity(org_rows.len());
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        let mut emp_by_user: HashMap<i64, i64> = HashMap::new();

        for row in org_rows {
            if let Some(pid) = row.parent_employee_id {
                children.entry(pid).or_default().push(row.employee_id);
            }
            if let Some(uid) = row.user_id {
                emp_by_user.insert(uid, row.employee_id);
            }
            org_by_emp.insert(row.employee_id, row);
        }

        let role = profile
            .primary_role
            .or_else(|| profile.roles.first().copied())
            .unwrap_or(UserRole::Fme);

        let allowed_projects: HashSet<i64> = profile
            .scope
            .allowed_projects
            .iter()
            .map(|p| p.id)
            .collect();

        let self_emp_id = profile
            .employee
            .as_ref()
            .map(|e| e.id)
            .or_else(|| emp_by_user.get(&profile.user_id).copied());

        // BFS downward to collect self + all subordinates (e.g. ROH -> RTSs -> FMEs)
        let mut subtree_emp_ids = HashSet::new();
        if let Some(root_emp) = self_emp_id {
            let mut queue = VecDeque::new();
            queue.push_back(root_emp);
            while let Some(curr) = queue.pop_front() {
                if !subtree_emp_ids.insert(curr) {
                    continue;
                }
                if let Some(kids) = children.get(&curr) {
                    for &kid in kids {
                        queue.push_back(kid);
                    }
                }
            }
        }

        Ok(Self {
            role,
            allowed_projects,
            subtree_emp_ids,
            self_emp_id,
            self_user_id: profile.user_id,
            org_by_emp,
        })
    }

    fn can_view(&self, wo: &WorkOrderDetail) -> bool {
        if !self.allowed_projects.is_empty() && !self.allowed_projects.contains(&wo.project_id) {
            return false;
        }

        match self.role {
            UserRole::System | UserRole::Pm | UserRole::Dispatcher => true,
            UserRole::Rsm | UserRole::Roh | UserRole::Rts => {
                if self.subtree_emp_ids.is_empty() {
                    return false;
                }
                // Visible if any assigned FME is in controller's subtree...
                let fme_match = wo
                    .assigned_fmes
                    .iter()
                    .any(|f| self.subtree_emp_ids.contains(&f.id));
                if fme_match {
                    return true;
                }
                // ...OR site belongs to an RTS in controller's subtree (cross-RTS backup!)
                if let Some(site_rts) = wo.site.as_ref().and_then(|s| s.default_rts_emp_id) {
                    if self.subtree_emp_ids.contains(&site_rts) {
                        return true;
                    }
                }
                false
            }
            UserRole::Fme => wo.assigned_fmes.iter().any(|f| {
                self.self_emp_id == Some(f.id) || f.user_id == Some(self.self_user_id)
            }),
        }
    }

    /// Resolve the RTS manager employee_id for an assigned FME (from payload or org_employees cache).
    fn fme_rts_id(&self, wo: &WorkOrderDetail) -> Option<i64> {
        let fme = wo.assigned_fmes.first()?;
        if let Some(mgr) = fme.manager_id {
            return Some(mgr);
        }
        self.org_by_emp
            .get(&fme.id)
            .and_then(|row| row.parent_employee_id)
    }

    fn is_cross_rts(&self, wo: &WorkOrderDetail) -> bool {
        let Some(site_rts) = wo.site.as_ref().and_then(|s| s.default_rts_emp_id) else {
            return false;
        };
        if wo.assigned_fmes.is_empty() {
            return false;
        }
        wo.assigned_fmes.iter().any(|f| {
            let mgr = f
                .manager_id
                .or_else(|| self.org_by_emp.get(&f.id).and_then(|r| r.parent_employee_id));
            matches!(mgr, Some(m) if m != site_rts)
        })
    }

    fn employee_name(&self, emp_id: i64) -> String {
        self.org_by_emp
            .get(&emp_id)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| format!("Emp #{emp_id}"))
    }
}

fn is_active_stage(stage_code: &str) -> bool {
    ACTIVE_STAGES.contains(&stage_code.trim().to_ascii_lowercase().as_str())
}

fn compute_display_title(wo: &WorkOrderDetail) -> String {
    let name = wo.name.trim();
    if !name.is_empty() && name != wo.ticket_no {
        return name.to_string();
    }
    if let Some(alarm) = wo
        .cm
        .as_ref()
        .and_then(|c| c.alarm_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return alarm.to_string();
    }
    if let Some(tpl) = wo
        .plm
        .as_ref()
        .and_then(|p| p.template_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return tpl.to_string();
    }
    if let Some(desc) = wo
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let snippet: String = desc.chars().take(80).collect();
        return snippet;
    }
    wo.ticket_no.clone()
}

fn to_workorder_card(scope: &ControllerScope, wo: &WorkOrderDetail) -> WorkOrderCard {
    let site_home_office = wo
        .site
        .as_ref()
        .and_then(|s| s.home_office_name.clone());
    let is_cross_office = match (&wo.handling_office_name, &site_home_office) {
        (Some(h), Some(s)) if !h.trim().is_empty() && !s.trim().is_empty() => {
            !h.trim().eq_ignore_ascii_case(s.trim())
        }
        _ => false,
    };

    WorkOrderCard {
        task_id: wo.id,
        ticket_no: wo.ticket_no.clone(),
        wo_type: wo.wo_type.clone(),
        stage_code: wo.stage_code.clone(),
        current_phase: wo.current_phase.clone(),
        sla_status: wo.sla_status.clone(),
        sla_target_at_utc: wo.sla_target_at_utc.clone(),
        date_deadline_utc: wo.date_deadline_utc.clone(),
        site_code: wo.site.as_ref().map(|s| s.site_code.clone()),
        site_name: wo.site.as_ref().map(|s| s.name.clone()),
        site_priority: wo.site.as_ref().and_then(|s| s.priority_code.clone()),
        region_name: wo.site.as_ref().and_then(|s| s.region_name.clone()),
        display_title: compute_display_title(wo),
        primary_fme_name: wo.assigned_fmes.first().map(|f| f.name.clone()),
        handling_office_name: wo.handling_office_name.clone(),
        site_home_office_name: site_home_office,
        is_cross_office,
        is_cross_rts: scope.is_cross_rts(wo),
        default_rts_emp_id: wo.site.as_ref().and_then(|s| s.default_rts_emp_id),
        suspend_state: wo.suspend_state.clone(),
        need_backup_pg: wo.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false),
        impacted_service: wo.cm.as_ref().map(|c| c.impacted_service).unwrap_or(false),
        event_count: wo.events.len() as i64,
        attachment_count: wo.attachment_count,
        odoo_write_date_utc: wo.write_date_utc.clone(),
    }
}

/// `GET /api/mobile/sync/status` (PRD §4).
pub async fn sync_status_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_session(&state, &headers).await {
        return resp;
    }
    match db::get_sync_freshness(&state.pool).await {
        Ok(status) => (StatusCode::OK, Json(status)).into_response(),
        Err(err) => {
            warn!(?err, "Failed reading sync_state");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed loading sync freshness status.",
            )
        }
    }
}

/// `GET /api/mobile/dashboard/summary` (PRD §4 & §5.3).
pub async fn dashboard_summary_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let scope = match ControllerScope::resolve(&state.pool, &sess.profile).await {
        Ok(sc) => sc,
        Err(err) => {
            warn!(?err, "Failed resolving controller scope");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "scope_error",
                "Failed resolving organization scope.",
            );
        }
    };

    let all_wos = match db::load_all_wo_details(&state.pool).await {
        Ok(v) => v,
        Err(err) => {
            warn!(?err, "Failed loading wo_snapshots");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed querying Work Order snapshots.",
            );
        }
    };

    let now_utc = Utc::now();
    let mut kpi = KpiSummary::default();

    // Breakdown accumulator: entity_id -> (entity_type, name, active, overtime, potential, cross)
    let mut groups: HashMap<i64, (&'static str, String, i64, i64, i64, i64)> = HashMap::new();

    for wo in all_wos.iter().filter(|w| scope.can_view(w)) {
        if !is_active_stage(&wo.stage_code) {
            continue;
        }
        kpi.active_wo_count += 1;

        let sla_state = SlaDisplayState::compute(
            &wo.stage_code,
            wo.sla_status.as_deref(),
            wo.sla_target_at_utc.as_deref(),
            wo.date_deadline_utc.as_deref(),
            now_utc,
        );
        let is_overtime = matches!(sla_state, SlaDisplayState::OverTime { .. });
        let is_potential = matches!(sla_state, SlaDisplayState::PotentialOverTime { .. });
        let is_cross = scope.is_cross_rts(wo);

        if is_overtime {
            kpi.sla_overtime_count += 1;
        }
        if is_potential {
            kpi.potential_overtime_count += 1;
        }
        if wo
            .site
            .as_ref()
            .and_then(|s| s.priority_code.as_deref())
            .map(|p| p.eq_ignore_ascii_case("CRITICAL"))
            .unwrap_or(false)
        {
            kpi.critical_site_count += 1;
        }
        if wo.cm.as_ref().map(|c| c.impacted_service).unwrap_or(false) {
            kpi.service_impacted_count += 1;
        }
        if wo.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false) {
            kpi.need_backup_pg_count += 1;
        }
        if wo
            .suspend_state
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("suspended"))
            .unwrap_or(false)
        {
            kpi.suspended_count += 1;
        }
        if wo.wo_type.eq_ignore_ascii_case("PLM") {
            kpi.plm_active_count += 1;
        } else {
            kpi.cm_active_count += 1;
        }

        // Breakdown entity depends on Controller role (PRD §5.3)
        let (entity_type, entity_id, entity_name) = if scope.role == UserRole::Rts {
            if let Some(fme) = wo.assigned_fmes.first() {
                ("fme", fme.id, fme.name.clone())
            } else {
                ("fme", 0, "Unassigned".to_string())
            }
        } else {
            let rts_id = wo
                .site
                .as_ref()
                .and_then(|s| s.default_rts_emp_id)
                .or_else(|| scope.fme_rts_id(wo))
                .unwrap_or(0);
            let rts_name = if rts_id == 0 {
                "Unassigned RTS".to_string()
            } else {
                wo.site
                    .as_ref()
                    .and_then(|s| s.default_rts_name.clone())
                    .unwrap_or_else(|| scope.employee_name(rts_id))
            };
            ("rts", rts_id, rts_name)
        };

        let entry = groups
            .entry(entity_id)
            .or_insert_with(|| (entity_type, entity_name, 0, 0, 0, 0));
        entry.2 += 1;
        if is_overtime {
            entry.3 += 1;
        }
        if is_potential {
            entry.4 += 1;
        }
        if is_cross {
            entry.5 += 1;
        }
    }

    let mut breakdowns: Vec<AreaBreakdown> = groups
        .into_iter()
        .map(|(entity_id, (etype, name, active, ot, pot, cross))| {
            let overtime_pct = if active > 0 {
                ((ot as f64 / active as f64) * 1000.0).round() / 10.0
            } else {
                0.0
            };
            AreaBreakdown {
                entity_id,
                entity_type: etype.to_string(),
                name,
                active_count: active,
                overtime_count: ot,
                potential_overtime_count: pot,
                cross_area_count: cross,
                overtime_pct,
            }
        })
        .collect();

    breakdowns.sort_by(|a, b| {
        b.overtime_count
            .cmp(&a.overtime_count)
            .then_with(|| b.potential_overtime_count.cmp(&a.potential_overtime_count))
            .then_with(|| b.active_count.cmp(&a.active_count))
            .then_with(|| a.name.cmp(&b.name))
    });

    let sync_status = db::get_sync_freshness(&state.pool).await.unwrap_or_default();

    (
        StatusCode::OK,
        Json(DashboardSummaryResponse {
            ok: true,
            kpi,
            breakdowns,
            sync_status,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, Default)]
pub struct WorkOrderListQuery {
    pub stage: Option<String>,
    pub wo_type: Option<String>,
    pub sla_status: Option<String>,
    pub potential_overtime: Option<bool>,
    pub site_priority: Option<String>,
    pub need_pg: Option<bool>,
    pub impacted: Option<bool>,
    pub suspended: Option<bool>,
    pub cross_rts: Option<bool>,
    pub rts_id: Option<i64>,
    pub fme_id: Option<i64>,
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

fn urgency_rank(wo: &WorkOrderDetail, now_utc: DateTime<Utc>) -> u8 {
    let sla = SlaDisplayState::compute(
        &wo.stage_code,
        wo.sla_status.as_deref(),
        wo.sla_target_at_utc.as_deref(),
        wo.date_deadline_utc.as_deref(),
        now_utc,
    );
    match sla {
        SlaDisplayState::OverTime { .. } => 0,
        SlaDisplayState::PotentialOverTime { .. } => 1,
        SlaDisplayState::Countdown { .. } => 2,
        SlaDisplayState::Normal => {
            if is_active_stage(&wo.stage_code) {
                3
            } else {
                4
            }
        }
    }
}

/// `GET /api/mobile/workorders` (PRD §4 & §5.4).
pub async fn list_workorders_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<WorkOrderListQuery>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let scope = match ControllerScope::resolve(&state.pool, &sess.profile).await {
        Ok(sc) => sc,
        Err(err) => {
            warn!(?err, "Failed resolving controller scope");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "scope_error",
                "Failed resolving organization scope.",
            );
        }
    };

    let all_wos = match db::load_all_wo_details(&state.pool).await {
        Ok(v) => v,
        Err(err) => {
            warn!(?err, "Failed loading wo_snapshots");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed querying Work Order snapshots.",
            );
        }
    };

    let now_utc = Utc::now();
    let search_q = q
        .q
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let stage_filter: Option<Vec<String>> = q
        .stage
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.eq_ignore_ascii_case("active") {
                ACTIVE_STAGES.iter().map(|st| st.to_string()).collect()
            } else {
                s.split(',')
                    .map(|p| p.trim().to_ascii_lowercase())
                    .filter(|p| !p.is_empty())
                    .collect()
            }
        });

    let mut matched: Vec<&WorkOrderDetail> = all_wos
        .iter()
        .filter(|wo| {
            if !scope.can_view(wo) {
                return false;
            }
            if let Some(ref stages) = stage_filter {
                if !stages.contains(&wo.stage_code.trim().to_ascii_lowercase()) {
                    return false;
                }
            }
            if let Some(ref wt) = q.wo_type {
                let wt = wt.trim();
                if !wt.is_empty() && !wo.wo_type.eq_ignore_ascii_case(wt) {
                    return false;
                }
            }
            let sla_state = SlaDisplayState::compute(
                &wo.stage_code,
                wo.sla_status.as_deref(),
                wo.sla_target_at_utc.as_deref(),
                wo.date_deadline_utc.as_deref(),
                now_utc,
            );
            if let Some(ref sf) = q.sla_status {
                let s = sf.trim().to_ascii_lowercase();
                if !s.is_empty() {
                    if s == "overtime" || s == "sla overtime" || s == "milestone_broken" {
                        if !matches!(sla_state, SlaDisplayState::OverTime { .. }) {
                            return false;
                        }
                    } else if s == "normal" {
                        if matches!(sla_state, SlaDisplayState::OverTime { .. }) {
                            return false;
                        }
                    } else if wo
                        .sla_status
                        .as_deref()
                        .map(|v| !v.eq_ignore_ascii_case(&s))
                        .unwrap_or(true)
                    {
                        return false;
                    }
                }
            }
            if q.potential_overtime == Some(true)
                && !matches!(sla_state, SlaDisplayState::PotentialOverTime { .. })
            {
                return false;
            }
            if let Some(ref prio) = q.site_priority {
                let prio = prio.trim();
                if !prio.is_empty() {
                    let matches_prio = wo
                        .site
                        .as_ref()
                        .and_then(|s| s.priority_code.as_deref())
                        .map(|p| p.eq_ignore_ascii_case(prio))
                        .unwrap_or(false);
                    if !matches_prio {
                        return false;
                    }
                }
            }
            if q.need_pg == Some(true)
                && !wo.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false)
            {
                return false;
            }
            if q.impacted == Some(true)
                && !wo.cm.as_ref().map(|c| c.impacted_service).unwrap_or(false)
            {
                return false;
            }
            if q.suspended == Some(true)
                && !wo
                    .suspend_state
                    .as_deref()
                    .map(|s| s.eq_ignore_ascii_case("suspended"))
                    .unwrap_or(false)
            {
                return false;
            }
            if q.cross_rts == Some(true) && !scope.is_cross_rts(wo) {
                return false;
            }
            if let Some(rts_id) = q.rts_id {
                let site_rts_match = wo
                    .site
                    .as_ref()
                    .and_then(|s| s.default_rts_emp_id)
                    == Some(rts_id);
                let fme_mgr_match = scope.fme_rts_id(wo) == Some(rts_id);
                if !site_rts_match && !fme_mgr_match {
                    return false;
                }
            }
            if let Some(fme_id) = q.fme_id {
                if !wo.assigned_fmes.iter().any(|f| f.id == fme_id) {
                    return false;
                }
            }
            if let Some(ref needle) = search_q {
                let hit = wo.ticket_no.to_ascii_lowercase().contains(needle)
                    || wo.name.to_ascii_lowercase().contains(needle)
                    || wo
                        .site
                        .as_ref()
                        .map(|s| {
                            s.site_code.to_ascii_lowercase().contains(needle)
                                || s.name.to_ascii_lowercase().contains(needle)
                                || s.region_name
                                    .as_deref()
                                    .map(|r| r.to_ascii_lowercase().contains(needle))
                                    .unwrap_or(false)
                        })
                        .unwrap_or(false)
                    || wo
                        .cm
                        .as_ref()
                        .and_then(|c| c.alarm_name.as_deref())
                        .map(|a| a.to_ascii_lowercase().contains(needle))
                        .unwrap_or(false)
                    || wo
                        .assigned_fmes
                        .iter()
                        .any(|f| f.name.to_ascii_lowercase().contains(needle));
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();

    matched.sort_by(|a, b| {
        urgency_rank(a, now_utc)
            .cmp(&urgency_rank(b, now_utc))
            .then_with(|| b.write_date_utc.cmp(&a.write_date_utc))
            .then_with(|| b.id.cmp(&a.id))
    });

    let total = matched.len() as i64;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let offset = q.offset.unwrap_or(0).max(0);

    let items: Vec<WorkOrderCard> = matched
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|wo| to_workorder_card(&scope, wo))
        .collect();
    let has_more = offset + (items.len() as i64) < total;

    (
        StatusCode::OK,
        Json(WorkOrderListResponse {
            ok: true,
            total,
            limit,
            offset,
            has_more,
            items,
        }),
    )
        .into_response()
}

/// `GET /api/mobile/workorders/{id}` (PRD §4 & §5.5 — Pure Read-Only & Text-Only, role-isolated).
pub async fn workorder_detail_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let scope = match ControllerScope::resolve(&state.pool, &sess.profile).await {
        Ok(sc) => sc,
        Err(err) => {
            warn!(?err, "Failed resolving controller scope");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "scope_error",
                "Failed resolving organization scope.",
            );
        }
    };

    let detail = match db::load_wo_detail_by_id(&state.pool, task_id).await {
        Ok(Some(d)) => d,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("Work Order #{task_id} not found in local snapshot cache."),
            );
        }
        Err(err) => {
            warn!(?err, task_id, "Failed loading WO detail");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed loading Work Order detail.",
            );
        }
    };

    if !scope.can_view(&detail) {
        return api_error(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            "Work Order is outside your operational hierarchy scope.",
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "workorder": detail
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize, Default)]
pub struct NotificationsQuery {
    #[serde(default)]
    pub unread_only: bool,
    pub sync_batch_id: Option<String>,
    pub limit: Option<i64>,
}

/// `GET /api/mobile/notifications` (PRD §4 & §5.6).
pub async fn list_notifications_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<NotificationsQuery>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let uid = sess.profile.user_id;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let batch = q
        .sync_batch_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let items = match db::list_notifications_for_user(&state.pool, uid, q.unread_only, batch, limit)
        .await
    {
        Ok(v) => v,
        Err(err) => {
            warn!(?err, uid, "Failed listing notifications");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed loading notification inbox.",
            );
        }
    };

    let unread_count = db::count_unread_notifications(&state.pool, uid)
        .await
        .unwrap_or(0);

    (
        StatusCode::OK,
        Json(NotificationListResponse {
            ok: true,
            unread_count,
            items,
        }),
    )
        .into_response()
}

/// `POST /api/mobile/notifications/read` (PRD §4).
pub async fn mark_notifications_read_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MarkReadRequest>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let uid = sess.profile.user_id;
    let updated = match db::mark_notifications_read(&state.pool, uid, &req.ids, req.all).await {
        Ok(n) => n,
        Err(err) => {
            warn!(?err, uid, "Failed marking notifications read");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed updating notification read status.",
            );
        }
    };

    let unread_count = db::count_unread_notifications(&state.pool, uid)
        .await
        .unwrap_or(0);

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "updated": updated,
            "unread_count": unread_count
        })),
    )
        .into_response()
}

/// `GET /api/mobile/preferences/notifications` (PRD §4 & §5.6).
pub async fn get_notif_prefs_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    match db::load_user_notif_prefs(&state.pool, sess.profile.user_id).await {
        Ok(prefs) => (StatusCode::OK, Json(json!({ "ok": true, "preferences": prefs }))).into_response(),
        Err(err) => {
            warn!(?err, "Failed loading notification prefs");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed loading notification preferences.",
            )
        }
    }
}

/// `PUT /api/mobile/preferences/notifications` (PRD §4 & §5.6).
pub async fn put_notif_prefs_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(prefs): Json<NotifFilterPrefs>,
) -> Response {
    let sess = match require_session(&state, &headers).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    match db::save_user_notif_prefs(&state.pool, sess.profile.user_id, &prefs).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "preferences": prefs }))).into_response(),
        Err(err) => {
            warn!(?err, "Failed saving notification prefs");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                "Failed saving notification preferences.",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::routing::{get, post};
    use axum::Router;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::Value;
    use shared::{
        AssignedFme, ChangeType, CmDetail, ControllerProfile, EmployeeProfile, EventSource,
        ProjectScope, SiteInfo, SyncFreshnessStatus, UserScope, WoTimestamps, WsServerMessage,
    };
    use tokio::sync::Mutex;
    use tokio_tungstenite::tungstenite::Message as TungMsg;

    use super::*;
    use crate::config::AppConfig;
    use crate::fanout;
    use crate::odoo_client::OdooClient;
    use crate::sync_engine::DetectedWoChange;
    use crate::ws_hub::{ws_stream_handler, WsHub};

    fn make_profile(user_id: i64, emp_id: i64, role: UserRole, name: &str) -> ControllerProfile {
        ControllerProfile {
            user_id,
            login: format!("{name}@ioh.local"),
            name: name.into(),
            email: None,
            share: false,
            account_type: "internal".into(),
            roles: vec![role],
            primary_role: Some(role),
            employee: Some(EmployeeProfile {
                id: emp_id,
                name: name.into(),
                x_external_code: None,
                work_email: None,
                job_name: Some(role.display_badge().into()),
                manager_id: None,
                manager_name: None,
                home_region_id: Some(3),
                home_region_code: Some("CJ".into()),
                home_region_name: Some("IOH Central Java".into()),
                home_office_id: None,
                home_office_name: None,
                direct_subordinate_count: 1,
            }),
            scope: UserScope {
                allowed_projects: vec![ProjectScope {
                    id: 3,
                    name: "IOH Central Java".into(),
                    code: Some("PRJ-IOH-CJ".into()),
                    level: Some("region".into()),
                    region_id: Some(3),
                    region_code: Some("CJ".into()),
                }],
                managed_regions: vec![],
            },
        }
    }

    fn make_wo(
        id: i64,
        ticket: &str,
        wo_type: &str,
        stage: &str,
        sla_status: &str,
        sla_target: Option<&str>,
        fme_id: i64,
        fme_mgr: i64,
        site_code: &str,
        site_prio: &str,
        default_rts: i64,
        impacted: bool,
        need_pg: bool,
    ) -> WorkOrderDetail {
        WorkOrderDetail {
            id,
            ticket_no: ticket.into(),
            source_uuid: None,
            name: format!("Alarm {ticket}"),
            description: None,
            wo_type: wo_type.into(),
            project_id: 3,
            project_name: Some("IOH Central Java".into()),
            project_code: Some("PRJ-IOH-CJ".into()),
            stage_code: stage.into(),
            current_phase: Some("dispatch".into()),
            suspend_state: None,
            sla_status: Some(sla_status.into()),
            sla_minutes: 240,
            sla_target_at_utc: sla_target.map(str::to_string),
            date_deadline_utc: None,
            schedule_type: None,
            eta_bucket: None,
            is_read: false,
            category_name: None,
            required_skill: None,
            handling_office_name: Some(format!("Office-{fme_mgr}")),
            assigned_fmes: vec![AssignedFme {
                id: fme_id,
                name: format!("FME-{fme_id}"),
                user_id: Some(fme_id + 100),
                login: None,
                x_external_code: None,
                home_office: Some(format!("Office-{fme_mgr}")),
                manager_id: Some(fme_mgr),
            }],
            site: Some(SiteInfo {
                id: id + 500,
                site_code: site_code.into(),
                name: format!("SITE_{site_code}"),
                province_code: Some("JT".into()),
                province_name: Some("Jawa Tengah".into()),
                region_code: Some("CJ".into()),
                region_name: Some("IOH Central Java".into()),
                priority_code: Some(site_prio.into()),
                latitude: Some(-7.0),
                longitude: Some(110.0),
                hub_type: None,
                power_type: None,
                is_platinum: false,
                is_vip: false,
                is_sdp: false,
                home_office_name: Some(format!("Office-{default_rts}")),
                maintenance_center_name: None,
                default_rts_emp_id: Some(default_rts),
                default_rts_name: Some(format!("RTS-{default_rts}")),
                default_roh_emp_id: None,
                default_roh_name: None,
            }),
            timestamps: WoTimestamps::default(),
            cm: Some(CmDetail {
                alarm_name: Some("Mains Failure".into()),
                alarm_tag: None,
                ems_name: None,
                ems_vendor: None,
                network_type_name: None,
                fault_level: Some("Critical".into()),
                fault_type: None,
                parent_ticket_no: None,
                associate_ticket_no: None,
                source_ticket_no: None,
                tt_type: None,
                create_mode: None,
                root_cause_name: None,
                sub_root_cause_name: None,
                power_status: None,
                battery_backup: None,
                action_taken: None,
                update_description: None,
                impacted_service: impacted,
                need_backup_pg: need_pg,
                has_dependency_site: false,
                fault_first_occur_at_utc: None,
                fault_recovered_at_utc: None,
            }),
            plm: None,
            score: None,
            events: vec![],
            attachment_count: 1,
            write_date_utc: "2026-12-20T09:00:00Z".into(),
        }
    }

    #[tokio::test]
    async fn test_role_isolation_rest_api_and_websocket_push() {
        let pool = db::init_pool(":memory:").await.unwrap();

        // Org tree:
        // PM(1,u=101) -> ROH_A(10,u=110) -> RTS_A(20,u=120) -> FME_A(55,u=155)
        //             \-> ROH_B(11,u=111) -> RTS_B(21,u=121) -> FME_B(56,u=156)
        for (eid, uid, name, role, parent) in [
            (1, Some(101), "PM Utama", "PM", None),
            (10, Some(110), "ROH Utara", "ROH", Some(1)),
            (20, Some(120), "RTS Batang", "RTS", Some(10)),
            (55, Some(155), "FME Ahmad", "FME", Some(20)),
            (11, Some(111), "ROH Selatan", "ROH", Some(1)),
            (21, Some(121), "RTS Wonosobo", "RTS", Some(11)),
            (56, Some(156), "FME Budi", "FME", Some(21)),
        ] {
            db::upsert_org_employee(&pool, eid, uid, name, None, role, parent, Some(3))
                .await
                .unwrap();
        }

        // Seed 3 WOs:
        // #1: Pure RTS_A (FME_A on Site_A, SLA OverTime, CRITICAL, Impacted, Need PG)
        let wo1 = make_wo(1, "CM-A-001", "CM", "inprocess", "SLA OverTime", Some("2026-12-20T05:00:00Z"), 55, 20, "14BTG01", "CRITICAL", 20, true, true);
        // #2: Pure RTS_B (FME_B on Site_B, PLM, normal, future SLA)
        let wo2 = make_wo(2, "PLM-B-002", "PLM", "dispatched", "normal", Some("2099-12-20T12:00:00Z"), 56, 21, "14WNO02", "B", 21, false, false);
        // #3: Cross-RTS Backup! FME_A (under RTS_A) works on Site_B (default_rts = RTS_B), past SLA -> PotentialOverTime
        let wo3 = make_wo(3, "CM-CROSS-003", "CM", "inprocess", "normal", Some("2020-01-01T00:00:00Z"), 55, 20, "14WNO03", "CRITICAL", 21, true, false);

        for wo in [&wo1, &wo2, &wo3] {
            db::upsert_wo_snapshot(&pool, wo, true).await.unwrap();
        }

        // Create sessions for RTS_A(u=120), RTS_B(u=121), ROH_A(u=110), PM(u=101)
        db::save_session(&pool, "tok_rtsa", &make_profile(120, 20, UserRole::Rts, "RTS Batang"), "o1", None).await.unwrap();
        db::save_session(&pool, "tok_rtsb", &make_profile(121, 21, UserRole::Rts, "RTS Wonosobo"), "o2", None).await.unwrap();
        db::save_session(&pool, "tok_roha", &make_profile(110, 10, UserRole::Roh, "ROH Utara"), "o3", None).await.unwrap();
        db::save_session(&pool, "tok_pm", &make_profile(101, 1, UserRole::Pm, "PM Utama"), "o4", None).await.unwrap();

        let cfg = Arc::new(AppConfig {
            server_bind: "127.0.0.1:0".into(),
            sqlite_path: ":memory:".into(),
            odoo_base_url: "http://127.0.0.1:1".into(),
            odoo_service_api_key: Some("k".into()),
            odoo_service_login: None,
            odoo_service_password: None,
            odoo_project_code: "PRJ-IOH-CJ".into(),
            internal_sync_secret: "s".into(),
            odoo_webhook_secret: "s".into(),
            fallback_poll_interval_sec: 300,
            sla_watchdog_interval_sec: 60,
            prune_interval_sec: 21600,
            retention_days: 30,
            web_dist_dir: "./web_dist".into(),
        });
        let ws_hub = WsHub::new();
        let state = AppState {
            config: cfg.clone(),
            pool: pool.clone(),
            odoo: OdooClient::from_config(&cfg).unwrap(),
            sync_lock: Arc::new(Mutex::new(())),
            ws_hub: ws_hub.clone(),
        };

        let app = Router::new()
            .route("/api/mobile/sync/status", get(sync_status_handler))
            .route("/api/mobile/dashboard/summary", get(dashboard_summary_handler))
            .route("/api/mobile/workorders", get(list_workorders_handler))
            .route("/api/mobile/workorders/{id}", get(workorder_detail_handler))
            .route("/api/mobile/notifications", get(list_notifications_handler))
            .route("/api/mobile/notifications/read", post(mark_notifications_read_handler))
            .route(
                "/api/mobile/preferences/notifications",
                get(get_notif_prefs_handler).put(put_notif_prefs_handler),
            )
            .route("/ws/mobile/stream", get(ws_stream_handler))
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");
        let http = reqwest::Client::new();

        // 1. Role isolation on GET /api/mobile/workorders
        // RTS_A sees #1 (own) + #3 (own FME backing up RTS_B), NOT #2
        let rtsa_list: WorkOrderListResponse = http
            .get(format!("{base}/api/mobile/workorders"))
            .bearer_auth("tok_rtsa")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rtsa_ids: Vec<i64> = rtsa_list.items.iter().map(|i| i.task_id).collect();
        assert_eq!(rtsa_ids, vec![1, 3]);
        assert!(rtsa_list.items.iter().find(|i| i.task_id == 3).unwrap().is_cross_rts);

        // RTS_B sees #2 (own) + #3 (own site backed up by FME_A!), NOT #1
        let rtsb_list: WorkOrderListResponse = http
            .get(format!("{base}/api/mobile/workorders"))
            .bearer_auth("tok_rtsb")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rtsb_ids: Vec<i64> = rtsb_list.items.iter().map(|i| i.task_id).collect();
        assert_eq!(rtsb_ids, vec![3, 2]);

        // PM sees all 3 sorted by urgency: #1 (OverTime), #3 (PotentialOverTime), #2 (Countdown)
        let pm_list: WorkOrderListResponse = http
            .get(format!("{base}/api/mobile/workorders"))
            .bearer_auth("tok_pm")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let pm_ids: Vec<i64> = pm_list.items.iter().map(|i| i.task_id).collect();
        assert_eq!(pm_ids, vec![1, 3, 2]);

        // 2. Role isolation on GET /api/mobile/workorders/{id} -> 403 Forbidden outside scope!
        let rtsa_forbid = http
            .get(format!("{base}/api/mobile/workorders/2"))
            .bearer_auth("tok_rtsa")
            .send()
            .await
            .unwrap();
        assert_eq!(rtsa_forbid.status(), StatusCode::FORBIDDEN);

        let rtsb_ok_cross = http
            .get(format!("{base}/api/mobile/workorders/3"))
            .bearer_auth("tok_rtsb")
            .send()
            .await
            .unwrap();
        assert_eq!(rtsb_ok_cross.status(), StatusCode::OK);

        // 3. Filter chips test (cross_rts=true & potential_overtime=true)
        let cross_list: WorkOrderListResponse = http
            .get(format!("{base}/api/mobile/workorders?cross_rts=true&potential_overtime=true"))
            .bearer_auth("tok_pm")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cross_list.total, 1);
        assert_eq!(cross_list.items[0].task_id, 3);

        // 4. Dashboard summary KPIs & breakdown (RTS -> fme; PM -> rts)
        let rtsa_dash: DashboardSummaryResponse = http
            .get(format!("{base}/api/mobile/dashboard/summary"))
            .bearer_auth("tok_rtsa")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rtsa_dash.kpi.active_wo_count, 2);
        assert_eq!(rtsa_dash.kpi.sla_overtime_count, 1);
        assert_eq!(rtsa_dash.kpi.potential_overtime_count, 1);
        assert_eq!(rtsa_dash.breakdowns[0].entity_type, "fme");
        assert_eq!(rtsa_dash.breakdowns[0].cross_area_count, 1);

        let pm_dash: DashboardSummaryResponse = http
            .get(format!("{base}/api/mobile/dashboard/summary"))
            .bearer_auth("tok_pm")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pm_dash.kpi.active_wo_count, 3);
        assert_eq!(pm_dash.breakdowns.len(), 2);
        assert!(pm_dash.breakdowns.iter().all(|b| b.entity_type == "rts"));

        // 5. Preferences GET / PUT
        let new_prefs = NotifFilterPrefs {
            only_sla_overtime: true,
            only_critical_site: true,
            only_impacted_service: false,
            enable_proactive_sla_alert: true,
            muted_stages: vec!["completed".into()],
            wo_types: vec!["CM".into()],
        };
        let put_res = http
            .put(format!("{base}/api/mobile/preferences/notifications"))
            .bearer_auth("tok_rtsa")
            .json(&new_prefs)
            .send()
            .await
            .unwrap();
        assert_eq!(put_res.status(), StatusCode::OK);
        let get_prefs: Value = http
            .get(format!("{base}/api/mobile/preferences/notifications"))
            .bearer_auth("tok_rtsa")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(get_prefs["preferences"]["only_sla_overtime"], true);
        assert_eq!(get_prefs["preferences"]["wo_types"], json!(["CM"]));

        // 6. Sync status endpoint
        let sync_st: SyncFreshnessStatus = http
            .get(format!("{base}/api/mobile/sync/status"))
            .bearer_auth("tok_pm")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_st.last_sync_status, "pending");

        // 7. Real WebSocket connection + initial SyncStatusUpdate + Pong + Live Single Push + Inbox Read
        let ws_url = format!("ws://{addr}/ws/mobile/stream?token=tok_pm");
        let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();

        // First message MUST be SyncStatusUpdate
        let first_txt = match ws_stream.next().await.unwrap().unwrap() {
            TungMsg::Text(t) => t,
            other => panic!("Expected text frame, got {other:?}"),
        };
        let first_msg: WsServerMessage = serde_json::from_str(&first_txt).unwrap();
        assert!(matches!(first_msg, WsServerMessage::SyncStatusUpdate { .. }));

        // Ping -> Pong
        ws_stream.send(TungMsg::Text("ping".into())).await.unwrap();
        let pong_txt = match ws_stream.next().await.unwrap().unwrap() {
            TungMsg::Text(t) => t,
            other => panic!("Expected pong text, got {other:?}"),
        };
        let pong_msg: WsServerMessage = serde_json::from_str(&pong_txt).unwrap();
        assert!(matches!(pong_msg, WsServerMessage::Pong { .. }));

        // Trigger fanout for WO #1 -> push to WsHub -> PM receives real-time Single frame!
        let fanout_res = fanout::process_changes(
            &pool,
            &[DetectedWoChange {
                task_id: 1,
                ticket_no: "CM-A-001".into(),
                project_id: 3,
                wo_type: "CM".into(),
                site_code: Some("14BTG01".into()),
                site_priority: Some("CRITICAL".into()),
                stage_code: "inprocess".into(),
                default_rts_emp_id: Some(20),
                assigned_fme_ids: vec![55],
                impacted_service: true,
                need_backup_pg: true,
                sla_status: Some("SLA OverTime".into()),
                change_type: ChangeType::SlaBreach,
                summary_text: "14BTG01: SLA OverTime".into(),
                diffs: vec![],
            }],
            EventSource::Webhook,
            Some("wh-live-1"),
            false,
        )
        .await
        .unwrap();
        ws_hub.dispatch_fanout(&fanout_res).await;

        let push_txt = match ws_stream.next().await.unwrap().unwrap() {
            TungMsg::Text(t) => t,
            other => panic!("Expected push text, got {other:?}"),
        };
        let push_msg: WsServerMessage = serde_json::from_str(&push_txt).unwrap();
        match push_msg {
            WsServerMessage::Single { notification } => {
                assert_eq!(notification.ticket_no, "CM-A-001");
                assert_eq!(notification.change_type, ChangeType::SlaBreach);
            }
            other => panic!("Expected Single push, got {other:?}"),
        }

        // Verify GET /api/mobile/notifications & POST /api/mobile/notifications/read
        let inbox: NotificationListResponse = http
            .get(format!("{base}/api/mobile/notifications?unread_only=true"))
            .bearer_auth("tok_pm")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(inbox.unread_count, 1);
        assert_eq!(inbox.items.len(), 1);

        let mark_res: Value = http
            .post(format!("{base}/api/mobile/notifications/read"))
            .bearer_auth("tok_pm")
            .json(&json!({ "all": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mark_res["updated"], 1);
        assert_eq!(mark_res["unread_count"], 0);
    }
}
