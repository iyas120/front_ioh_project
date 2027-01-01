use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Result;
use chrono::Utc;
use shared::{
    BatchDigestPayload, ChangeNotification, ChangeType, DigestBreakdown, EventSource,
    NotifFilterPrefs, WsServerMessage, format_utc_as_wib,
};
use sqlx::SqlitePool;
use tracing::debug;

use crate::db::{self, OrgEmployeeRow};
use crate::sync_engine::DetectedWoChange;

const MAX_ORG_HOPS: usize = 24;
const DIGEST_THRESHOLD: usize = 3;

/// Result of a fan-out run: rows persisted to `controller_notifications` plus
/// coalesced WebSocket messages grouped per `recipient_user_id` (consumed by WS Hub in Tahap 3.2).
#[derive(Debug, Default)]
pub struct FanoutResult {
    pub persisted_count: usize,
    pub ws_messages: HashMap<i64, Vec<WsServerMessage>>,
}

/// In-memory view of `org_employees` for fast all-ancestors traversal.
pub struct OrgTree {
    by_emp: HashMap<i64, OrgEmployeeRow>,
}

impl OrgTree {
    pub fn from_rows(rows: Vec<OrgEmployeeRow>) -> Self {
        let by_emp = rows.into_iter().map(|r| (r.employee_id, r)).collect();
        Self { by_emp }
    }

    /// Walk upward from `start_emp_id` (`FME -> RTS -> ROH -> RSM -> PM`) collecting every `user_id`,
    /// protected against accidental parent cycles.
    fn walk_ancestors(&self, start_emp_id: i64, out_users: &mut BTreeSet<i64>) {
        let mut current = Some(start_emp_id);
        let mut visited = HashSet::new();
        let mut hops = 0usize;

        while let Some(emp_id) = current {
            if hops >= MAX_ORG_HOPS || !visited.insert(emp_id) {
                break;
            }
            hops += 1;
            let Some(node) = self.by_emp.get(&emp_id) else {
                break;
            };
            if let Some(uid) = node.user_id {
                out_users.insert(uid);
            }
            current = node.parent_employee_id;
        }
    }

    /// Resolve all deduplicated `recipient_user_id`s for a WO change:
    /// 1. Every assigned FME + all ancestors (`FME -> RTS -> ROH -> RSM -> PM`)
    /// 2. Site `default_rts_emp_id` + all its ancestors (captures cross-RTS / cross-ROH backup!)
    /// 3. Dispatchers/NOC authorized for `change.project_id`
    pub fn resolve_recipients(
        &self,
        change: &DetectedWoChange,
        dispatcher_scopes: &HashMap<i64, Vec<i64>>,
    ) -> Vec<i64> {
        let mut recipients = BTreeSet::new();

        for &fme_emp_id in &change.assigned_fme_ids {
            self.walk_ancestors(fme_emp_id, &mut recipients);
        }

        if let Some(site_rts_id) = change.default_rts_emp_id {
            self.walk_ancestors(site_rts_id, &mut recipients);
        }

        // Dispatchers present in org_employees (respect session project scope if known)
        for node in self.by_emp.values() {
            if node.role.eq_ignore_ascii_case("DISPATCHER") {
                if let Some(uid) = node.user_id {
                    let allowed = match dispatcher_scopes.get(&uid) {
                        Some(projs) if !projs.is_empty() => projs.contains(&change.project_id),
                        _ => true,
                    };
                    if allowed {
                        recipients.insert(uid);
                    }
                }
            }
        }

        // Active Dispatcher/NOC sessions scoped to this project
        for (&uid, projs) in dispatcher_scopes {
            if projs.is_empty() || projs.contains(&change.project_id) {
                recipients.insert(uid);
            }
        }

        recipients.into_iter().collect()
    }
}

/// Evaluate per-controller `user_notif_prefs` against a single `DetectedWoChange` (PRD §3.1 & §5.6).
pub fn should_notify(prefs: &NotifFilterPrefs, change: &DetectedWoChange) -> bool {
    // 1. WO Type filter (e.g. ["CM", "PLM"] or ["CM"])
    if !prefs.wo_types.is_empty()
        && !prefs
            .wo_types
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&change.wo_type))
    {
        return false;
    }

    // 2. Muted stages
    if prefs
        .muted_stages
        .iter()
        .any(|s| s.eq_ignore_ascii_case(&change.stage_code))
    {
        return false;
    }

    // 3. Proactive local SLA alert toggle
    if change.change_type == ChangeType::SlaPotentialBreach && !prefs.enable_proactive_sla_alert {
        return false;
    }

    // 4. Only SLA OverTime filter
    if prefs.only_sla_overtime {
        let is_sla_event = matches!(
            change.change_type,
            ChangeType::SlaBreach | ChangeType::SlaPotentialBreach
        );
        let is_sla_breached_state = change
            .sla_status
            .as_deref()
            .map(|s| {
                let t = s.trim();
                t.eq_ignore_ascii_case("SLA OverTime")
                    || t.eq_ignore_ascii_case("milestone_broken")
            })
            .unwrap_or(false);
        if !is_sla_event && !is_sla_breached_state {
            return false;
        }
    }

    // 5. Only CRITICAL site filter
    if prefs.only_critical_site {
        let is_critical = change
            .site_priority
            .as_deref()
            .map(|p| p.trim().eq_ignore_ascii_case("CRITICAL"))
            .unwrap_or(false);
        if !is_critical {
            return false;
        }
    }

    // 6. Only Service Impacted filter
    if prefs.only_impacted_service && !change.impacted_service {
        return false;
    }

    true
}

/// Build a human-readable `BatchDigestPayload` in WIB (`UTC+7`) per PRD §3.4.
pub fn build_batch_digest(
    sync_batch_id: &str,
    synced_at_utc: &str,
    notifs: &[ChangeNotification],
) -> BatchDigestPayload {
    let mut breakdown = DigestBreakdown::default();
    let mut sample_tickets = Vec::new();
    let mut seen_tickets = HashSet::new();

    for n in notifs {
        match n.change_type {
            ChangeType::NewWo => breakdown.new_wo += 1,
            ChangeType::StageChanged => breakdown.stage_changed += 1,
            ChangeType::SlaBreach => breakdown.sla_breach += 1,
            ChangeType::SlaPotentialBreach => breakdown.sla_potential_breach += 1,
            ChangeType::FmeReassigned => breakdown.fme_reassigned += 1,
            ChangeType::Suspended => breakdown.suspended += 1,
            ChangeType::Canceled => breakdown.canceled += 1,
        }
        if sample_tickets.len() < 3 && seen_tickets.insert(n.ticket_no.clone()) {
            sample_tickets.push(n.ticket_no.clone());
        }
    }

    let mut parts = Vec::new();
    if breakdown.new_wo > 0 {
        parts.push(format!("{} WO baru", breakdown.new_wo));
    }
    if breakdown.stage_changed > 0 {
        parts.push(format!("{} berubah status", breakdown.stage_changed));
    }
    if breakdown.sla_breach > 0 {
        parts.push(format!("{} SLA OverTime", breakdown.sla_breach));
    }
    if breakdown.sla_potential_breach > 0 {
        parts.push(format!("{} Potensi OverTime", breakdown.sla_potential_breach));
    }
    if breakdown.fme_reassigned > 0 {
        parts.push(format!("{} FME dialihkan", breakdown.fme_reassigned));
    }
    if breakdown.suspended > 0 {
        parts.push(format!("{} disuspend", breakdown.suspended));
    }
    if breakdown.canceled > 0 {
        parts.push(format!("{} dibatalkan", breakdown.canceled));
    }

    let wib_hm = format_utc_as_wib(Some(synced_at_utc), "%H:%M WIB");

    let summary_text = format!("Update {wib_hm}: {}", parts.join(", "));

    BatchDigestPayload {
        sync_batch_id: sync_batch_id.to_string(),
        synced_at_utc: synced_at_utc.to_string(),
        total_changed: notifs.len(),
        breakdown,
        summary_text,
        sample_tickets,
    }
}

/// Fan out detected WO changes to all matching ancestors + site default RTS + Dispatchers,
/// filter by `user_notif_prefs`, persist rows into `controller_notifications`,
/// and coalesce per-recipient WebSocket messages (PRD §3.4):
/// - `is_daily_reconcile == true` -> `is_silent = 1` in Inbox, 0 WSS toast
/// - `<= 3` WOs & `<= 3` notifications -> `WsServerMessage::Single` per item
/// - `> 3` -> 1 `WsServerMessage::BatchDigest`
pub async fn process_changes(
    pool: &SqlitePool,
    changes: &[DetectedWoChange],
    event_source: EventSource,
    sync_batch_id: Option<&str>,
    is_daily_reconcile: bool,
) -> Result<FanoutResult> {
    if changes.is_empty() {
        return Ok(FanoutResult::default());
    }

    let org_rows = db::load_all_org_employees(pool).await?;
    let org_tree = OrgTree::from_rows(org_rows);
    let dispatcher_scopes = db::load_dispatcher_project_scopes(pool).await?;

    let now_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let effective_batch_id = sync_batch_id
        .map(str::to_string)
        .unwrap_or_else(|| Utc::now().format("%Y%m%d-%H%M%S").to_string());

    let mut prefs_cache: HashMap<i64, NotifFilterPrefs> = HashMap::new();
    let mut per_user_notifs: HashMap<i64, Vec<ChangeNotification>> = HashMap::new();
    let mut persisted_count = 0usize;

    for change in changes {
        let recipients = org_tree.resolve_recipients(change, &dispatcher_scopes);
        if recipients.is_empty() {
            continue;
        }
        let diff_json = serde_json::to_string(&change.diffs).unwrap_or_else(|_| "[]".into());

        for uid in recipients {
            let prefs = match prefs_cache.get(&uid) {
                Some(p) => p,
                None => {
                    let loaded = db::load_user_notif_prefs(pool, uid).await?;
                    prefs_cache.insert(uid, loaded);
                    prefs_cache.get(&uid).unwrap()
                }
            };

            if !should_notify(prefs, change) {
                continue;
            }

            let notif_id = db::insert_notification(
                pool,
                uid,
                sync_batch_id,
                change.task_id,
                &change.ticket_no,
                change.site_code.as_deref(),
                Some(&change.wo_type),
                event_source.as_str(),
                change.change_type.as_str(),
                is_daily_reconcile,
                &change.summary_text,
                &diff_json,
                &now_utc,
            )
            .await?;

            persisted_count += 1;
            per_user_notifs.entry(uid).or_default().push(ChangeNotification {
                id: notif_id,
                recipient_user_id: uid,
                sync_batch_id: sync_batch_id.map(str::to_string),
                task_id: change.task_id,
                ticket_no: change.ticket_no.clone(),
                site_code: change.site_code.clone(),
                wo_type: Some(change.wo_type.clone()),
                event_source,
                change_type: change.change_type,
                is_silent: is_daily_reconcile,
                summary_text: change.summary_text.clone(),
                diffs: change.diffs.clone(),
                is_read: false,
                created_at_utc: now_utc.clone(),
            });
        }
    }

    let mut ws_messages: HashMap<i64, Vec<WsServerMessage>> = HashMap::new();

    if !is_daily_reconcile {
        for (uid, notifs) in per_user_notifs {
            let unique_wos: HashSet<i64> = notifs.iter().map(|n| n.task_id).collect();
            if unique_wos.len() <= DIGEST_THRESHOLD && notifs.len() <= DIGEST_THRESHOLD {
                let msgs = notifs
                    .into_iter()
                    .map(|notification| WsServerMessage::Single { notification })
                    .collect();
                ws_messages.insert(uid, msgs);
            } else {
                let digest = build_batch_digest(&effective_batch_id, &now_utc, &notifs);
                ws_messages.insert(uid, vec![WsServerMessage::BatchDigest { digest }]);
            }
        }
    }

    debug!(
        event_source = event_source.as_str(),
        changes = changes.len(),
        persisted_count,
        ws_recipients = ws_messages.len(),
        is_daily_reconcile,
        "Fan-out completed"
    );

    Ok(FanoutResult {
        persisted_count,
        ws_messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::DiffField;

    fn make_change(
        task_id: i64,
        ticket_no: &str,
        wo_type: &str,
        stage_code: &str,
        change_type: ChangeType,
        site_priority: Option<&str>,
        impacted: bool,
        sla_status: Option<&str>,
        assigned_fmes: Vec<i64>,
        default_rts: Option<i64>,
        project_id: i64,
    ) -> DetectedWoChange {
        DetectedWoChange {
            task_id,
            ticket_no: ticket_no.into(),
            project_id,
            wo_type: wo_type.into(),
            site_code: Some(format!("14SITE{task_id:04}")),
            site_priority: site_priority.map(str::to_string),
            stage_code: stage_code.into(),
            default_rts_emp_id: default_rts,
            assigned_fme_ids: assigned_fmes,
            impacted_service: impacted,
            need_backup_pg: false,
            sla_status: sla_status.map(str::to_string),
            change_type,
            summary_text: format!("{ticket_no}: {}", change_type.as_str()),
            diffs: vec![DiffField {
                field: "stage_code".into(),
                old_value: None,
                new_value: Some(stage_code.into()),
            }],
        }
    }

    async fn seed_org_hierarchy(pool: &SqlitePool) {
        // PM(1,u=101) -> RSM(2,u=102) -> ROH_A(10,u=110) -> RTS_A(20,u=120) -> FME_A(55,u=155)
        //                            \-> ROH_B(11,u=111) -> RTS_B(21,u=121)
        // Dispatcher_CJ(80,u=180), Dispatcher_EJ(81,u=181)
        let rows = [
            (1, Some(101), "PM Utama", "PM", None),
            (2, Some(102), "RSM Jateng", "RSM", Some(1)),
            (10, Some(110), "ROH Utara", "ROH", Some(2)),
            (20, Some(120), "RTS Batang", "RTS", Some(10)),
            (55, Some(155), "FME Ahmad", "FME", Some(20)),
            (11, Some(111), "ROH Selatan", "ROH", Some(2)),
            (21, Some(121), "RTS Wonosobo", "RTS", Some(11)),
            (80, Some(180), "Dispatcher CJ", "DISPATCHER", None),
            (81, Some(181), "Dispatcher EJ", "DISPATCHER", None),
        ];
        for (eid, uid, name, role, parent) in rows {
            db::upsert_org_employee(pool, eid, uid, name, None, role, parent, Some(3))
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn test_all_ancestors_and_cross_rts_backup_plus_dispatcher() {
        let pool = db::init_pool(":memory:").await.unwrap();
        seed_org_hierarchy(&pool).await;

        let tree = OrgTree::from_rows(db::load_all_org_employees(&pool).await.unwrap());
        let mut dispatcher_scopes = HashMap::new();
        dispatcher_scopes.insert(180_i64, vec![3]); // CJ only
        dispatcher_scopes.insert(181_i64, vec![4]); // EJ only

        // FME_A(55, under RTS_A/ROH_A) backs up site whose default_rts is RTS_B(21, under ROH_B)
        let ch = make_change(
            1001,
            "CM-CROSS-01",
            "CM",
            "dispatched",
            ChangeType::NewWo,
            Some("CRITICAL"),
            true,
            Some("normal"),
            vec![55],
            Some(21),
            3,
        );

        let recipients = tree.resolve_recipients(&ch, &dispatcher_scopes);
        // Expected: PM(101), RSM(102), ROH_A(110), ROH_B(111), RTS_A(120), RTS_B(121), FME_A(155), Dispatcher_CJ(180)
        // Excluded: Dispatcher_EJ(181)
        assert_eq!(recipients, vec![101, 102, 110, 111, 120, 121, 155, 180]);
    }

    #[test]
    fn test_user_notif_prefs_filtering() {
        let normal_plm = make_change(
            1,
            "PLM-1",
            "PLM",
            "dispatched",
            ChangeType::NewWo,
            Some("B"),
            false,
            Some("normal"),
            vec![55],
            Some(20),
            3,
        );
        let critical_sla_cm = make_change(
            2,
            "CM-2",
            "CM",
            "inprocess",
            ChangeType::SlaBreach,
            Some("CRITICAL"),
            true,
            Some("SLA OverTime"),
            vec![55],
            Some(20),
            3,
        );
        let proactive_cm = make_change(
            3,
            "CM-3",
            "CM",
            "inprocess",
            ChangeType::SlaPotentialBreach,
            Some("A"),
            false,
            Some("normal"),
            vec![55],
            Some(20),
            3,
        );

        // Default prefs allow all
        let def = NotifFilterPrefs::default();
        assert!(should_notify(&def, &normal_plm));
        assert!(should_notify(&def, &critical_sla_cm));
        assert!(should_notify(&def, &proactive_cm));

        // Strict prefs: only SLA OverTime + CRITICAL + Impacted + CM only + no proactive alert
        let strict = NotifFilterPrefs {
            only_sla_overtime: true,
            only_critical_site: true,
            only_impacted_service: true,
            enable_proactive_sla_alert: false,
            muted_stages: vec!["completed".into()],
            wo_types: vec!["CM".into()],
        };
        assert!(!should_notify(&strict, &normal_plm));
        assert!(!should_notify(&strict, &proactive_cm));
        assert!(should_notify(&strict, &critical_sla_cm));

        // Muted stage blocks matching stage
        let muted = NotifFilterPrefs {
            muted_stages: vec!["inprocess".into()],
            ..Default::default()
        };
        assert!(!should_notify(&muted, &critical_sla_cm));
    }

    #[tokio::test]
    async fn test_batch_coalescing_single_digest_and_daily_silent() {
        let pool = db::init_pool(":memory:").await.unwrap();
        seed_org_hierarchy(&pool).await;

        // Restrict RTS_A(u=120) to only_sla_overtime = true
        db::save_user_notif_prefs(
            &pool,
            120,
            &NotifFilterPrefs {
                only_sla_overtime: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // Case A: 2 WOs changed in hourly batch -> <= 3 -> WsServerMessage::Single per WO
        let two_changes = vec![
            make_change(
                10,
                "CM-0010",
                "CM",
                "dispatched",
                ChangeType::NewWo,
                Some("A"),
                false,
                Some("normal"),
                vec![55],
                Some(20),
                3,
            ),
            make_change(
                11,
                "CM-0011",
                "CM",
                "inprocess",
                ChangeType::SlaBreach,
                Some("CRITICAL"),
                true,
                Some("SLA OverTime"),
                vec![55],
                Some(20),
                3,
            ),
        ];
        let res_a = process_changes(
            &pool,
            &two_changes,
            EventSource::TriggerSync,
            Some("batch-A"),
            false,
        )
        .await
        .unwrap();

        // PM(101) gets 2 Single messages
        let pm_msgs_a = res_a.ws_messages.get(&101).unwrap();
        assert_eq!(pm_msgs_a.len(), 2);
        assert!(pm_msgs_a
            .iter()
            .all(|m| matches!(m, WsServerMessage::Single { .. })));

        // RTS_A(120) has only_sla_overtime=true -> gets ONLY 1 Single (CM-0011)
        let rts_msgs_a = res_a.ws_messages.get(&120).unwrap();
        assert_eq!(rts_msgs_a.len(), 1);
        match &rts_msgs_a[0] {
            WsServerMessage::Single { notification } => {
                assert_eq!(notification.ticket_no, "CM-0011");
                assert!(!notification.is_silent);
            }
            other => panic!("Expected Single, got {other:?}"),
        }

        // Case B: 8 WOs changed in hourly batch -> > 3 -> EXACTLY 1 BatchDigest for PM(101) + 8 rows in SQLite
        let mut eight_changes = Vec::new();
        for i in 1..=8_i64 {
            let ct = match i {
                1..=4 => ChangeType::NewWo,
                5..=6 => ChangeType::StageChanged,
                7 => ChangeType::SlaBreach,
                _ => ChangeType::FmeReassigned,
            };
            let sla = if ct == ChangeType::SlaBreach {
                Some("SLA OverTime")
            } else {
                Some("normal")
            };
            eight_changes.push(make_change(
                100 + i,
                &format!("CM-BATCH-{i:02}"),
                "CM",
                "inprocess",
                ct,
                Some("A"),
                false,
                sla,
                vec![55],
                Some(20),
                3,
            ));
        }

        let res_b = process_changes(
            &pool,
            &eight_changes,
            EventSource::TriggerSync,
            Some("batch-B"),
            false,
        )
        .await
        .unwrap();

        let pm_msgs_b = res_b.ws_messages.get(&101).unwrap();
        assert_eq!(pm_msgs_b.len(), 1);
        match &pm_msgs_b[0] {
            WsServerMessage::BatchDigest { digest } => {
                assert_eq!(digest.sync_batch_id, "batch-B");
                assert_eq!(digest.total_changed, 8);
                assert_eq!(digest.breakdown.new_wo, 4);
                assert_eq!(digest.breakdown.stage_changed, 2);
                assert_eq!(digest.breakdown.sla_breach, 1);
                assert_eq!(digest.breakdown.fme_reassigned, 1);
                assert_eq!(digest.sample_tickets.len(), 3);
                assert!(digest.summary_text.contains("WIB"));
                assert!(digest.summary_text.contains("4 WO baru"));
            }
            other => panic!("Expected BatchDigest, got {other:?}"),
        }

        // Verify all 8 individual rows exist in SQLite Inbox for PM(101)
        let (pm_batch_b_rows,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM controller_notifications WHERE recipient_user_id = 101 AND sync_batch_id = 'batch-B' AND is_silent = 0",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(pm_batch_b_rows, 8);

        // Case C: 5 WOs changed in daily reconcile -> 0 WSS toasts + 5 rows saved with is_silent = 1
        let res_c = process_changes(
            &pool,
            &eight_changes[..5],
            EventSource::DailyReconcile,
            Some("batch-DAILY"),
            true,
        )
        .await
        .unwrap();
        assert!(res_c.ws_messages.is_empty());

        let (pm_daily_rows,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM controller_notifications WHERE recipient_user_id = 101 AND sync_batch_id = 'batch-DAILY' AND is_silent = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(pm_daily_rows, 5);
    }
}
