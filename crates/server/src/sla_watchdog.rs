use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use shared::{parse_utc_str, ChangeType, DiffField, EventSource};
use sqlx::SqlitePool;
use tracing::{error, info, warn};

use crate::fanout;
use crate::sync_engine::DetectedWoChange;
use crate::ws_hub::WsHub;

#[derive(sqlx::FromRow)]
struct WatchdogRow {
    task_id: i64,
    ticket_no: String,
    project_id: i64,
    wo_type: String,
    stage_code: String,
    sla_status: Option<String>,
    sla_target_at_utc: Option<String>,
    date_deadline_utc: Option<String>,
    site_code: Option<String>,
    site_priority: Option<String>,
    default_rts_emp_id: Option<i64>,
    assigned_fme_ids_json: String,
    need_backup_pg: i64,
    impacted_service: i64,
}

/// Proactive SLA Watchdog scan (PRD §3.5).
/// Finds active WOs (`dispatched`, `accepted`, `inprocess`) whose local `sla_status` is still
/// `normal` and `proactive_sla_alerted = 0`, yet `COALESCE(sla_target_at_utc, date_deadline_utc) < now_utc`.
/// Atomically marks `proactive_sla_alerted = 1` so each WO triggers at most ONCE until its SLA target changes.
pub async fn scan_proactive_sla(
    pool: &SqlitePool,
    now_utc: DateTime<Utc>,
) -> Result<Vec<DetectedWoChange>> {
    let candidates: Vec<WatchdogRow> = sqlx::query_as(
        r#"
        SELECT
            task_id, ticket_no, project_id, wo_type, stage_code,
            sla_status, sla_target_at_utc, date_deadline_utc,
            site_code, site_priority, default_rts_emp_id,
            assigned_fme_ids_json, need_backup_pg, impacted_service
        FROM wo_snapshots
        WHERE stage_code IN ('dispatched', 'accepted', 'inprocess')
          AND LOWER(COALESCE(sla_status, 'normal')) = 'normal'
          AND proactive_sla_alerted = 0
          AND COALESCE(sla_target_at_utc, date_deadline_utc) IS NOT NULL
        "#,
    )
    .fetch_all(pool)
    .await?;

    let mut alerts = Vec::new();

    for row in candidates {
        let target_raw = row
            .sla_target_at_utc
            .as_deref()
            .or(row.date_deadline_utc.as_deref());
        let Some(target_str) = target_raw else {
            continue;
        };
        let Some(target_dt) = parse_utc_str(target_str) else {
            continue;
        };
        if target_dt >= now_utc {
            continue;
        }

        // Atomic guard prevents duplicate alerts across concurrent ticks
        let updated = sqlx::query(
            "UPDATE wo_snapshots SET proactive_sla_alerted = 1 WHERE task_id = ? AND proactive_sla_alerted = 0",
        )
        .bind(row.task_id)
        .execute(pool)
        .await?;

        if updated.rows_affected() == 0 {
            continue;
        }

        let site_label = row
            .site_code
            .clone()
            .unwrap_or_else(|| row.ticket_no.clone());
        let assigned_fme_ids: Vec<i64> =
            serde_json::from_str(&row.assigned_fme_ids_json).unwrap_or_default();

        let summary_text = format!(
            "⚠ Potensi OverTime (menunggu sync TeleOWS): {site_label} melewati target SLA"
        );

        alerts.push(DetectedWoChange {
            task_id: row.task_id,
            ticket_no: row.ticket_no,
            project_id: row.project_id,
            wo_type: row.wo_type,
            site_code: row.site_code,
            site_priority: row.site_priority,
            stage_code: row.stage_code,
            default_rts_emp_id: row.default_rts_emp_id,
            assigned_fme_ids,
            impacted_service: row.impacted_service != 0,
            need_backup_pg: row.need_backup_pg != 0,
            sla_status: row.sla_status,
            change_type: ChangeType::SlaPotentialBreach,
            summary_text,
            diffs: vec![DiffField {
                field: "sla_target_at_utc".into(),
                old_value: Some(target_str.to_string()),
                new_value: Some("potential_overtime".into()),
            }],
        });
    }

    if !alerts.is_empty() {
        warn!(
            count = alerts.len(),
            "Proactive SLA Watchdog detected potential overtime WOs"
        );
    }

    Ok(alerts)
}

/// Spawn the background Proactive SLA Watchdog loop (default every 60 seconds, PRD §3.5).
pub fn spawn_sla_watchdog(pool: SqlitePool, ws_hub: WsHub, interval_sec: u64) {
    let interval = interval_sec.max(15);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(interval));
        info!(interval_sec = interval, "Proactive SLA Watchdog started");
        loop {
            ticker.tick().await;
            match scan_proactive_sla(&pool, Utc::now()).await {
                Ok(alerts) => {
                    if !alerts.is_empty() {
                        match fanout::process_changes(
                            &pool,
                            &alerts,
                            EventSource::SlaWatchdog,
                            None,
                            false,
                        )
                        .await
                        {
                            Ok(res) => {
                                ws_hub.dispatch_fanout(&res).await;
                                info!(
                                    alerts = alerts.len(),
                                    persisted_notifs = res.persisted_count,
                                    "SLA Watchdog fanned out proactive overtime notifications"
                                );
                            }
                            Err(err) => error!(?err, "SLA Watchdog fan-out failed"),
                        }
                    }
                }
                Err(err) => error!(?err, "Proactive SLA Watchdog scan failed"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use chrono::TimeZone;

    async fn insert_snapshot(
        pool: &SqlitePool,
        task_id: i64,
        ticket_no: &str,
        stage: &str,
        sla_status: &str,
        sla_target: Option<&str>,
        deadline: Option<&str>,
        site_code: &str,
    ) {
        sqlx::query(
            r#"
            INSERT INTO wo_snapshots (
                task_id, ticket_no, project_id, wo_type, stage_code,
                sla_status, sla_target_at_utc, date_deadline_utc, proactive_sla_alerted,
                site_code, site_priority, default_rts_emp_id, assigned_fme_ids_json,
                need_backup_pg, impacted_service, payload_json, odoo_write_date_utc, cached_at_utc
            ) VALUES (?, ?, 3, 'CM', ?, ?, ?, ?, 0, ?, 'CRITICAL', 20, '[55]', 1, 1, '{}', '2026-12-20T05:00:00Z', '2026-12-20T05:00:00Z')
            "#,
        )
        .bind(task_id)
        .bind(ticket_no)
        .bind(stage)
        .bind(sla_status)
        .bind(sla_target)
        .bind(deadline)
        .bind(site_code)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_sla_watchdog_triggers_once_and_respects_filters() {
        let pool = db::init_pool(":memory:").await.unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 10, 0, 0).unwrap();

        // 1. Overdue active normal WO (sla_target_at_utc in past) -> MUST trigger
        insert_snapshot(
            &pool,
            1,
            "CM-OVERDUE-1",
            "inprocess",
            "normal",
            Some("2026-12-20T09:30:00Z"),
            None,
            "14WNO0026",
        )
        .await;

        // 2. Overdue via fallback date_deadline_utc (space-separated Odoo format) -> MUST trigger
        insert_snapshot(
            &pool,
            2,
            "CM-OVERDUE-2",
            "dispatched",
            "normal",
            None,
            Some("2026-12-20 09:45:00"),
            "14BTG0009",
        )
        .await;

        // 3. Future SLA target -> must NOT trigger
        insert_snapshot(
            &pool,
            3,
            "CM-FUTURE-3",
            "accepted",
            "normal",
            Some("2026-12-20T11:00:00Z"),
            None,
            "14SMG0001",
        )
        .await;

        // 4. Already confirmed SLA OverTime -> must NOT trigger
        insert_snapshot(
            &pool,
            4,
            "CM-BREACHED-4",
            "inprocess",
            "SLA OverTime",
            Some("2026-12-20T08:00:00Z"),
            None,
            "14PKL0002",
        )
        .await;

        // 5. Completed WO -> must NOT trigger
        insert_snapshot(
            &pool,
            5,
            "CM-DONE-5",
            "completed",
            "normal",
            Some("2026-12-20T08:00:00Z"),
            None,
            "14KDL0003",
        )
        .await;

        // First scan: triggers exactly 2 alerts
        let alerts1 = scan_proactive_sla(&pool, now).await.unwrap();
        assert_eq!(alerts1.len(), 2);
        assert!(alerts1
            .iter()
            .all(|a| a.change_type == ChangeType::SlaPotentialBreach));
        assert!(alerts1
            .iter()
            .any(|a| a.task_id == 1 && a.summary_text.contains("14WNO0026")));
        assert!(alerts1
            .iter()
            .any(|a| a.task_id == 2 && a.summary_text.contains("14BTG0009")));

        // Second scan 1 minute later: MUST return 0 (no duplicate spam!)
        let alerts2 = scan_proactive_sla(&pool, now + chrono::Duration::minutes(1))
            .await
            .unwrap();
        assert!(alerts2.is_empty());

        // Advance time past WO #3's target (11:05) -> now only WO #3 triggers
        let later = Utc.with_ymd_and_hms(2026, 12, 20, 11, 5, 0).unwrap();
        let alerts3 = scan_proactive_sla(&pool, later).await.unwrap();
        assert_eq!(alerts3.len(), 1);
        assert_eq!(alerts3[0].task_id, 3);
    }
}
