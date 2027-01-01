use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{Duration, Utc};
use shared::{ChangeType, DiffField, WorkOrderDetail};
use sqlx::SqlitePool;
use tracing::{debug, info, warn};

use crate::db::{self, SnapshotBrief};
use crate::odoo_client::OdooClient;

const WO_PAGE_LIMIT: usize = 200;

/// Single detected Work Order change ready for All-Ancestors Fan-Out (Tahap 3.1).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DetectedWoChange {
    pub task_id: i64,
    pub ticket_no: String,
    pub project_id: i64,
    pub wo_type: String,
    pub site_code: Option<String>,
    pub site_priority: Option<String>,
    pub stage_code: String,
    pub default_rts_emp_id: Option<i64>,
    pub assigned_fme_ids: Vec<i64>,
    pub impacted_service: bool,
    pub need_backup_pg: bool,
    pub sla_status: Option<String>,
    pub change_type: ChangeType,
    pub summary_text: String,
    pub diffs: Vec<DiffField>,
}

#[derive(Debug, Clone)]
pub struct SyncRunReport {
    pub sync_batch_id: String,
    pub mode: String,
    pub is_initial_seed: bool,
    pub org_synced: usize,
    pub wo_scanned: usize,
    pub wo_upserted: usize,
    pub wo_unchanged: usize,
    pub changes: Vec<DetectedWoChange>,
}

/// Sync organization hierarchy (`PM -> RSM -> ROH -> RTS -> FME`) from Odoo `hr.employee`.
pub async fn sync_org_employees(pool: &SqlitePool, odoo: &OdooClient) -> Result<usize> {
    let emps = odoo.fetch_org_employees().await?;
    let count = emps.len();
    for emp in &emps {
        db::upsert_org_employee(
            pool,
            emp.employee_id,
            emp.user_id,
            &emp.name,
            emp.external_code.as_deref(),
            &emp.role,
            emp.parent_employee_id,
            emp.home_region_id,
        )
        .await?;
    }
    info!(count, "Synced org_employees tree from Odoo 20");
    Ok(count)
}

/// Pull incremental Work Order delta from Odoo (`updated_since`), detect snapshot diffs,
/// upsert `wo_snapshots`, and update `sync_state` freshness metadata.
pub async fn run_delta_sync(
    pool: &SqlitePool,
    odoo: &OdooClient,
    mode: &str,
    teleows_pulled_at_utc: Option<&str>,
    force_full: bool,
) -> Result<SyncRunReport> {
    let batch_id = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let is_initial_seed = db::count_wo_snapshots(pool).await.unwrap_or(0) == 0;

    if let Some(ts) = teleows_pulled_at_utc {
        db::set_sync_state_value(pool, "last_teleows_pull_at_utc", ts).await?;
    }

    // Sync org hierarchy if table is empty or full sync requested
    let mut org_synced = 0;
    if force_full || db::count_org_employees(pool).await.unwrap_or(0) == 0 {
        match sync_org_employees(pool, odoo).await {
            Ok(n) => org_synced = n,
            Err(err) => warn!(?err, "org_employees sync failed; continuing WO delta pull"),
        }
    }

    let cursor = if force_full {
        None
    } else {
        match db::get_sync_state_value(pool, "last_odoo_cursor_utc").await? {
            Some(c) if !c.trim().is_empty() => Some(c),
            _ => Some(
                (Utc::now() - Duration::days(30))
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
            ),
        }
    };

    let mut offset = 0usize;
    let mut wo_scanned = 0usize;
    let mut wo_upserted = 0usize;
    let mut wo_unchanged = 0usize;
    let mut changes: Vec<DetectedWoChange> = Vec::new();
    let mut latest_server_time: Option<String> = None;

    loop {
        let page = match odoo
            .fetch_workorders_page(cursor.as_deref(), WO_PAGE_LIMIT, offset)
            .await
        {
            Ok(p) => p,
            Err(err) => {
                let _ = db::set_sync_state_value(pool, "last_sync_status", "error").await;
                return Err(err.into());
            }
        };

        if page.server_time_utc.is_some() {
            latest_server_time = page.server_time_utc.clone();
        }
        let batch_len = page.items.len();
        if batch_len == 0 {
            break;
        }

        for item in &page.items {
            wo_scanned += 1;
            let old = db::load_wo_snapshot_brief(pool, item.id).await?;

            // Skip fetching detail when write_date is identical to cached snapshot
            if !force_full {
                if let (Some(prev), Some(remote_wd)) = (&old, &item.write_date_utc) {
                    if prev.odoo_write_date_utc == *remote_wd {
                        wo_unchanged += 1;
                        continue;
                    }
                }
            }

            let detail = match odoo.fetch_workorder_detail(item.id).await {
                Ok(d) => d,
                Err(err) => {
                    warn!(task_id = item.id, ?err, "Failed pulling WO detail; skipping row");
                    continue;
                }
            };

            let row_changes = detect_diff(old.as_ref(), &detail);
            let reset_proactive = should_reset_proactive_flag(old.as_ref(), &detail);
            db::upsert_wo_snapshot(pool, &detail, reset_proactive).await?;
            wo_upserted += 1;
            changes.extend(row_changes);
        }

        if !page.has_more || batch_len < WO_PAGE_LIMIT {
            break;
        }
        offset += batch_len;
    }

    let now_utc = latest_server_time
        .unwrap_or_else(|| Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string());
    db::set_sync_state_value(pool, "last_odoo_cursor_utc", &now_utc).await?;
    db::set_sync_state_value(pool, "last_server_sync_at_utc", &now_utc).await?;
    db::set_sync_state_value(pool, "last_sync_mode", mode).await?;
    db::set_sync_state_value(pool, "last_sync_changed_count", &changes.len().to_string()).await?;
    db::set_sync_state_value(pool, "last_sync_status", "ok").await?;

    debug!(
        batch_id = %batch_id,
        mode,
        wo_scanned,
        wo_upserted,
        wo_unchanged,
        changes = changes.len(),
        "Delta sync finished"
    );

    Ok(SyncRunReport {
        sync_batch_id: batch_id,
        mode: mode.to_string(),
        is_initial_seed,
        org_synced,
        wo_scanned,
        wo_upserted,
        wo_unchanged,
        changes,
    })
}

/// Pull a single Work Order detail immediately (used by `POST /webhooks/odoo/ioh`),
/// detect diff against cached snapshot, upsert SQLite, and update `sync_state`.
pub async fn sync_single_workorder(
    pool: &SqlitePool,
    odoo: &OdooClient,
    task_id: i64,
) -> Result<Vec<DetectedWoChange>> {
    let old = db::load_wo_snapshot_brief(pool, task_id).await?;
    let detail = odoo.fetch_workorder_detail(task_id).await?;
    let changes = detect_diff(old.as_ref(), &detail);
    let reset_proactive = should_reset_proactive_flag(old.as_ref(), &detail);
    db::upsert_wo_snapshot(pool, &detail, reset_proactive).await?;

    let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    db::set_sync_state_value(pool, "last_server_sync_at_utc", &now_utc).await?;
    db::set_sync_state_value(pool, "last_sync_mode", "webhook").await?;
    db::set_sync_state_value(pool, "last_sync_changed_count", &changes.len().to_string()).await?;
    db::set_sync_state_value(pool, "last_sync_status", "ok").await?;

    debug!(
        task_id,
        ticket_no = %detail.ticket_no,
        changes = changes.len(),
        "Single WO webhook sync finished"
    );
    Ok(changes)
}

/// Reset local `proactive_sla_alerted` if SLA target changed or WO moved to a terminal stage.
fn should_reset_proactive_flag(old: Option<&SnapshotBrief>, new: &WorkOrderDetail) -> bool {
    let Some(prev) = old else {
        return true;
    };
    prev.sla_target_at_utc != new.sla_target_at_utc
        || matches!(new.stage_code.as_str(), "completed" | "closed" | "canceled")
}

/// Pure snapshot diff engine comparing cached SQLite brief against fresh Odoo `WorkOrderDetail`.
/// Detects: `NewWo`, `Canceled`, `SlaBreach`, `Suspended`, `FmeReassigned`, `StageChanged`.
pub fn detect_diff(old: Option<&SnapshotBrief>, new: &WorkOrderDetail) -> Vec<DetectedWoChange> {
    let site_label = new
        .site
        .as_ref()
        .map(|s| s.site_code.clone())
        .unwrap_or_else(|| new.ticket_no.clone());
    let primary_fme = new
        .assigned_fmes
        .first()
        .map(|f| f.name.clone())
        .unwrap_or_else(|| "Unassigned".to_string());

    let make_change = |change_type: ChangeType, summary_text: String, diffs: Vec<DiffField>| {
        DetectedWoChange {
            task_id: new.id,
            ticket_no: new.ticket_no.clone(),
            project_id: new.project_id,
            wo_type: new.wo_type.clone(),
            site_code: new.site.as_ref().map(|s| s.site_code.clone()),
            site_priority: new.site.as_ref().and_then(|s| s.priority_code.clone()),
            stage_code: new.stage_code.clone(),
            default_rts_emp_id: new.site.as_ref().and_then(|s| s.default_rts_emp_id),
            assigned_fme_ids: new.assigned_fmes.iter().map(|f| f.id).collect(),
            impacted_service: new.cm.as_ref().map(|c| c.impacted_service).unwrap_or(false),
            need_backup_pg: new.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false),
            sla_status: new.sla_status.clone(),
            change_type,
            summary_text,
            diffs,
        }
    };

    // Case 1: Brand new WO not yet in local snapshot cache
    let Some(prev) = old else {
        let summary = format!(
            "{site_label} ({}): WO baru [{}] — FME: {primary_fme}",
            new.wo_type, new.stage_code
        );
        return vec![make_change(
            ChangeType::NewWo,
            summary,
            vec![DiffField {
                field: "stage_code".into(),
                old_value: None,
                new_value: Some(new.stage_code.clone()),
            }],
        )];
    };

    let mut out = Vec::new();

    // Case 2: Stage changed (Canceled gets dedicated change_type)
    if prev.stage_code != new.stage_code {
        let diff = DiffField {
            field: "stage_code".into(),
            old_value: Some(prev.stage_code.clone()),
            new_value: Some(new.stage_code.clone()),
        };
        if new.stage_code == "canceled" {
            out.push(make_change(
                ChangeType::Canceled,
                format!("{site_label}: {} -> canceled ({})", prev.stage_code, new.ticket_no),
                vec![diff],
            ));
        } else {
            out.push(make_change(
                ChangeType::StageChanged,
                format!(
                    "{site_label}: {} -> {} (FME: {primary_fme})",
                    prev.stage_code, new.stage_code
                ),
                vec![diff],
            ));
        }
    }

    // Case 3: SLA Breach transition (normal -> SLA OverTime / milestone_broken)
    let is_breach = |s: Option<&str>| {
        s.map(|v| {
            let t = v.trim();
            t.eq_ignore_ascii_case("SLA OverTime") || t.eq_ignore_ascii_case("milestone_broken")
        })
        .unwrap_or(false)
    };
    if !is_breach(prev.sla_status.as_deref()) && is_breach(new.sla_status.as_deref()) {
        let new_sla = new.sla_status.clone().unwrap_or_else(|| "SLA OverTime".into());
        out.push(make_change(
            ChangeType::SlaBreach,
            format!("{site_label}: {new_sla} (FME: {primary_fme})"),
            vec![DiffField {
                field: "sla_status".into(),
                old_value: prev.sla_status.clone(),
                new_value: Some(new_sla),
            }],
        ));
    }

    // Case 4: Suspended transition
    let was_susp = prev
        .suspend_state
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("suspended"))
        .unwrap_or(false);
    let now_susp = new
        .suspend_state
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("suspended"))
        .unwrap_or(false);
    if !was_susp && now_susp {
        out.push(make_change(
            ChangeType::Suspended,
            format!("{site_label}: WO disuspend (FME: {primary_fme})"),
            vec![DiffField {
                field: "suspend_state".into(),
                old_value: prev.suspend_state.clone(),
                new_value: new.suspend_state.clone(),
            }],
        ));
    }

    // Case 5: FME Reassigned
    let old_set: BTreeSet<i64> = prev.assigned_fme_ids.iter().copied().collect();
    let new_set: BTreeSet<i64> = new.assigned_fmes.iter().map(|f| f.id).collect();
    if old_set != new_set {
        out.push(make_change(
            ChangeType::FmeReassigned,
            format!("{site_label}: FME dialihkan ke {primary_fme}"),
            vec![DiffField {
                field: "assigned_fme_ids".into(),
                old_value: Some(format!("{:?}", old_set)),
                new_value: Some(format!("{:?}", new_set)),
            }],
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::{AssignedFme, CmDetail, SiteInfo, WoTimestamps};

    fn sample_wo(stage: &str, sla: &str, fme_id: i64, suspend: Option<&str>) -> WorkOrderDetail {
        WorkOrderDetail {
            id: 1001,
            ticket_no: "CM-20261220-0001".into(),
            source_uuid: Some("uuid-1".into()),
            name: "Mains Failure".into(),
            description: None,
            wo_type: "CM".into(),
            project_id: 3,
            project_name: Some("IOH Central Java".into()),
            project_code: Some("PRJ-IOH-CJ".into()),
            stage_code: stage.into(),
            current_phase: Some("dispatch".into()),
            suspend_state: suspend.map(str::to_string),
            sla_status: Some(sla.into()),
            sla_minutes: 240,
            sla_target_at_utc: Some("2026-12-20T06:00:00Z".into()),
            date_deadline_utc: None,
            schedule_type: Some("manual".into()),
            eta_bucket: None,
            is_read: true,
            category_name: None,
            required_skill: Some("CME".into()),
            handling_office_name: Some("Batang Barat".into()),
            assigned_fmes: vec![AssignedFme {
                id: fme_id,
                name: format!("FME #{fme_id}"),
                user_id: Some(fme_id + 100),
                login: None,
                x_external_code: None,
                home_office: Some("Batang Barat".into()),
                manager_id: Some(20),
            }],
            site: Some(SiteInfo {
                id: 50,
                site_code: "14WNO0026".into(),
                name: "WONOSOBO_SITE".into(),
                province_code: Some("JT".into()),
                province_name: Some("Jawa Tengah".into()),
                region_code: Some("IOH_CENTRAL_JAVA".into()),
                region_name: Some("IOH Central Java".into()),
                priority_code: Some("CRITICAL".into()),
                latitude: Some(-7.36),
                longitude: Some(109.90),
                hub_type: None,
                power_type: None,
                is_platinum: true,
                is_vip: false,
                is_sdp: false,
                home_office_name: Some("Batang Barat".into()),
                maintenance_center_name: Some("MC-BATANG".into()),
                default_rts_emp_id: Some(20),
                default_rts_name: Some("RTS Batang".into()),
                default_roh_emp_id: Some(10),
                default_roh_name: Some("ROH CJ".into()),
            }),
            timestamps: WoTimestamps::default(),
            cm: Some(CmDetail {
                alarm_name: Some("Mains Failure".into()),
                alarm_tag: Some("Power".into()),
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
                power_status: Some("PLN Issue".into()),
                battery_backup: Some("< 1H".into()),
                action_taken: None,
                update_description: None,
                impacted_service: true,
                need_backup_pg: true,
                has_dependency_site: false,
                fault_first_occur_at_utc: None,
                fault_recovered_at_utc: None,
            }),
            plm: None,
            score: None,
            events: vec![],
            attachment_count: 2,
            write_date_utc: "2026-12-20T05:00:00Z".into(),
        }
    }

    #[test]
    fn test_detect_all_six_change_types() {
        let wo_new = sample_wo("dispatched", "normal", 55, None);
        let c1 = detect_diff(None, &wo_new);
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].change_type, ChangeType::NewWo);
        assert!(c1[0].summary_text.contains("14WNO0026"));

        let prev = SnapshotBrief {
            stage_code: "dispatched".into(),
            sla_status: Some("normal".into()),
            sla_target_at_utc: Some("2026-12-20T06:00:00Z".into()),
            suspend_state: None,
            assigned_fme_ids: vec![55],
            odoo_write_date_utc: "2026-12-20T04:00:00Z".into(),
        };

        // Stage + SLA Breach + Suspended + FME Reassigned all detected simultaneously
        let wo_multi = sample_wo("inprocess", "SLA OverTime", 77, Some("suspended"));
        let c2 = detect_diff(Some(&prev), &wo_multi);
        let kinds: Vec<ChangeType> = c2.iter().map(|c| c.change_type).collect();
        assert_eq!(
            kinds,
            vec![
                ChangeType::StageChanged,
                ChangeType::SlaBreach,
                ChangeType::Suspended,
                ChangeType::FmeReassigned,
            ]
        );

        // Canceled transition gets ChangeType::Canceled
        let wo_cancel = sample_wo("canceled", "normal", 55, None);
        let c3 = detect_diff(Some(&prev), &wo_cancel);
        assert_eq!(c3.len(), 1);
        assert_eq!(c3[0].change_type, ChangeType::Canceled);

        // Identical snapshot -> 0 changes
        let c4 = detect_diff(Some(&prev), &wo_new);
        assert!(c4.is_empty());
    }

    #[tokio::test]
    async fn test_run_delta_sync_with_mock_odoo() {
        use std::sync::{Arc, Mutex};
        use axum::{Json, Router, extract::Path, routing::{get, post}};
        use serde_json::{Value, json};
        use crate::config::AppConfig;

        #[derive(Clone)]
        struct MockState {
            cm_stage: String,
            cm_sla: String,
            cm_write_date: String,
        }

        let mstate = Arc::new(Mutex::new(MockState {
            cm_stage: "dispatched".into(),
            cm_sla: "normal".into(),
            cm_write_date: "2026-12-20T05:00:00Z".into(),
        }));

        let s_list = mstate.clone();
        let s_det = mstate.clone();

        let app = Router::new()
            .route(
                "/json/2/hr.employee/search_read",
                post(|| async {
                    Json(json!([
                        {"id": 1, "name": "PM Utama", "user_id": [10, "PM"], "job_id": [1, "PM"], "parent_id": false, "x_external_code": "pm001", "x_home_region_id": [3, "CJ"]},
                        {"id": 20, "name": "RTS Batang", "user_id": [20, "RTS"], "job_id": [4, "RTS"], "parent_id": [1, "PM Utama"], "x_external_code": "rts01", "x_home_region_id": [3, "CJ"]},
                        {"id": 55, "name": "FME Ahmad", "user_id": [55, "FME"], "job_id": [5, "FME"], "parent_id": [20, "RTS Batang"], "x_external_code": false, "x_home_region_id": [3, "CJ"]}
                    ]))
                }),
            )
            .route(
                "/api/v1/ioh/workorders",
                get(move || {
                    let st = s_list.lock().unwrap().clone();
                    async move {
                        Json(json!({
                            "ok": true,
                            "meta": {"total": 2, "count": 2, "limit": 200, "offset": 0, "has_more": false, "server_time_utc": "2026-12-20T05:10:00Z"},
                            "items": [
                                {"id": 1001, "write_date": st.cm_write_date},
                                {"id": 1002, "write_date": "2026-12-20T05:00:00Z"}
                            ]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/ioh/workorders/{id}",
                get(move |Path(id): Path<i64>| {
                    let st = s_det.lock().unwrap().clone();
                    async move {
                        let wo: Value = if id == 1001 {
                            json!({
                                "ok": true,
                                "workorder": {
                                    "id": 1001, "ticket_no": "CM-20261220-0001", "name": "Mains Failure",
                                    "wo_type": {"id": 1, "code": "CM", "name": "CM"},
                                    "project": {"id": 3, "name": "IOH Central Java", "code": "PRJ-IOH-CJ"},
                                    "stage": {"id": 2, "code": st.cm_stage, "name": st.cm_stage},
                                    "sla_status": st.cm_sla, "sla_minutes": 240,
                                    "sla_target_at": "2026-12-20T08:00:00Z",
                                    "assigned_fmes": [{"id": 55, "name": "FME Ahmad", "user_id": 55, "manager_id": 20}],
                                    "site": {"id": 50, "site_code": "14WNO0026", "name": "WONOSOBO", "priority": {"id": 1, "code": "CRITICAL", "name": "Critical"}, "default_rts": {"id": 20, "name": "RTS Batang"}},
                                    "cm": {"alarm": {"id": 1, "name": "Mains Failure"}, "impacted_service": true, "need_backup_pg": true},
                                    "events": [{"id": 1, "event_type": "create", "event_time": "2026-12-20T04:00:00Z", "attachments": [{"id": 9}]}],
                                    "attachments": [{"id": 9}, {"id": 10}],
                                    "write_date": st.cm_write_date
                                }
                            })
                        } else {
                            json!({
                                "ok": true,
                                "workorder": {
                                    "id": 1002, "ticket_no": "PLM-20261220-0002", "name": "PM Checklist",
                                    "wo_type": {"id": 2, "code": "PLM", "name": "PLM"},
                                    "project": {"id": 3, "name": "IOH Central Java", "code": "PRJ-IOH-CJ"},
                                    "stage": {"id": 2, "code": "dispatched", "name": "dispatched"},
                                    "sla_status": "normal", "sla_minutes": 480,
                                    "assigned_fmes": [{"id": 55, "name": "FME Ahmad", "user_id": 55, "manager_id": 20}],
                                    "plm": {"template": {"id": 1, "name": "IOH_Quality_Assesment", "version": 3}, "is_checklist": true, "checklist_version": 3, "additional_data": "{\"clean\":true}"},
                                    "events": [], "attachments": [],
                                    "write_date": "2026-12-20T05:00:00Z"
                                }
                            })
                        };
                        Json(wo)
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let pool = db::init_pool(":memory:").await.unwrap();
        let cfg = AppConfig {
            server_bind: "127.0.0.1:0".into(),
            sqlite_path: ":memory:".into(),
            odoo_base_url: format!("http://{addr}"),
            odoo_service_api_key: Some("mock_api_key".into()),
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
        };
        let odoo = OdooClient::from_config(&cfg).unwrap();

        // Run 1: Initial delta sync (3 org employees + 2 new WOs)
        let r1 = run_delta_sync(&pool, &odoo, "hourly", Some("2026-12-20T05:09:00Z"), false)
            .await
            .unwrap();
        assert_eq!(r1.org_synced, 3);
        assert_eq!(r1.wo_upserted, 2);
        assert_eq!(r1.changes.len(), 2);
        assert_eq!(db::count_org_employees(&pool).await.unwrap(), 3);
        assert_eq!(db::count_wo_snapshots(&pool).await.unwrap(), 2);

        // Run 2: Same write_date -> skipped cleanly (0 upserted, 0 changes)
        let r2 = run_delta_sync(&pool, &odoo, "hourly", Some("2026-12-20T06:09:00Z"), false)
            .await
            .unwrap();
        assert_eq!(r2.wo_upserted, 0);
        assert_eq!(r2.wo_unchanged, 2);
        assert!(r2.changes.is_empty());

        // Run 3: CM WO changes stage & hits SLA OverTime
        {
            let mut guard = mstate.lock().unwrap();
            guard.cm_stage = "inprocess".into();
            guard.cm_sla = "SLA OverTime".into();
            guard.cm_write_date = "2026-12-20T07:00:00Z".into();
        }
        let r3 = run_delta_sync(&pool, &odoo, "hourly", Some("2026-12-20T07:09:00Z"), false)
            .await
            .unwrap();
        assert_eq!(r3.wo_upserted, 1);
        assert_eq!(r3.wo_unchanged, 1);
        let kinds: Vec<ChangeType> = r3.changes.iter().map(|c| c.change_type).collect();
        assert_eq!(kinds, vec![ChangeType::StageChanged, ChangeType::SlaBreach]);

        let freshness = db::get_sync_freshness(&pool).await.unwrap();
        assert_eq!(freshness.last_sync_status, "ok");
        assert_eq!(freshness.last_sync_changed_count, 2);
    }
}
