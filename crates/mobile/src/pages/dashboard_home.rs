use dioxus::prelude::*;
use shared::{AreaBreakdown, ControllerProfile, DashboardSummaryResponse, UserRole};

use crate::api::{self, WoFilterParams};
use crate::state::AppContext;

/// Layar 1 — Dashboard Controller Read-Only (PRD §5.3).
/// Menampilkan KPI Grid 2x2 (WO Aktif, SLA OverTime + Potensi OverTime lokal,
/// Service Impacted, Need Backup PG), strip CRITICAL/Suspended, dan Hierarchy Breakdown
/// dengan tap drill-down langsung ke `WoList` terfilter.
#[component]
pub fn DashboardHome(profile: ControllerProfile, token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let mut summary = use_signal(|| Option::<DashboardSummaryResponse>::None);
    let mut loading = use_signal(|| true);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut manual_reload = use_signal(|| 0_u64);

    let token_for_fx = token.clone();
    use_effect(move || {
        // Re-fetch whenever WS pushes an update (`data_revision`) or user taps Refresh
        let _rev = *ctx.data_revision.read();
        let _manual = *manual_reload.read();
        let tok = token_for_fx.clone();

        loading.set(true);
        error_msg.set(None);

        spawn(async move {
            match api::fetch_dashboard_summary(&tok).await {
                Ok(resp) => {
                    ctx.sync_status.set(resp.sync_status.clone());
                    summary.set(Some(resp));
                }
                Err(err) => {
                    error_msg.set(Some(err));
                }
            }
            loading.set(false);
        });
    });

    let role = profile
        .primary_role
        .or_else(|| profile.roles.first().copied())
        .unwrap_or(UserRole::Rts);
    let breakdown_title = if role == UserRole::Rts {
        "Tim FME Bawahan"
    } else {
        "Breakdown per RTS / Area"
    };

    let is_loading = *loading.read();
    let err_opt = error_msg.read().clone();
    let data_opt = summary.read().clone();

    let on_refresh = move |_| {
        let next = *manual_reload.read() + 1;
        manual_reload.set(next);
    };

    rsx! {
        div {
            class: "space-y-4",

            // Section header + compact refresh button
            div {
                class: "flex items-center justify-between",
                div {
                    h2 { class: "text-sm font-bold text-slate-900", "Ringkasan Operasional" }
                    p { class: "text-[11px] text-slate-500", "Ketuk kartu KPI atau baris area untuk drill-down" }
                }
                button {
                    r#type: "button",
                    disabled: is_loading,
                    onclick: on_refresh,
                    class: "inline-flex items-center gap-1 px-2.5 py-1.5 rounded-xl bg-white border border-slate-200 text-[11px] font-semibold text-slate-700 hover:bg-slate-100 disabled:opacity-50 shadow-xs",
                    if is_loading { "⏳ Memuat..." } else { "↻ Refresh" }
                }
            }

            if let Some(err) = err_opt {
                div {
                    class: "rounded-2xl bg-red-50 border border-red-200 p-4 space-y-2",
                    p { class: "text-xs font-semibold text-red-800", "Gagal memuat Dashboard" }
                    p { class: "text-[11px] text-red-700", "{err}" }
                    button {
                        r#type: "button",
                        onclick: on_refresh,
                        class: "px-3 py-1.5 rounded-lg bg-red-600 text-white text-[11px] font-semibold",
                        "Coba Lagi"
                    }
                }
            }

            if let Some(data) = data_opt {
                // KPI Grid 2x2 (PRD §5.3)
                div {
                    class: "grid grid-cols-2 gap-3",

                    // 1. WO Aktif
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                ..Default::default()
                            });
                        },
                        class: "text-left bg-white rounded-2xl border border-slate-200 p-3.5 shadow-xs hover:border-slate-400 active:scale-[0.99] transition-all",
                        div {
                            class: "flex items-center justify-between",
                            span { class: "text-[11px] font-semibold text-slate-500", "WO Aktif" }
                            span { class: "text-base leading-none", "📋" }
                        }
                        p {
                            class: "text-2xl font-extrabold text-slate-900 mt-1.5 tabular-nums",
                            "{data.kpi.active_wo_count}"
                        }
                        p {
                            class: "text-[11px] text-slate-500 mt-1",
                            "CM: {data.kpi.cm_active_count} · PLM: {data.kpi.plm_active_count}"
                        }
                    }

                    // 2. SLA OverTime + sub-angka +N Potensi OverTime lokal
                    div {
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                sla_status: Some("overtime".to_string()),
                                ..Default::default()
                            });
                        },
                        class: "cursor-pointer text-left bg-red-50 text-red-700 rounded-2xl border border-red-200 p-3.5 shadow-xs hover:border-red-400 active:scale-[0.99] transition-all",
                        div {
                            class: "flex items-center justify-between",
                            span { class: "text-[11px] font-bold text-red-700", "SLA OverTime" }
                            span { class: "text-base leading-none", "🔴" }
                        }
                        p {
                            class: "text-2xl font-extrabold text-red-700 mt-1.5 tabular-nums",
                            "{data.kpi.sla_overtime_count}"
                        }
                        button {
                            r#type: "button",
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                ctx.open_wo_list_with_filter(WoFilterParams {
                                    stage: Some("active".to_string()),
                                    potential_overtime: true,
                                    ..Default::default()
                                });
                            },
                            class: if data.kpi.potential_overtime_count > 0 {
                                "mt-1 inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-orange-100 text-orange-800 border border-orange-300 text-[10px] font-bold"
                            } else {
                                "mt-1 inline-flex items-center gap-1 text-[10px] font-medium text-red-600/80"
                            },
                            "+{data.kpi.potential_overtime_count} Potensi OverTime"
                        }
                    }

                    // 3. Service Impacted
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                impacted: true,
                                ..Default::default()
                            });
                        },
                        class: "text-left bg-white rounded-2xl border border-slate-200 p-3.5 shadow-xs hover:border-amber-400 active:scale-[0.99] transition-all",
                        div {
                            class: "flex items-center justify-between",
                            span { class: "text-[11px] font-semibold text-slate-500", "Service Impacted" }
                            span { class: "text-base leading-none", "📡" }
                        }
                        p {
                            class: if data.kpi.service_impacted_count > 0 {
                                "text-2xl font-extrabold text-amber-700 mt-1.5 tabular-nums"
                            } else {
                                "text-2xl font-extrabold text-slate-900 mt-1.5 tabular-nums"
                            },
                            "{data.kpi.service_impacted_count}"
                        }
                        p { class: "text-[11px] text-slate-500 mt-1", "Gangguan layanan aktif" }
                    }

                    // 4. Need Backup PG
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                need_pg: true,
                                ..Default::default()
                            });
                        },
                        class: "text-left bg-white rounded-2xl border border-slate-200 p-3.5 shadow-xs hover:border-indigo-400 active:scale-[0.99] transition-all",
                        div {
                            class: "flex items-center justify-between",
                            span { class: "text-[11px] font-semibold text-slate-500", "Need Backup PG" }
                            span { class: "text-base leading-none", "⚡" }
                        }
                        p {
                            class: if data.kpi.need_backup_pg_count > 0 {
                                "text-2xl font-extrabold text-indigo-700 mt-1.5 tabular-nums"
                            } else {
                                "text-2xl font-extrabold text-slate-900 mt-1.5 tabular-nums"
                            },
                            "{data.kpi.need_backup_pg_count}"
                        }
                        p { class: "text-[11px] text-slate-500 mt-1", "Butuh genset portabel" }
                    }
                }

                // Secondary quick drill-down pills (Site CRITICAL & Suspended)
                div {
                    class: "grid grid-cols-2 gap-2.5",
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                site_priority: Some("CRITICAL".to_string()),
                                ..Default::default()
                            });
                        },
                        class: "flex items-center justify-between px-3 py-2 rounded-xl bg-white border border-slate-200 hover:border-red-300 text-xs",
                        span { class: "font-semibold text-slate-700", "🔥 Site CRITICAL" }
                        span { class: "font-bold text-red-700 tabular-nums", "{data.kpi.critical_site_count}" }
                    }
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            ctx.open_wo_list_with_filter(WoFilterParams {
                                stage: Some("active".to_string()),
                                suspended: true,
                                ..Default::default()
                            });
                        },
                        class: "flex items-center justify-between px-3 py-2 rounded-xl bg-white border border-slate-200 hover:border-amber-300 text-xs",
                        span { class: "font-semibold text-slate-700", "⏸ Suspended" }
                        span { class: "font-bold text-amber-700 tabular-nums", "{data.kpi.suspended_count}" }
                    }
                }

                // Hierarchy Breakdown Card (PRD §5.3)
                section {
                    class: "bg-white rounded-2xl border border-slate-200 shadow-xs overflow-hidden",
                    div {
                        class: "px-4 py-3 border-b border-slate-100 flex items-center justify-between",
                        h3 { class: "text-xs font-bold text-slate-900 uppercase tracking-wide", "{breakdown_title}" }
                        span {
                            class: "text-[11px] font-semibold text-slate-500",
                            "{data.breakdowns.len()} entitas"
                        }
                    }

                    if data.breakdowns.is_empty() {
                        div {
                            class: "px-4 py-6 text-center text-xs text-slate-500",
                            "Tidak ada WO aktif dalam cakupan wilayah Anda saat ini."
                        }
                    } else {
                        div {
                            class: "divide-y divide-slate-100",
                            for row in data.breakdowns.iter() {
                                BreakdownRow {
                                    key: "{row.entity_type}-{row.entity_id}",
                                    row: row.clone(),
                                }
                            }
                        }
                    }
                }
            } else if is_loading {
                // Clean mobile skeleton while initial load completes
                div {
                    class: "grid grid-cols-2 gap-3 animate-pulse",
                    for idx in 0..4 {
                        div {
                            key: "{idx}",
                            class: "h-24 rounded-2xl bg-slate-200/80",
                        }
                    }
                }
                div {
                    class: "h-44 rounded-2xl bg-slate-200/80 animate-pulse",
                }
            }
        }
    }
}

#[component]
fn BreakdownRow(row: AreaBreakdown) -> Element {
    let ctx = use_context::<AppContext>();
    let entity_id = row.entity_id;
    let entity_type = row.entity_type.clone();
    let pct_clamped = row.overtime_pct.clamp(0.0, 100.0);

    let bar_cls = if row.overtime_count == 0 && row.potential_overtime_count == 0 {
        "bg-emerald-500"
    } else if pct_clamped >= 25.0 {
        "bg-red-500"
    } else {
        "bg-amber-500"
    };

    let on_tap = move |_| {
        let mut filter = WoFilterParams {
            stage: Some("active".to_string()),
            ..Default::default()
        };
        if entity_id > 0 {
            if entity_type == "fme" {
                filter.fme_id = Some(entity_id);
            } else {
                filter.rts_id = Some(entity_id);
            }
        }
        ctx.open_wo_list_with_filter(filter);
    };

    rsx! {
        button {
            r#type: "button",
            onclick: on_tap,
            class: "w-full text-left px-4 py-3 hover:bg-slate-50 active:bg-slate-100 transition-colors space-y-2",
            div {
                class: "flex items-center justify-between gap-2",
                span { class: "text-xs font-bold text-slate-900 truncate", "{row.name}" }
                span {
                    class: "shrink-0 text-[11px] font-bold text-slate-700 bg-slate-100 px-2 py-0.5 rounded-full tabular-nums",
                    "{row.active_count} aktif"
                }
            }
            div {
                class: "flex flex-wrap items-center gap-1.5 text-[10px]",
                if row.overtime_count > 0 {
                    span {
                        class: "px-2 py-0.5 rounded-full bg-red-100 text-red-700 font-bold",
                        "🔴 {row.overtime_count} OverTime ({pct_clamped:.0}%)"
                    }
                } else {
                    span {
                        class: "px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-700 font-semibold",
                        "✓ 0 OverTime"
                    }
                }
                if row.potential_overtime_count > 0 {
                    span {
                        class: "px-2 py-0.5 rounded-full bg-orange-100 text-orange-800 font-bold",
                        "⚠ +{row.potential_overtime_count} Potensi"
                    }
                }
                if row.cross_area_count > 0 {
                    span {
                        class: "px-2 py-0.5 rounded-full bg-indigo-50 text-indigo-700 font-semibold",
                        "🔀 {row.cross_area_count} Lintas RTS"
                    }
                }
            }
            div {
                class: "w-full h-1.5 rounded-full bg-slate-100 overflow-hidden",
                div {
                    class: "h-full rounded-full transition-all {bar_cls}",
                    style: "width: {pct_clamped:.1}%",
                }
            }
        }
    }
}
