use chrono::Utc;
use dioxus::prelude::*;
use shared::{format_utc_as_wib, parse_utc_str, SyncFreshnessStatus};

/// Data Freshness Status Bar placed directly below `TopBar` (PRD §5.2).
/// - Normal (`< 90 min`): emerald bar showing last sync WIB, changed count, and next estimate
/// - Aging (`90..=120 min`): sky/blue info bar
/// - Stale (`> 120 min` or `is_stale`): amber warning bar
#[component]
pub fn FreshnessBar(status: SyncFreshnessStatus) -> Element {
    let ref_ts = status
        .last_teleows_pull_at_utc
        .as_deref()
        .or(status.last_server_sync_at_utc.as_deref());

    let Some(ts_str) = ref_ts else {
        return rsx! {
            div {
                class: "bg-slate-100 text-slate-600 border-b border-slate-200 text-xs px-3.5 py-1.5 flex items-center gap-1.5",
                span { class: "w-2 h-2 rounded-full bg-slate-400 shrink-0" }
                span { class: "truncate", "Menunggu siklus sync pertama dari Odoo 20..." }
            }
        };
    };

    let elapsed_mins = parse_utc_str(ts_str)
        .map(|dt| (Utc::now() - dt).num_minutes().max(0))
        .unwrap_or(0);
    let last_wib = format_utc_as_wib(Some(ts_str), "%H:%M WIB");
    let next_wib = status
        .next_expected_sync_utc
        .as_deref()
        .map(|s| format_utc_as_wib(Some(s), "%H:%M"))
        .unwrap_or_else(|| "—".to_string());

    let is_error = status.last_sync_status.eq_ignore_ascii_case("error");
    let is_stale = status.is_stale || elapsed_mins > 120;

    if is_error {
        rsx! {
            div {
                class: "bg-red-50 text-red-800 border-b border-red-200 text-xs px-3.5 py-1.5 flex items-center gap-1.5",
                span { class: "w-2 h-2 rounded-full bg-red-500 shrink-0" }
                span {
                    class: "truncate",
                    "Gangguan sync Odoo · Terakhir sukses {last_wib}"
                }
            }
        }
    } else if is_stale {
        rsx! {
            div {
                class: "bg-amber-50 text-amber-800 border-b border-amber-200 text-xs px-3.5 py-1.5 flex items-center gap-1.5",
                span { class: "w-2 h-2 rounded-full bg-amber-500 shrink-0" }
                span {
                    class: "truncate",
                    "Sync TeleOWS tertunda (> 2 jam) · Terakhir {last_wib}"
                }
            }
        }
    } else if elapsed_mins >= 90 {
        rsx! {
            div {
                class: "bg-sky-50 text-sky-800 border-b border-sky-200 text-xs px-3.5 py-1.5 flex items-center gap-1.5",
                span { class: "w-2 h-2 rounded-full bg-sky-500 shrink-0" }
                span {
                    class: "truncate",
                    "Sync TeleOWS: {last_wib} ({status.last_sync_changed_count} perubahan) · Menunggu batch berikutnya"
                }
            }
        }
    } else {
        rsx! {
            div {
                class: "bg-emerald-50 text-emerald-800 border-b border-emerald-200 text-xs px-3.5 py-1.5 flex items-center gap-1.5",
                span { class: "w-2 h-2 rounded-full bg-emerald-500 shrink-0" }
                span {
                    class: "truncate",
                    "Sync TeleOWS: {last_wib} ({status.last_sync_changed_count} perubahan) · Berikutnya ~{next_wib}"
                }
            }
        }
    }
}
