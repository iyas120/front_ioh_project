use dioxus::prelude::*;
use shared::WorkOrderCard;

use crate::api::{self, WoFilterParams};
use crate::components::wo_card::WoCard;
use crate::state::AppContext;

const PAGE_LIMIT: i64 = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuickChip {
    All,
    SlaOverTime,
    PotentialOverTime,
    Critical,
    NeedPg,
    Impacted,
    Suspended,
    Cm,
    Plm,
    CrossRts,
}

fn is_chip_active(chip: QuickChip, f: &WoFilterParams) -> bool {
    match chip {
        QuickChip::All => {
            f.sla_status.is_none()
                && !f.potential_overtime
                && f.site_priority.is_none()
                && !f.need_pg
                && !f.impacted
                && !f.suspended
                && f.wo_type.is_none()
                && !f.cross_rts
                && f.rts_id.is_none()
                && f.fme_id.is_none()
                && f.stage.is_none()
        }
        QuickChip::SlaOverTime => f
            .sla_status
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("overtime"))
            .unwrap_or(false),
        QuickChip::PotentialOverTime => f.potential_overtime,
        QuickChip::Critical => f
            .site_priority
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("CRITICAL"))
            .unwrap_or(false),
        QuickChip::NeedPg => f.need_pg,
        QuickChip::Impacted => f.impacted,
        QuickChip::Suspended => f.suspended,
        QuickChip::Cm => f
            .wo_type
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("CM"))
            .unwrap_or(false),
        QuickChip::Plm => f
            .wo_type
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("PLM"))
            .unwrap_or(false),
        QuickChip::CrossRts => f.cross_rts,
    }
}

fn toggle_chip(chip: QuickChip, mut f: WoFilterParams) -> WoFilterParams {
    f.offset = 0;
    f.limit = PAGE_LIMIT;
    match chip {
        QuickChip::All => WoFilterParams {
            q: f.q,
            limit: PAGE_LIMIT,
            ..Default::default()
        },
        QuickChip::SlaOverTime => {
            if is_chip_active(chip, &f) {
                f.sla_status = None;
            } else {
                f.sla_status = Some("overtime".to_string());
                f.potential_overtime = false;
                if f.stage.is_none() {
                    f.stage = Some("active".to_string());
                }
            }
            f
        }
        QuickChip::PotentialOverTime => {
            f.potential_overtime = !f.potential_overtime;
            if f.potential_overtime {
                f.sla_status = None;
                if f.stage.is_none() {
                    f.stage = Some("active".to_string());
                }
            }
            f
        }
        QuickChip::Critical => {
            if is_chip_active(chip, &f) {
                f.site_priority = None;
            } else {
                f.site_priority = Some("CRITICAL".to_string());
            }
            f
        }
        QuickChip::NeedPg => {
            f.need_pg = !f.need_pg;
            f
        }
        QuickChip::Impacted => {
            f.impacted = !f.impacted;
            f
        }
        QuickChip::Suspended => {
            f.suspended = !f.suspended;
            f
        }
        QuickChip::Cm => {
            if is_chip_active(chip, &f) {
                f.wo_type = None;
            } else {
                f.wo_type = Some("CM".to_string());
            }
            f
        }
        QuickChip::Plm => {
            if is_chip_active(chip, &f) {
                f.wo_type = None;
            } else {
                f.wo_type = Some("PLM".to_string());
            }
            f
        }
        QuickChip::CrossRts => {
            f.cross_rts = !f.cross_rts;
            f
        }
    }
}

/// Layar 2 — Daftar Work Order Read-Only (PRD §5.4).
/// Search + 10 Quick Filter Chips horizontal + WoCard (<=7 indikator) + Pagination Load More.
#[component]
pub fn WoList(token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let mut items = use_signal(Vec::<WorkOrderCard>::new);
    let mut total = use_signal(|| 0_i64);
    let mut has_more = use_signal(|| false);
    let mut loading = use_signal(|| true);
    let mut loading_more = use_signal(|| false);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut manual_reload = use_signal(|| 0_u64);
    let mut search_input = use_signal(|| ctx.wo_filter.read().q.clone());

    // Fetch first page whenever `ctx.wo_filter`, `ctx.data_revision`, or manual reload changes
    let token_for_fx = token.clone();
    use_effect(move || {
        let mut filter = ctx.wo_filter.read().clone();
        let _rev = *ctx.data_revision.read();
        let _reload = *manual_reload.read();
        filter.offset = 0;
        filter.limit = PAGE_LIMIT;

        let tok = token_for_fx.clone();
        loading.set(true);
        error_msg.set(None);

        spawn(async move {
            match api::fetch_workorders(&tok, &filter).await {
                Ok(resp) => {
                    total.set(resp.total);
                    has_more.set(resp.has_more);
                    items.set(resp.items);
                }
                Err(err) => {
                    error_msg.set(Some(err));
                }
            }
            loading.set(false);
        });
    });

    let on_search_submit = move |evt: FormEvent| {
        evt.prevent_default();
        let mut next = ctx.wo_filter.read().clone();
        next.q = search_input.read().trim().to_string();
        next.offset = 0;
        ctx.wo_filter.set(next);
    };

    let on_clear_search = move |_| {
        search_input.set(String::new());
        let mut next = ctx.wo_filter.read().clone();
        next.q.clear();
        next.offset = 0;
        ctx.wo_filter.set(next);
    };

    let token_for_more = token.clone();
    let on_load_more = move |_| {
        if *loading_more.read() || !*has_more.read() {
            return;
        }
        let mut filter = ctx.wo_filter.read().clone();
        filter.offset = items.read().len() as i64;
        filter.limit = PAGE_LIMIT;
        let tok = token_for_more.clone();

        loading_more.set(true);
        spawn(async move {
            match api::fetch_workorders(&tok, &filter).await {
                Ok(resp) => {
                    total.set(resp.total);
                    has_more.set(resp.has_more);
                    let mut existing = items.read().clone();
                    existing.extend(resp.items);
                    items.set(existing);
                }
                Err(err) => {
                    error_msg.set(Some(err));
                }
            }
            loading_more.set(false);
        });
    };

    let on_refresh = move |_| {
        let next = *manual_reload.read() + 1;
        manual_reload.set(next);
    };

    let current_filter = ctx.wo_filter.read().clone();
    let has_drilldown_scope = current_filter.rts_id.is_some()
        || current_filter.fme_id.is_some()
        || current_filter.stage.as_deref() == Some("active");

    let chips = [
        (QuickChip::All, "Semua"),
        (QuickChip::SlaOverTime, "🔴 SLA OverTime"),
        (QuickChip::PotentialOverTime, "⚠ Potensi OverTime"),
        (QuickChip::Critical, "🔥 CRITICAL"),
        (QuickChip::NeedPg, "⚡ Need PG"),
        (QuickChip::Impacted, "📡 Impacted"),
        (QuickChip::Suspended, "⏸ Suspended"),
        (QuickChip::Cm, "CM"),
        (QuickChip::Plm, "PLM"),
        (QuickChip::CrossRts, "🔀 Lintas RTS"),
    ];

    let list_items = items.read().clone();
    let total_count = *total.read();
    let can_load_more = *has_more.read();
    let is_loading = *loading.read();
    let is_loading_more = *loading_more.read();
    let err_opt = error_msg.read().clone();

    rsx! {
        div {
            class: "space-y-3",

            // Search bar
            form {
                onsubmit: on_search_submit,
                class: "flex items-center gap-2",
                div {
                    class: "relative flex-1",
                    input {
                        r#type: "search",
                        placeholder: "Cari site, tiket, alarm, FME...",
                        value: "{search_input}",
                        oninput: move |e| search_input.set(e.value()),
                        class: "w-full rounded-xl border border-slate-200 bg-white pl-3.5 pr-8 py-2 text-xs text-slate-900 placeholder:text-slate-400 focus:border-slate-900 focus:outline-none shadow-xs",
                    }
                    if !search_input.read().is_empty() {
                        button {
                            r#type: "button",
                            onclick: on_clear_search,
                            class: "absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-700 text-xs",
                            "✕"
                        }
                    }
                }
                button {
                    r#type: "submit",
                    class: "shrink-0 px-3.5 py-2 rounded-xl bg-slate-900 text-white text-xs font-semibold hover:bg-slate-800 shadow-xs",
                    "Cari"
                }
            }

            // 10 Quick Filter Chips horizontal (PRD §5.4)
            div {
                class: "flex items-center gap-1.5 overflow-x-auto pb-1 -mx-1 px-1",
                for (chip, label) in chips {
                    {
                        let active = is_chip_active(chip, &current_filter);
                        rsx! {
                            button {
                                key: "{label}",
                                r#type: "button",
                                onclick: move |_| {
                                    let updated = toggle_chip(chip, ctx.wo_filter.read().clone());
                                    ctx.wo_filter.set(updated);
                                },
                                class: if active {
                                    "shrink-0 px-3 py-1.5 rounded-full bg-slate-900 text-white text-[11px] font-bold shadow-xs transition-colors"
                                } else {
                                    "shrink-0 px-3 py-1.5 rounded-full bg-white text-slate-700 border border-slate-200 hover:border-slate-400 text-[11px] font-semibold transition-colors"
                                },
                                "{label}"
                            }
                        }
                    }
                }
            }

            // Active drill-down context banner (e.g. from DashboardHome RTS/FME/Active tap)
            if has_drilldown_scope {
                div {
                    class: "flex items-center justify-between gap-2 px-3 py-2 rounded-xl bg-slate-900/5 border border-slate-200 text-[11px]",
                    div {
                        class: "flex flex-wrap items-center gap-1.5 text-slate-700 font-medium",
                        if current_filter.stage.as_deref() == Some("active") {
                            span { class: "px-2 py-0.5 rounded-md bg-white border border-slate-200 font-semibold", "Status: Aktif" }
                        }
                        if let Some(rts_id) = current_filter.rts_id {
                            span { class: "px-2 py-0.5 rounded-md bg-white border border-slate-200 font-semibold", "RTS #{rts_id}" }
                        }
                        if let Some(fme_id) = current_filter.fme_id {
                            span { class: "px-2 py-0.5 rounded-md bg-white border border-slate-200 font-semibold", "FME #{fme_id}" }
                        }
                    }
                    button {
                        r#type: "button",
                        onclick: move |_| {
                            search_input.set(String::new());
                            ctx.wo_filter.set(WoFilterParams::default());
                        },
                        class: "shrink-0 text-[11px] font-bold text-slate-700 hover:text-red-700",
                        "Reset ✕"
                    }
                }
            }

            // Summary counter + Refresh
            div {
                class: "flex items-center justify-between text-[11px] text-slate-500 px-0.5",
                span {
                    "Menampilkan {list_items.len()} dari {total_count} Work Order"
                }
                button {
                    r#type: "button",
                    disabled: is_loading,
                    onclick: on_refresh,
                    class: "font-semibold text-slate-700 hover:text-slate-900 disabled:opacity-50",
                    if is_loading { "⏳ Memuat..." } else { "↻ Refresh" }
                }
            }

            if let Some(err) = err_opt {
                div {
                    class: "rounded-2xl bg-red-50 border border-red-200 p-4 space-y-2",
                    p { class: "text-xs font-semibold text-red-800", "Gagal memuat Daftar WO" }
                    p { class: "text-[11px] text-red-700", "{err}" }
                    button {
                        r#type: "button",
                        onclick: on_refresh,
                        class: "px-3 py-1.5 rounded-lg bg-red-600 text-white text-[11px] font-semibold",
                        "Coba Lagi"
                    }
                }
            }

            if is_loading && list_items.is_empty() {
                div {
                    class: "space-y-3 animate-pulse",
                    for idx in 0..4 {
                        div {
                            key: "{idx}",
                            class: "h-28 rounded-2xl bg-slate-200/80",
                        }
                    }
                }
            } else if list_items.is_empty() {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 p-8 text-center space-y-2",
                    div { class: "text-2xl", "🔍" }
                    p { class: "text-xs font-bold text-slate-800", "Tidak ada Work Order yang cocok" }
                    p { class: "text-[11px] text-slate-500", "Ubah kata kunci pencarian atau pilih filter lain." }
                }
            } else {
                div {
                    class: "space-y-2.5",
                    for card in list_items.iter() {
                        WoCard {
                            key: "{card.task_id}",
                            card: card.clone(),
                        }
                    }
                }

                if can_load_more {
                    button {
                        r#type: "button",
                        disabled: is_loading_more,
                        onclick: on_load_more,
                        class: "w-full py-2.5 rounded-xl bg-white border border-slate-300 text-xs font-bold text-slate-800 hover:bg-slate-100 disabled:opacity-60 shadow-xs transition-colors",
                        if is_loading_more {
                            "Memuat halaman berikutnya..."
                        } else {
                            "Muat Lebih Banyak (+50)"
                        }
                    }
                }
            }
        }
    }
}
