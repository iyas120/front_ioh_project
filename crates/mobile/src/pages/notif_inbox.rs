use dioxus::prelude::*;
use shared::{format_utc_as_wib, ChangeNotification, ChangeType, EventSource, MarkReadRequest};

use crate::api;
use crate::state::AppContext;

fn source_badge_style(src: EventSource) -> &'static str {
    match src {
        EventSource::Webhook => "bg-emerald-50 text-emerald-700 border-emerald-200",
        EventSource::SlaWatchdog => "bg-orange-50 text-orange-800 border-orange-200",
        EventSource::TriggerSync => "bg-sky-50 text-sky-700 border-sky-200",
        EventSource::DailyReconcile => "bg-slate-100 text-slate-600 border-slate-200",
        EventSource::FallbackPoll => "bg-indigo-50 text-indigo-700 border-indigo-200",
    }
}

fn change_badge(ct: ChangeType) -> (&'static str, &'static str) {
    match ct {
        ChangeType::SlaBreach => ("bg-red-100 text-red-700", "🔴 SLA OverTime"),
        ChangeType::SlaPotentialBreach => ("bg-orange-100 text-orange-800", "⚠ Potensi SLA"),
        ChangeType::NewWo => ("bg-blue-100 text-blue-800", "🆕 WO Baru"),
        ChangeType::StageChanged => ("bg-amber-100 text-amber-800", "🔄 Status"),
        ChangeType::FmeReassigned => ("bg-indigo-100 text-indigo-800", "👤 FME"),
        ChangeType::Suspended => ("bg-slate-200 text-slate-800", "⏸ Suspended"),
        ChangeType::Canceled => ("bg-rose-100 text-rose-800", "❌ Canceled"),
    }
}

/// Layar 4 — Notification Inbox (PRD §5.6).
/// Menampilkan riwayat perubahan WO 30 hari milik Controller login dengan badge sumber,
/// filter Unread Only & `sync_batch_id`, tombol Tandai Semua Dibaca, dan tap -> `WoDetail`.
#[component]
pub fn NotifInbox(token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let mut items = use_signal(Vec::<ChangeNotification>::new);
    let mut unread_only = use_signal(|| false);
    let mut loading = use_signal(|| true);
    let mut marking = use_signal(|| false);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut manual_reload = use_signal(|| 0_u64);

    let token_for_fx = token.clone();
    use_effect(move || {
        let only_unread = *unread_only.read();
        let batch_opt = ctx.notif_batch_filter.read().clone();
        let _rev = *ctx.data_revision.read();
        let _reload = *manual_reload.read();
        let tok = token_for_fx.clone();

        loading.set(true);
        error_msg.set(None);

        spawn(async move {
            match api::fetch_notifications(&tok, only_unread, batch_opt.as_deref(), 100).await {
                Ok(resp) => {
                    ctx.unread_count.set(resp.unread_count);
                    items.set(resp.items);
                }
                Err(err) => {
                    error_msg.set(Some(err));
                }
            }
            loading.set(false);
        });
    });

    let token_for_mark_all = token.clone();
    let on_mark_all = move |_| {
        if *marking.read() || *ctx.unread_count.read() == 0 {
            return;
        }
        let tok = token_for_mark_all.clone();
        marking.set(true);
        spawn(async move {
            let req = MarkReadRequest {
                ids: Vec::new(),
                all: true,
            };
            match api::mark_notifications_read(&tok, &req).await {
                Ok(rem) => {
                    ctx.unread_count.set(rem);
                    let mut list = items.read().clone();
                    if *unread_only.read() {
                        list.clear();
                    } else {
                        for n in &mut list {
                            n.is_read = true;
                        }
                    }
                    items.set(list);
                }
                Err(err) => {
                    error_msg.set(Some(err));
                }
            }
            marking.set(false);
        });
    };

    let on_refresh = move |_| {
        let next = *manual_reload.read() + 1;
        manual_reload.set(next);
    };

    let is_unread_only = *unread_only.read();
    let unread_total = *ctx.unread_count.read();
    let batch_filter = ctx.notif_batch_filter.read().clone();
    let is_loading = *loading.read();
    let is_marking = *marking.read();
    let err_opt = error_msg.read().clone();
    let list_items = items.read().clone();

    rsx! {
        div {
            class: "space-y-3",

            // Header bar
            div {
                class: "flex items-center justify-between gap-2",
                div {
                    h2 { class: "text-sm font-bold text-slate-900", "Kotak Masuk Notifikasi" }
                    p { class: "text-[11px] text-slate-500", "Riwayat perubahan WO 30 hari terakhir" }
                }
                button {
                    r#type: "button",
                    disabled: is_loading,
                    onclick: on_refresh,
                    class: "px-2.5 py-1.5 rounded-xl bg-white border border-slate-200 text-[11px] font-semibold text-slate-700 hover:bg-slate-100 disabled:opacity-50 shadow-xs",
                    if is_loading { "⏳" } else { "↻ Refresh" }
                }
            }

            // Filter switcher + Mark All Read
            div {
                class: "flex items-center justify-between gap-2",
                div {
                    class: "inline-flex items-center gap-1 bg-slate-200/70 p-1 rounded-xl",
                    button {
                        r#type: "button",
                        onclick: move |_| unread_only.set(false),
                        class: if !is_unread_only {
                            "px-3 py-1 rounded-lg bg-white text-slate-900 text-[11px] font-bold shadow-xs"
                        } else {
                            "px-3 py-1 rounded-lg text-slate-600 text-[11px] font-semibold"
                        },
                        "Semua"
                    }
                    button {
                        r#type: "button",
                        onclick: move |_| unread_only.set(true),
                        class: if is_unread_only {
                            "px-3 py-1 rounded-lg bg-white text-slate-900 text-[11px] font-bold shadow-xs"
                        } else {
                            "px-3 py-1 rounded-lg text-slate-600 text-[11px] font-semibold"
                        },
                        "Belum Dibaca ({unread_total})"
                    }
                }

                button {
                    r#type: "button",
                    disabled: is_marking || unread_total == 0,
                    onclick: on_mark_all,
                    class: "px-2.5 py-1.5 rounded-xl bg-slate-900 text-white text-[11px] font-semibold hover:bg-slate-800 disabled:opacity-40 transition-opacity",
                    if is_marking { "Menyimpan..." } else { "✓ Tandai Semua Dibaca" }
                }
            }

            // Active sync_batch_id filter banner (from BatchDigest toast tap)
            if let Some(ref batch_id) = batch_filter {
                div {
                    class: "flex items-center justify-between gap-2 px-3 py-2 rounded-xl bg-indigo-50 border border-indigo-200 text-[11px] text-indigo-900",
                    span { class: "font-semibold truncate", "📦 Filter Batch Sync: {batch_id}" }
                    button {
                        r#type: "button",
                        onclick: move |_| ctx.notif_batch_filter.set(None),
                        class: "shrink-0 font-bold text-indigo-700 hover:text-indigo-950",
                        "Lihat Semua ✕"
                    }
                }
            }

            if let Some(err) = err_opt {
                div {
                    class: "rounded-2xl bg-red-50 border border-red-200 p-4 space-y-2",
                    p { class: "text-xs font-bold text-red-800", "Gagal memuat Notifikasi" }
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
                    class: "space-y-2.5 animate-pulse",
                    for idx in 0..4 {
                        div {
                            key: "{idx}",
                            class: "h-24 rounded-2xl bg-slate-200/80",
                        }
                    }
                }
            } else if list_items.is_empty() {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 p-8 text-center space-y-2",
                    div { class: "text-2xl", "🔔" }
                    p { class: "text-xs font-bold text-slate-800", "Belum ada notifikasi" }
                    p {
                        class: "text-[11px] text-slate-500",
                        if is_unread_only {
                            "Semua notifikasi sudah dibaca."
                        } else {
                            "Perubahan WO pada cakupan wilayah Anda akan muncul otomatis di sini."
                        }
                    }
                }
            } else {
                div {
                    class: "space-y-2.5",
                    for item in list_items.iter() {
                        NotifItemCard {
                            key: "{item.id}",
                            item: item.clone(),
                            token: token.clone(),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn NotifItemCard(item: ChangeNotification, token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let (ct_cls, ct_label) = change_badge(item.change_type);
    let src_cls = source_badge_style(item.event_source);
    let src_label = item.event_source.display_tag();
    let time_wib = format_utc_as_wib(Some(&item.created_at_utc), "%d %b · %H:%M WIB");

    let item_id = item.id;
    let task_id = item.task_id;
    let was_unread = !item.is_read;

    let on_tap = move |_| {
        if was_unread {
            let tok = token.clone();
            spawn(async move {
                let req = MarkReadRequest {
                    ids: vec![item_id],
                    all: false,
                };
                if let Ok(rem) = api::mark_notifications_read(&tok, &req).await {
                    ctx.unread_count.set(rem);
                }
            });
        }
        ctx.open_wo_detail(task_id);
    };

    let card_cls = if was_unread {
        "bg-white border-slate-300 shadow-xs ring-1 ring-blue-500/15"
    } else {
        "bg-white/75 border-slate-200 opacity-85"
    };

    rsx! {
        article {
            onclick: on_tap,
            class: "cursor-pointer rounded-2xl border p-3.5 hover:border-slate-400 active:scale-[0.995] transition-all space-y-2 {card_cls}",

            // Badges + WIB time
            div {
                class: "flex items-center justify-between gap-1.5",
                div {
                    class: "flex flex-wrap items-center gap-1 min-w-0",
                    if was_unread {
                        span { class: "w-2 h-2 rounded-full bg-blue-600 shrink-0" }
                    }
                    span {
                        class: "px-2 py-0.5 rounded-md text-[10px] font-bold {ct_cls}",
                        "{ct_label}"
                    }
                    span {
                        class: "px-2 py-0.5 rounded-md border text-[10px] font-semibold {src_cls}",
                        "{src_label}"
                    }
                    if item.is_silent {
                        span {
                            class: "px-1.5 py-0.5 rounded-md bg-slate-100 text-slate-500 text-[9px] font-semibold",
                            "🔇 Silent"
                        }
                    }
                }
                span {
                    class: "shrink-0 text-[10px] font-medium text-slate-500 whitespace-nowrap",
                    "{time_wib}"
                }
            }

            // Summary text & ticket/site
            div {
                class: "space-y-0.5",
                p { class: "text-xs font-bold text-slate-900 leading-snug", "{item.summary_text}" }
                p {
                    class: "text-[11px] text-slate-500 truncate",
                    "{item.ticket_no}"
                    if let Some(ref sc) = item.site_code {
                        span { " · {sc}" }
                    }
                    if let Some(ref wt) = item.wo_type {
                        span { " · [{wt}]" }
                    }
                }
            }

            // Optional field diffs (old -> new)
            if !item.diffs.is_empty() {
                div {
                    class: "flex flex-wrap gap-1 pt-1 border-t border-slate-100",
                    for d in item.diffs.iter().take(3) {
                        span {
                            key: "{d.field}",
                            class: "px-2 py-0.5 rounded-md bg-slate-100 text-slate-700 text-[10px] font-mono",
                            "{d.field}: {d.old_value.as_deref().unwrap_or(\"—\")} → {d.new_value.as_deref().unwrap_or(\"—\")}"
                        }
                    }
                }
            }
        }
    }
}
