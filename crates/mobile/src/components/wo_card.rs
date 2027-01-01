use dioxus::prelude::*;
use shared::WorkOrderCard;

use crate::components::sla_badge::SlaBadge;
use crate::state::AppContext;

fn stage_pill_style(stage_code: &str) -> (&'static str, &'static str) {
    match stage_code.trim().to_ascii_lowercase().as_str() {
        "dispatched" => ("bg-sky-50 text-sky-700 border-sky-200", "Dispatched"),
        "accepted" => ("bg-indigo-50 text-indigo-700 border-indigo-200", "Accepted"),
        "inprocess" => ("bg-amber-50 text-amber-800 border-amber-200", "In Process"),
        "completed" => ("bg-emerald-50 text-emerald-700 border-emerald-200", "Completed"),
        "closed" => ("bg-slate-100 text-slate-600 border-slate-200", "Closed"),
        "canceled" => ("bg-red-50 text-red-700 border-red-200", "Canceled"),
        _ => ("bg-slate-100 text-slate-700 border-slate-200", "Other"),
    }
}

fn priority_pill_style(prio: &str) -> &'static str {
    match prio.trim().to_ascii_uppercase().as_str() {
        "CRITICAL" => "bg-red-600 text-white",
        "A" | "HIGH" => "bg-amber-500 text-white",
        "B" | "MEDIUM" => "bg-slate-700 text-white",
        _ => "bg-slate-200 text-slate-700",
    }
}

/// Compact Read-Only Work Order card for narrow mobile viewports (`360px–430px`, max 7 indicators, PRD §5.4).
#[component]
pub fn WoCard(card: WorkOrderCard) -> Element {
    let ctx = use_context::<AppContext>();
    let task_id = card.task_id;

    let type_cls = if card.wo_type.eq_ignore_ascii_case("PLM") {
        "bg-violet-100 text-violet-800 border-violet-200"
    } else {
        "bg-blue-100 text-blue-800 border-blue-200"
    };

    let site_headline = match (&card.site_code, &card.site_name) {
        (Some(code), Some(name)) if !name.trim().is_empty() => format!("{code} · {name}"),
        (Some(code), _) => code.clone(),
        (_, Some(name)) if !name.trim().is_empty() => name.clone(),
        _ => card.ticket_no.clone(),
    };

    let region_text = card
        .region_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("—");

    let fme_label = card
        .primary_fme_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unassigned");

    let is_suspended = card
        .suspend_state
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("suspended"))
        .unwrap_or(false);

    let (stage_cls, stage_label) = stage_pill_style(&card.stage_code);

    rsx! {
        article {
            onclick: move |_| ctx.open_wo_detail(task_id),
            class: "cursor-pointer bg-white rounded-2xl border border-slate-200 p-3.5 shadow-xs hover:border-slate-400 active:scale-[0.995] transition-all space-y-2",

            // 1. Header: [CM/PLM] + [Site Priority] on left; Live Proactive SlaBadge on right
            div {
                class: "flex items-center justify-between gap-2",
                div {
                    class: "flex items-center gap-1.5 min-w-0",
                    span {
                        class: "px-2 py-0.5 rounded-md border text-[10px] font-bold tracking-wide {type_cls}",
                        "{card.wo_type}"
                    }
                    if let Some(ref prio) = card.site_priority {
                        if !prio.trim().is_empty() {
                            span {
                                class: "px-2 py-0.5 rounded-md text-[10px] font-bold tracking-wide {priority_pill_style(prio)}",
                                "{prio}"
                            }
                        }
                    }
                }
                SlaBadge {
                    stage_code: card.stage_code.clone(),
                    sla_status: card.sla_status.clone(),
                    sla_target_at_utc: card.sla_target_at_utc.clone(),
                    date_deadline_utc: card.date_deadline_utc.clone(),
                }
            }

            // 2. Site Headline & Ticket/Region subline
            div {
                class: "space-y-0.5",
                h3 {
                    class: "text-sm font-bold text-slate-900 truncate",
                    "{site_headline}"
                }
                p {
                    class: "text-[11px] text-slate-500 truncate",
                    "{card.ticket_no} · 📍 {region_text}"
                }
            }

            // 3. Display Title / Alarm fallback
            p {
                class: "text-xs text-slate-700 font-medium line-clamp-2 leading-snug",
                "{card.display_title}"
            }

            // 4. Footer: FME + Cross-area badge | Warning icons + Stage Pill
            div {
                class: "pt-2 border-t border-slate-100 flex items-center justify-between gap-2",
                div {
                    class: "flex items-center gap-1.5 min-w-0",
                    span {
                        class: "text-[11px] font-semibold text-slate-700 truncate",
                        "👤 {fme_label}"
                    }
                    if card.is_cross_rts {
                        span {
                            class: "shrink-0 px-1.5 py-0.5 rounded-md bg-indigo-50 text-indigo-700 border border-indigo-200 text-[9px] font-bold",
                            "Lintas RTS"
                        }
                    } else if card.is_cross_office {
                        span {
                            class: "shrink-0 px-1.5 py-0.5 rounded-md bg-sky-50 text-sky-700 border border-sky-200 text-[9px] font-bold",
                            "Lintas Office"
                        }
                    }
                }

                div {
                    class: "shrink-0 flex items-center gap-1",
                    if card.need_backup_pg {
                        span {
                            title: "Need Backup PG",
                            class: "px-1.5 py-0.5 rounded-md bg-indigo-50 text-indigo-700 text-[10px] font-bold",
                            "⚡PG"
                        }
                    }
                    if card.impacted_service {
                        span {
                            title: "Service Impacted",
                            class: "px-1.5 py-0.5 rounded-md bg-amber-50 text-amber-800 text-[10px] font-bold",
                            "📡"
                        }
                    }
                    if is_suspended {
                        span {
                            title: "Suspended",
                            class: "px-1.5 py-0.5 rounded-md bg-slate-200 text-slate-700 text-[10px] font-bold",
                            "⏸"
                        }
                    }
                    span {
                        class: "px-2 py-0.5 rounded-full border text-[10px] font-semibold {stage_cls}",
                        "{stage_label}"
                    }
                }
            }
        }
    }
}
