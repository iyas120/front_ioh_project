//! Shared domain models, DTOs, and SLA / timezone helpers for the
//! IOH Controller Monitoring & Real-Time Notification System (PRD v2.1).
//!
//! Used across `server` (Axum + SQLite) and `mobile` (Dioxus Web & Native Mobile).

pub mod auth;
pub mod dashboard;
pub mod notification;
pub mod workorder;

pub use auth::*;
pub use dashboard::*;
pub use notification::*;
pub use workorder::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sla_display_states_and_countdown() {
        let now = parse_utc_str("2026-12-20T05:00:00Z").unwrap();

        // Confirmed SLA OverTime from Odoo takes precedence
        let s1 = SlaDisplayState::compute(
            "inprocess",
            Some("SLA OverTime"),
            Some("2026-12-20T06:00:00Z"),
            None,
            now,
        );
        assert_eq!(s1, SlaDisplayState::OverTime { label: "SLA OverTime".into() });

        // Active WO past target_at_utc -> PotentialOverTime locally
        let s2 = SlaDisplayState::compute(
            "dispatched",
            Some("normal"),
            Some("2026-12-20T04:15:00Z"),
            None,
            now,
        );
        assert_eq!(s2, SlaDisplayState::PotentialOverTime { overdue_minutes: 45 });
        assert_eq!(s2.short_label(), "Potensi OverTime (+45m)");

        // Active WO still within window -> Countdown
        let s3 = SlaDisplayState::compute(
            "accepted",
            Some("normal"),
            Some("2026-12-20T06:24:00Z"),
            None,
            now,
        );
        assert_eq!(s3, SlaDisplayState::Countdown { remaining_minutes: 84 });
        assert_eq!(s3.short_label(), "Sisa 1j 24m");

        // Terminal stage (completed) -> Normal
        let s4 = SlaDisplayState::compute(
            "completed",
            Some("normal"),
            Some("2026-12-20T01:00:00Z"),
            None,
            now,
        );
        assert_eq!(s4, SlaDisplayState::Normal);
    }

    #[test]
    fn test_wib_formatting_and_battery_cleanup() {
        assert_eq!(
            format_utc_as_wib(Some("2026-12-20T04:25:05Z"), "%H:%M WIB"),
            "11:25 WIB"
        );
        assert_eq!(clean_battery_display(Some("xxx")), None);
        assert_eq!(clean_battery_display(Some("  ")), None);
        assert_eq!(clean_battery_display(Some("< 1H")), Some("< 1H"));
    }

    #[test]
    fn test_roles_and_ws_digest_roundtrip() {
        assert_eq!(UserRole::from_odoo_code("rts"), Some(UserRole::Rts));
        assert!(UserRole::Rts.is_controller());
        assert!(!UserRole::Fme.is_controller());

        let msg = WsServerMessage::BatchDigest {
            digest: BatchDigestPayload {
                sync_batch_id: "20261220-1125".into(),
                synced_at_utc: "2026-12-20T04:25:12Z".into(),
                total_changed: 19,
                breakdown: DigestBreakdown {
                    new_wo: 10,
                    stage_changed: 7,
                    sla_breach: 2,
                    ..Default::default()
                },
                summary_text: "Update 11:25 WIB: 10 WO baru, 7 berubah status, 2 SLA OverTime".into(),
                sample_tickets: vec!["CM-20261220-0001".into()],
            },
        };
        let raw = serde_json::to_string(&msg).unwrap();
        assert!(raw.contains(r#""type":"batch_digest""#));
        let back: WsServerMessage = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, msg);
    }
}
