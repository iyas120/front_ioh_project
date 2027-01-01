use dioxus::prelude::*;
use serde_json::Value;
use shared::{
    clean_battery_display, format_utc_as_wib, CmDetail, PlmDetail, SiteInfo, WoEvent,
    WorkOrderDetail,
};

use crate::api;
use crate::components::sla_badge::SlaBadge;
use crate::state::AppContext;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Work,
    Site,
    Timeline,
}

fn stage_badge(stage_code: &str) -> (&'static str, &'static str) {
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

fn non_empty(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_plm_kv(raw: &str) -> Option<Vec<(String, String)>> {
    let parsed: Value = serde_json::from_str(raw.trim()).ok()?;
    match parsed {
        Value::Object(map) if !map.is_empty() => {
            let mut rows: Vec<(String, String)> = map
                .into_iter()
                .map(|(k, v)| {
                    let val_str = match v {
                        Value::Null => "—".to_string(),
                        Value::Bool(b) => if b { "Ya" } else { "Tidak" }.to_string(),
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => {
                            if s.trim().is_empty() {
                                "—".to_string()
                            } else {
                                s
                            }
                        }
                        other => other.to_string(),
                    };
                    (k, val_str)
                })
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            Some(rows)
        }
        _ => None,
    }
}

/// Layar 3 — Detail Work Order Pure Read-Only & Text-Only (PRD §5.5).
/// Sticky Header + 3 Tab (`Kerja`, `Site`, `Riwayat`), conditional rendering CM vs PLM,
/// waktu lokal WIB, tautan Google Maps, tanpa form mutasi & tanpa render foto.
#[component]
pub fn WoDetail(task_id: i64, token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let mut detail = use_signal(|| Option::<WorkOrderDetail>::None);
    let mut loading = use_signal(|| true);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut active_tab = use_signal(|| DetailTab::Work);
    let mut desc_open = use_signal(|| false);
    let mut manual_reload = use_signal(|| 0_u64);

    let token_for_fx = token.clone();
    use_effect(move || {
        let _rev = *ctx.data_revision.read();
        let _manual = *manual_reload.read();
        let tok = token_for_fx.clone();

        loading.set(true);
        error_msg.set(None);

        spawn(async move {
            match api::fetch_workorder_detail(&tok, task_id).await {
                Ok(wo) => detail.set(Some(wo)),
                Err(err) => error_msg.set(Some(err)),
            }
            loading.set(false);
        });
    });

    let on_back = move |_| {
        ctx.selected_wo_id.set(None);
    };

    let on_refresh = move |_| {
        let next = *manual_reload.read() + 1;
        manual_reload.set(next);
    };

    let is_loading = *loading.read();
    let err_opt = error_msg.read().clone();
    let wo_opt = detail.read().clone();
    let cur_tab = *active_tab.read();

    rsx! {
        div {
            class: "space-y-3",

            // Top back & refresh bar
            div {
                class: "flex items-center justify-between",
                button {
                    r#type: "button",
                    onclick: on_back,
                    class: "inline-flex items-center gap-1 px-2.5 py-1.5 rounded-xl bg-white border border-slate-200 text-xs font-bold text-slate-700 hover:bg-slate-100 shadow-xs",
                    "← Daftar WO"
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
                    p { class: "text-xs font-bold text-red-800", "Tidak dapat memuat Detail WO #{task_id}" }
                    p { class: "text-[11px] text-red-700", "{err}" }
                    div {
                        class: "flex gap-2 pt-1",
                        button {
                            r#type: "button",
                            onclick: on_back,
                            class: "px-3 py-1.5 rounded-lg bg-white border border-red-200 text-red-700 text-[11px] font-semibold",
                            "Kembali"
                        }
                        button {
                            r#type: "button",
                            onclick: on_refresh,
                            class: "px-3 py-1.5 rounded-lg bg-red-600 text-white text-[11px] font-semibold",
                            "Coba Lagi"
                        }
                    }
                }
            } else if let Some(wo) = wo_opt {
                {
                    let (stage_cls, stage_label) = stage_badge(&wo.stage_code);
                    let type_cls = if wo.wo_type.eq_ignore_ascii_case("PLM") {
                        "bg-violet-100 text-violet-800 border-violet-200"
                    } else {
                        "bg-blue-100 text-blue-800 border-blue-200"
                    };
                    let site_line = wo
                        .site
                        .as_ref()
                        .map(|s| format!("{} · {}", s.site_code, s.name))
                        .unwrap_or_else(|| "Tanpa data site".to_string());
                    let event_count = wo.events.len();

                    rsx! {
                        // Sticky Header (PRD §5.5)
                        div {
                            class: "sticky top-[56px] z-20 bg-white/95 backdrop-blur rounded-2xl border border-slate-200 p-3.5 shadow-sm space-y-2.5",
                            div {
                                class: "flex items-center justify-between gap-2",
                                div {
                                    class: "flex items-center gap-1.5 min-w-0",
                                    span {
                                        class: "px-2 py-0.5 rounded-md border text-[10px] font-bold {type_cls}",
                                        "{wo.wo_type}"
                                    }
                                    span {
                                        class: "px-2 py-0.5 rounded-full border text-[10px] font-semibold {stage_cls}",
                                        "{stage_label}"
                                    }
                                }
                                SlaBadge {
                                    stage_code: wo.stage_code.clone(),
                                    sla_status: wo.sla_status.clone(),
                                    sla_target_at_utc: wo.sla_target_at_utc.clone(),
                                    date_deadline_utc: wo.date_deadline_utc.clone(),
                                }
                            }

                            div {
                                class: "space-y-0.5",
                                h2 { class: "text-sm font-extrabold text-slate-900 break-words", "{wo.ticket_no}" }
                                p { class: "text-xs font-semibold text-slate-700 truncate", "{site_line}" }
                            }

                            // 3-Tab Segmented Switcher (Kerja / Site / Riwayat)
                            div {
                                class: "grid grid-cols-3 gap-1 bg-slate-100 p-1 rounded-xl",
                                for (tab, label) in [
                                    (DetailTab::Work, "Kerja".to_string()),
                                    (DetailTab::Site, "Site".to_string()),
                                    (DetailTab::Timeline, format!("Riwayat ({event_count})")),
                                ] {
                                    button {
                                        key: "{label}",
                                        r#type: "button",
                                        onclick: move |_| active_tab.set(tab),
                                        class: if cur_tab == tab {
                                            "py-1.5 rounded-lg bg-white text-slate-900 text-xs font-bold shadow-xs transition-all"
                                        } else {
                                            "py-1.5 rounded-lg text-slate-500 hover:text-slate-800 text-xs font-semibold transition-all"
                                        },
                                        "{label}"
                                    }
                                }
                            }
                        }

                        // Tab Body
                        match cur_tab {
                            DetailTab::Work => rsx! {
                                WorkTab {
                                    wo: wo.clone(),
                                    desc_open: *desc_open.read(),
                                    on_toggle_desc: move |_| {
                                        let cur = *desc_open.read();
                                        desc_open.set(!cur);
                                    },
                                }
                            },
                            DetailTab::Site => rsx! {
                                SiteTab { site: wo.site.clone() }
                            },
                            DetailTab::Timeline => rsx! {
                                TimelineTab {
                                    events: wo.events.clone(),
                                    total_attachments: wo.attachment_count,
                                }
                            },
                        }
                    }
                }
            } else if is_loading {
                div {
                    class: "space-y-3 animate-pulse",
                    div { class: "h-32 rounded-2xl bg-slate-200/80" }
                    div { class: "h-44 rounded-2xl bg-slate-200/80" }
                    div { class: "h-32 rounded-2xl bg-slate-200/80" }
                }
            }
        }
    }
}

#[component]
fn WorkTab(
    wo: WorkOrderDetail,
    desc_open: bool,
    on_toggle_desc: EventHandler<()>,
) -> Element {
    let is_suspended = wo
        .suspend_state
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("suspended"))
        .unwrap_or(false);
    let need_pg = wo.cm.as_ref().map(|c| c.need_backup_pg).unwrap_or(false);
    let impacted = wo.cm.as_ref().map(|c| c.impacted_service).unwrap_or(false);
    let has_dep = wo.cm.as_ref().map(|c| c.has_dependency_site).unwrap_or(false);

    let fme_names = if wo.assigned_fmes.is_empty() {
        "Unassigned".to_string()
    } else {
        wo.assigned_fmes
            .iter()
            .map(|f| match non_empty(f.home_office.as_deref()) {
                Some(off) => format!("{} ({off})", f.name),
                None => f.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    rsx! {
        div {
            class: "space-y-3",

            // Alert Banners
            if need_pg || impacted || is_suspended || has_dep {
                div {
                    class: "flex flex-wrap gap-1.5",
                    if impacted {
                        span {
                            class: "px-2.5 py-1 rounded-xl bg-amber-100 text-amber-900 border border-amber-300 text-[11px] font-bold",
                            "📡 Service Impacted"
                        }
                    }
                    if need_pg {
                        span {
                            class: "px-2.5 py-1 rounded-xl bg-indigo-100 text-indigo-900 border border-indigo-300 text-[11px] font-bold",
                            "⚡ Need Backup PG"
                        }
                    }
                    if is_suspended {
                        span {
                            class: "px-2.5 py-1 rounded-xl bg-slate-200 text-slate-800 border border-slate-300 text-[11px] font-bold",
                            "⏸ Suspended"
                        }
                    }
                    if has_dep {
                        span {
                            class: "px-2.5 py-1 rounded-xl bg-rose-100 text-rose-800 border border-rose-200 text-[11px] font-bold",
                            "🔗 Ada Dependency Site"
                        }
                    }
                }
            }

            // Penugasan & Jadwal (WIB)
            InfoCard {
                title: "Penugasan & Waktu (WIB)",
                KvRow { label: "Judul / Tugas", value: wo.name.clone() }
                KvRow { label: "FME Ditugaskan", value: fme_names }
                if let Some(off) = non_empty(wo.handling_office_name.as_deref()) {
                    KvRow { label: "Handling Office", value: off.to_string() }
                }
                if let Some(proj) = non_empty(wo.project_name.as_deref()) {
                    KvRow { label: "Project", value: proj.to_string() }
                }
                if let Some(skill) = non_empty(wo.required_skill.as_deref()) {
                    KvRow { label: "Skill / Kategori", value: skill.to_string() }
                }
                if let Some(phase) = non_empty(wo.current_phase.as_deref()) {
                    KvRow { label: "Fase Saat Ini", value: phase.to_string() }
                }
                KvRow {
                    label: "Target SLA",
                    value: format_utc_as_wib(wo.sla_target_at_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                }
                if wo.date_deadline_utc.is_some() {
                    KvRow {
                        label: "Deadline",
                        value: format_utc_as_wib(wo.date_deadline_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                    }
                }
                if wo.timestamps.actual_start_travel_utc.is_some() {
                    KvRow {
                        label: "Berangkat (Aktual)",
                        value: format_utc_as_wib(wo.timestamps.actual_start_travel_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                    }
                }
                if wo.timestamps.actual_start_work_utc.is_some() {
                    KvRow {
                        label: "Mulai Kerja (Aktual)",
                        value: format_utc_as_wib(wo.timestamps.actual_start_work_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                    }
                }
                if wo.timestamps.actual_finish_work_utc.is_some() {
                    KvRow {
                        label: "Selesai (Aktual)",
                        value: format_utc_as_wib(wo.timestamps.actual_finish_work_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                    }
                }
                KvRow {
                    label: "Terakhir Update Odoo",
                    value: format_utc_as_wib(Some(&wo.write_date_utc), "%d %b %Y · %H:%M WIB"),
                }
            }

            // Conditional Rendering: CM vs PLM (PRD §5.5)
            if let Some(cm) = wo.cm.as_ref() {
                CmSection { cm: cm.clone() }
            }
            if let Some(plm) = wo.plm.as_ref() {
                PlmSection { plm: plm.clone() }
            }

            // Priority Score (if present)
            if let Some(score) = wo.score.as_ref() {
                InfoCard {
                    title: "Skor Prioritas",
                    KvRow { label: "Final Score", value: format!("{:.2} (Rank #{})", score.final_score, score.rank) }
                    KvRow { label: "Matrix Score", value: format!("{:.2}", score.matrix_score) }
                    if let Some(code) = non_empty(score.rule_code.as_deref()) {
                        KvRow { label: "Rule", value: code.to_string() }
                    }
                    if let Some(logic) = non_empty(score.logic.as_deref()) {
                        KvRow { label: "Logic", value: logic.to_string() }
                    }
                }
            }

            // Collapsible Description Accordion
            if let Some(desc) = non_empty(wo.description.as_deref()) {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 shadow-xs overflow-hidden",
                    button {
                        r#type: "button",
                        onclick: move |_| on_toggle_desc.call(()),
                        class: "w-full px-4 py-3 flex items-center justify-between text-left hover:bg-slate-50",
                        span { class: "text-xs font-bold text-slate-900 uppercase tracking-wide", "Deskripsi Lengkap" }
                        span { class: "text-xs font-bold text-slate-500", if desc_open { "▲ Tutup" } else { "▼ Buka" } }
                    }
                    if desc_open {
                        div {
                            class: "px-4 pb-4 pt-1 border-t border-slate-100 text-xs text-slate-700 whitespace-pre-wrap leading-relaxed break-words",
                            "{desc}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CmSection(cm: CmDetail) -> Element {
    let clean_batt = clean_battery_display(cm.battery_backup.as_deref());

    rsx! {
        InfoCard {
            title: "Detail Gangguan (Corrective Maintenance)",
            if let Some(v) = non_empty(cm.alarm_name.as_deref()) {
                KvRow { label: "Alarm", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.alarm_tag.as_deref()) {
                KvRow { label: "Alarm Tag", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.fault_level.as_deref()) {
                KvRow { label: "Fault Level", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.fault_type.as_deref()) {
                KvRow { label: "Fault Type", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.ems_name.as_deref()) {
                KvRow {
                    label: "EMS / Vendor",
                    value: match non_empty(cm.ems_vendor.as_deref()) {
                        Some(ven) => format!("{v} ({ven})"),
                        None => v.to_string(),
                    },
                }
            }
            if let Some(v) = non_empty(cm.network_type_name.as_deref()) {
                KvRow { label: "Network Type", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.power_status.as_deref()) {
                KvRow { label: "Status Power", value: v.to_string() }
            }
            if let Some(batt) = clean_batt {
                KvRow { label: "Battery Backup", value: batt.to_string() }
            }
            if let Some(v) = non_empty(cm.root_cause_name.as_deref()) {
                KvRow { label: "Root Cause", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.sub_root_cause_name.as_deref()) {
                KvRow { label: "Sub Root Cause", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.action_taken.as_deref()) {
                KvRow { label: "Tindakan (Action Taken)", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.update_description.as_deref()) {
                KvRow { label: "Update Lapangan", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.parent_ticket_no.as_deref()) {
                KvRow { label: "Parent Ticket", value: v.to_string() }
            }
            if let Some(v) = non_empty(cm.source_ticket_no.as_deref()) {
                KvRow { label: "Source Ticket", value: v.to_string() }
            }
            if cm.fault_first_occur_at_utc.is_some() {
                KvRow {
                    label: "Pertama Terjadi",
                    value: format_utc_as_wib(cm.fault_first_occur_at_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                }
            }
            if cm.fault_recovered_at_utc.is_some() {
                KvRow {
                    label: "Pulih (Recovered)",
                    value: format_utc_as_wib(cm.fault_recovered_at_utc.as_deref(), "%d %b %Y · %H:%M WIB"),
                }
            }
        }
    }
}

#[component]
fn PlmSection(plm: PlmDetail) -> Element {
    let raw_add = non_empty(plm.additional_data.as_deref());
    let parsed_kv = raw_add.and_then(parse_plm_kv);

    rsx! {
        InfoCard {
            title: "Detail Preventive Maintenance (PLM)",
            if let Some(tpl) = non_empty(plm.template_name.as_deref()) {
                KvRow { label: "Template", value: tpl.to_string() }
            }
            if let Some(ver) = plm.template_version {
                KvRow { label: "Versi Template", value: format!("v{ver}") }
            }
            KvRow {
                label: "Checklist",
                value: if plm.is_checklist {
                    format!("Ya (v{})", plm.checklist_version)
                } else {
                    "Tidak".to_string()
                },
            }
            if let Some(rows) = parsed_kv {
                div {
                    class: "pt-2 mt-2 border-t border-slate-100 space-y-1.5",
                    p { class: "text-[10px] font-bold uppercase tracking-wide text-slate-500", "Additional Data (Read-Only)" }
                    for (k, v) in rows {
                        KvRow { key: "{k}", label: k, value: v }
                    }
                }
            } else if let Some(raw) = raw_add {
                div {
                    class: "pt-2 mt-2 border-t border-slate-100 space-y-1",
                    p { class: "text-[10px] font-bold uppercase tracking-wide text-slate-500", "Additional Data" }
                    p { class: "text-xs text-slate-700 whitespace-pre-wrap break-words bg-slate-50 rounded-lg p-2.5", "{raw}" }
                }
            }
        }
    }
}

#[component]
fn SiteTab(site: Option<SiteInfo>) -> Element {
    let Some(s) = site else {
        return rsx! {
            div {
                class: "bg-white rounded-2xl border border-slate-200 p-6 text-center text-xs text-slate-500",
                "Informasi site tidak tersedia pada Work Order ini."
            }
        };
    };

    let province_display = match (
        non_empty(s.province_code.as_deref()),
        non_empty(s.province_name.as_deref()),
    ) {
        (Some(code), Some(name)) => format!("{code} · {name}"),
        (Some(code), None) => code.to_string(),
        (None, Some(name)) => name.to_string(),
        _ => "—".to_string(),
    };

    let maps_url = match (s.latitude, s.longitude) {
        (Some(lat), Some(lon)) if lat != 0.0 || lon != 0.0 => {
            Some((format!("{lat:.6}, {lon:.6}"), format!("https://www.google.com/maps?q={lat},{lon}")))
        }
        _ => None,
    };

    rsx! {
        div {
            class: "space-y-3",

            // Special Site Badges (Platinum / VIP / SDP / Priority)
            div {
                class: "flex flex-wrap gap-1.5",
                if let Some(prio) = non_empty(s.priority_code.as_deref()) {
                    span {
                        class: if prio.eq_ignore_ascii_case("CRITICAL") {
                            "px-2.5 py-1 rounded-xl bg-red-600 text-white text-[11px] font-bold"
                        } else {
                            "px-2.5 py-1 rounded-xl bg-slate-800 text-white text-[11px] font-bold"
                        },
                        "Prioritas: {prio}"
                    }
                }
                if s.is_platinum {
                    span { class: "px-2.5 py-1 rounded-xl bg-amber-100 text-amber-900 border border-amber-300 text-[11px] font-bold", "⭐ Platinum" }
                }
                if s.is_vip {
                    span { class: "px-2.5 py-1 rounded-xl bg-purple-100 text-purple-900 border border-purple-300 text-[11px] font-bold", "👑 VIP" }
                }
                if s.is_sdp {
                    span { class: "px-2.5 py-1 rounded-xl bg-sky-100 text-sky-900 border border-sky-300 text-[11px] font-bold", "🛰 SDP" }
                }
            }

            InfoCard {
                title: "Identitas & Wilayah Site",
                KvRow { label: "Site Code", value: s.site_code.clone() }
                KvRow { label: "Nama Site", value: s.name.clone() }
                KvRow { label: "Provinsi", value: province_display }
                if let Some(reg) = non_empty(s.region_name.as_deref()) {
                    KvRow { label: "Region / Cluster", value: reg.to_string() }
                }
                if let Some(off) = non_empty(s.home_office_name.as_deref()) {
                    KvRow { label: "Home Office", value: off.to_string() }
                }
                if let Some(mc) = non_empty(s.maintenance_center_name.as_deref()) {
                    KvRow { label: "Maintenance Center", value: mc.to_string() }
                }
                if let Some(rts) = non_empty(s.default_rts_name.as_deref()) {
                    KvRow { label: "Default RTS", value: rts.to_string() }
                }
                if let Some(roh) = non_empty(s.default_roh_name.as_deref()) {
                    KvRow { label: "Default ROH", value: roh.to_string() }
                }
                if let Some(hub) = non_empty(s.hub_type.as_deref()) {
                    KvRow { label: "Hub Type", value: hub.to_string() }
                }
                if let Some(pwr) = non_empty(s.power_type.as_deref()) {
                    KvRow { label: "Power Type", value: pwr.to_string() }
                }
            }

            if let Some((coord_text, url)) = maps_url {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 p-4 shadow-xs space-y-2.5",
                    div {
                        class: "flex items-center justify-between",
                        span { class: "text-xs font-bold text-slate-900 uppercase tracking-wide", "Koordinat Lokasi" }
                        span { class: "text-xs font-mono text-slate-600", "{coord_text}" }
                    }
                    a {
                        href: "{url}",
                        target: "_blank",
                        rel: "noopener noreferrer",
                        class: "block w-full text-center py-2.5 rounded-xl bg-slate-900 hover:bg-slate-800 text-white text-xs font-semibold transition-colors",
                        "🗺 Buka di Google Maps ↗"
                    }
                }
            }
        }
    }
}

#[component]
fn TimelineTab(events: Vec<WoEvent>, total_attachments: i64) -> Element {
    rsx! {
        div {
            class: "space-y-3",

            // Text-only attachment count indicator (PRD §1 #2 & §5.5 — ZERO photo rendering!)
            div {
                class: "rounded-2xl bg-slate-100 border border-slate-200 px-3.5 py-2.5 flex items-center justify-between gap-2 text-xs",
                div {
                    class: "flex items-center gap-2 min-w-0",
                    span { class: "text-base leading-none", "📎" }
                    span {
                        class: "font-semibold text-slate-800 truncate",
                        "{total_attachments} lampiran foto di Odoo"
                    }
                }
                span {
                    class: "shrink-0 text-[10px] font-medium text-slate-500",
                    "Text-Only"
                }
            }

            if events.is_empty() {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 p-6 text-center text-xs text-slate-500",
                    "Belum ada riwayat event operasional pada Work Order ini."
                }
            } else {
                div {
                    class: "bg-white rounded-2xl border border-slate-200 p-4 shadow-xs space-y-4",
                    for ev in events.iter() {
                        div {
                            key: "{ev.id}",
                            class: "relative pl-4 border-l-2 border-slate-200 space-y-1",
                            span {
                                class: "absolute -left-[5px] top-1 w-2 h-2 rounded-full bg-slate-900",
                            }
                            div {
                                class: "flex items-center justify-between gap-2",
                                span {
                                    class: "px-2 py-0.5 rounded-md bg-slate-100 text-slate-800 text-[10px] font-bold uppercase tracking-wide",
                                    "{ev.event_type}"
                                }
                                span {
                                    class: "text-[10px] font-semibold text-slate-500 whitespace-nowrap",
                                    {format_utc_as_wib(Some(&ev.event_time_utc), "%d %b · %H:%M WIB")}
                                }
                            }
                            if let Some(op) = non_empty(ev.operator_name.as_deref()) {
                                p {
                                    class: "text-xs font-semibold text-slate-800",
                                    "👤 {op}"
                                    if let Some(target) = non_empty(ev.target_user_name.as_deref()) {
                                        span { class: "font-normal text-slate-500", " → {target}" }
                                    }
                                }
                            }
                            if let Some(reason) = non_empty(ev.reason_name.as_deref()) {
                                p { class: "text-[11px] font-medium text-amber-800", "Alasan: {reason}" }
                            }
                            if let Some(desc) = non_empty(ev.description.as_deref()) {
                                p { class: "text-xs text-slate-600 whitespace-pre-wrap break-words leading-snug", "{desc}" }
                            }
                            if ev.attachment_count > 0 {
                                p {
                                    class: "text-[10px] font-semibold text-slate-500",
                                    "📎 {ev.attachment_count} foto dilampirkan (lihat di Odoo)"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn InfoCard(title: &'static str, children: Element) -> Element {
    rsx! {
        section {
            class: "bg-white rounded-2xl border border-slate-200 p-4 shadow-xs space-y-2",
            h3 { class: "text-[11px] font-bold text-slate-500 uppercase tracking-wide pb-1 border-b border-slate-100", "{title}" }
            div { class: "space-y-2", {children} }
        }
    }
}

#[component]
fn KvRow(label: String, value: String) -> Element {
    rsx! {
        div {
            class: "flex items-start justify-between gap-3 text-xs",
            span { class: "text-slate-500 shrink-0 max-w-[44%]", "{label}" }
            span { class: "text-slate-900 font-semibold text-right break-words min-w-0", "{value}" }
        }
    }
}
