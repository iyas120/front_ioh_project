use dioxus::prelude::*;

use crate::state::{ActiveToast, AppContext};

/// Floating 4-second real-time notification toast banner (PRD §3.4 & Fase 4).
/// - Tap `Single` -> opens `WoDetail` for that `task_id`
/// - Tap `BatchDigest` -> opens `NotifInbox` filtered to that `sync_batch_id`
#[component]
pub fn NotifToast() -> Element {
    let mut ctx = use_context::<AppContext>();
    let toast_opt = ctx.active_toast.read().clone();

    let Some(toast) = toast_opt else {
        return rsx! {};
    };

    let (border_cls, icon, title, subtitle, is_urgent) = match &toast {
        ActiveToast::Single {
            ticket_no,
            summary,
            is_urgent,
            ..
        } => {
            if *is_urgent {
                (
                    "bg-red-950 text-white border-red-700",
                    "🚨",
                    format!("Perhatian SLA · {ticket_no}"),
                    summary.clone(),
                    true,
                )
            } else {
                (
                    "bg-slate-900 text-white border-slate-700",
                    "🔔",
                    format!("Update WO · {ticket_no}"),
                    summary.clone(),
                    false,
                )
            }
        }
        ActiveToast::BatchDigest {
            total_changed,
            summary,
            has_breach,
            ..
        } => {
            if *has_breach {
                (
                    "bg-red-950 text-white border-red-700",
                    "📦",
                    format!("Batch Sync ({total_changed} perubahan · Ada SLA)"),
                    summary.clone(),
                    true,
                )
            } else {
                (
                    "bg-slate-900 text-white border-emerald-500/50",
                    "📦",
                    format!("Batch Sync ({total_changed} perubahan)"),
                    summary.clone(),
                    false,
                )
            }
        }
    };

    let toast_for_tap = toast.clone();
    let on_tap = move |_| {
        match &toast_for_tap {
            ActiveToast::Single { task_id, .. } => {
                ctx.open_wo_detail(*task_id);
            }
            ActiveToast::BatchDigest { sync_batch_id, .. } => {
                ctx.open_notifications_batch(sync_batch_id.clone());
            }
        }
        ctx.active_toast.set(None);
    };

    let on_dismiss = move |evt: MouseEvent| {
        evt.stop_propagation();
        ctx.active_toast.set(None);
    };

    let action_hint = if is_urgent {
        "Ketuk untuk cek segera →"
    } else {
        "Ketuk untuk lihat rincian →"
    };

    rsx! {
        div {
            class: "fixed top-16 left-1/2 -translate-x-1/2 w-[calc(100%-1.5rem)] max-w-[26rem] z-50",
            div {
                onclick: on_tap,
                class: "cursor-pointer rounded-2xl border shadow-2xl px-3.5 py-3 flex items-start gap-2.5 transition-all {border_cls}",
                span { class: "text-lg leading-none mt-0.5 shrink-0", "{icon}" }
                div {
                    class: "min-w-0 flex-1",
                    p { class: "text-xs font-bold leading-snug truncate", "{title}" }
                    p { class: "text-[11px] text-slate-200 leading-snug mt-0.5 line-clamp-2", "{subtitle}" }
                    p { class: "text-[10px] text-emerald-300 font-semibold mt-1", "{action_hint}" }
                }
                button {
                    r#type: "button",
                    onclick: on_dismiss,
                    class: "shrink-0 text-slate-400 hover:text-white text-xs px-1.5 py-0.5 rounded-lg",
                    "✕"
                }
            }
        }
    }
}
