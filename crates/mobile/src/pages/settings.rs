use dioxus::prelude::*;
use shared::{ControllerProfile, NotifFilterPrefs};

use crate::api;
use crate::state::AppContext;

/// Layar 5 — Filter Preferensi Notifikasi & Profil Controller (PRD §5.6).
/// Profil & hierarki + 4 toggle filter notifikasi + filter tipe WO (`CM`/`PLM`) +
/// keterangan retensi 30 hari & Read-Only + Logout.
#[component]
pub fn SettingsPage(profile: ControllerProfile, token: String) -> Element {
    let ctx = use_context::<AppContext>();
    let mut prefs = use_signal(NotifFilterPrefs::default);
    let mut loading = use_signal(|| true);
    let mut saving = use_signal(|| false);
    let mut save_feedback = use_signal(|| Option::<Result<String, String>>::None);

    let token_for_load = token.clone();
    use_effect(move || {
        let tok = token_for_load.clone();
        loading.set(true);
        spawn(async move {
            if let Ok(loaded) = api::fetch_notif_prefs(&tok).await {
                prefs.set(loaded);
            }
            loading.set(false);
        });
    });

    let token_for_save = token.clone();
    let on_save = move |_| {
        if *saving.read() {
            return;
        }
        let current = prefs.read().clone();
        let tok = token_for_save.clone();
        saving.set(true);
        save_feedback.set(None);

        spawn(async move {
            match api::save_notif_prefs(&tok, &current).await {
                Ok(saved) => {
                    prefs.set(saved);
                    save_feedback.set(Some(Ok(
                        "Preferensi filter notifikasi berhasil disimpan.".to_string(),
                    )));
                }
                Err(err) => {
                    save_feedback.set(Some(Err(err)));
                }
            }
            saving.set(false);
        });
    };

    let token_for_logout = token.clone();
    let on_logout = move |_| {
        let tok = token_for_logout.clone();
        spawn(async move {
            api::logout(&tok).await;
            api::clear_saved_token();
            ctx.clear_session();
        });
    };

    let current_prefs = prefs.read().clone();
    let is_loading = *loading.read();
    let is_saving = *saving.read();
    let fb_opt = save_feedback.read().clone();

    let cm_enabled = current_prefs
        .wo_types
        .iter()
        .any(|t| t.eq_ignore_ascii_case("CM"));
    let plm_enabled = current_prefs
        .wo_types
        .iter()
        .any(|t| t.eq_ignore_ascii_case("PLM"));

    let toggle_wo_type = |mut prefs_sig: Signal<NotifFilterPrefs>,
                          mut fb_sig: Signal<Option<Result<String, String>>>,
                          wt: &'static str| {
        let mut p = prefs_sig.read().clone();
        let exists = p.wo_types.iter().any(|t| t.eq_ignore_ascii_case(wt));
        if exists {
            if p.wo_types.len() > 1 {
                p.wo_types.retain(|t| !t.eq_ignore_ascii_case(wt));
            }
        } else {
            p.wo_types.push(wt.to_string());
        }
        prefs_sig.set(p);
        fb_sig.set(None);
    };

    let role_badge = profile
        .primary_role
        .map(|r| r.display_badge())
        .unwrap_or("USER");

    let endpoint = api::display_server_endpoint();

    rsx! {
        div {
            class: "space-y-4",

            // 1. Profil Controller & Hierarki Card
            section {
                class: "bg-white rounded-2xl border border-slate-200 p-4 shadow-xs space-y-3",
                div {
                    class: "flex items-center justify-between gap-2",
                    div {
                        class: "min-w-0",
                        h2 { class: "text-sm font-bold text-slate-900 truncate", "{profile.name}" }
                        p { class: "text-xs text-slate-500 truncate", "Login: {profile.login}" }
                    }
                    span {
                        class: "shrink-0 px-2.5 py-1 rounded-lg bg-slate-900 text-white text-xs font-bold",
                        "{role_badge}"
                    }
                }

                if let Some(ref emp) = profile.employee {
                    div {
                        class: "pt-2 border-t border-slate-100 space-y-1.5 text-xs",
                        if let Some(ref job) = emp.job_name {
                            ProfileRow { label: "Jabatan", value: job.clone() }
                        }
                        if let Some(ref mgr) = emp.manager_name {
                            ProfileRow { label: "Atasan Langsung", value: mgr.clone() }
                        }
                        if let Some(ref off) = emp.home_office_name {
                            ProfileRow { label: "Home Office", value: off.clone() }
                        }
                        if let Some(ref reg) = emp.home_region_name {
                            ProfileRow { label: "Region", value: reg.clone() }
                        }
                        ProfileRow {
                            label: "Bawahan Langsung",
                            value: format!("{} personil", emp.direct_subordinate_count),
                        }
                    }
                }

                if !profile.scope.allowed_projects.is_empty() {
                    div {
                        class: "pt-2 border-t border-slate-100 space-y-1.5",
                        p { class: "text-[10px] font-bold uppercase tracking-wide text-slate-500", "Cakupan Project" }
                        div {
                            class: "flex flex-wrap gap-1.5",
                            for p in profile.scope.allowed_projects.iter() {
                                span {
                                    key: "{p.id}",
                                    class: "px-2.5 py-1 rounded-lg bg-slate-100 text-slate-700 text-[11px] font-semibold",
                                    "{p.name}"
                                }
                            }
                        }
                    }
                }
            }

            // 2. Filter Preferensi Notifikasi (4 Toggle + Tipe WO, PRD §5.6)
            section {
                class: "bg-white rounded-2xl border border-slate-200 p-4 shadow-xs space-y-3.5",
                div {
                    class: "flex items-center justify-between",
                    div {
                        h3 { class: "text-xs font-bold text-slate-900 uppercase tracking-wide", "Filter Notifikasi" }
                        p { class: "text-[11px] text-slate-500 mt-0.5", "Atur notifikasi real-time yang masuk ke perangkat Anda" }
                    }
                    if is_loading {
                        span { class: "text-[11px] text-slate-400", "⏳" }
                    }
                }

                div {
                    class: "divide-y divide-slate-100",
                    ToggleRow {
                        title: "Hanya SLA OverTime",
                        desc: "Saring notifikasi agar hanya menerima WO yang melewati SLA.",
                        checked: current_prefs.only_sla_overtime,
                        on_toggle: move |val| {
                            let mut p = prefs.read().clone();
                            p.only_sla_overtime = val;
                            prefs.set(p);
                            save_feedback.set(None);
                        },
                    }
                    ToggleRow {
                        title: "Aktifkan Peringatan Dini SLA Lokal",
                        desc: "Peringatan proaktif saat target SLA lewat sebelum batch TeleOWS berikutnya.",
                        checked: current_prefs.enable_proactive_sla_alert,
                        on_toggle: move |val| {
                            let mut p = prefs.read().clone();
                            p.enable_proactive_sla_alert = val;
                            prefs.set(p);
                            save_feedback.set(None);
                        },
                    }
                    ToggleRow {
                        title: "Hanya Site CRITICAL",
                        desc: "Hanya kirim notifikasi untuk site berprioritas CRITICAL.",
                        checked: current_prefs.only_critical_site,
                        on_toggle: move |val| {
                            let mut p = prefs.read().clone();
                            p.only_critical_site = val;
                            prefs.set(p);
                            save_feedback.set(None);
                        },
                    }
                    ToggleRow {
                        title: "Hanya Service Impacted",
                        desc: "Hanya kirim notifikasi untuk WO yang berdampak pada layanan.",
                        checked: current_prefs.only_impacted_service,
                        on_toggle: move |val| {
                            let mut p = prefs.read().clone();
                            p.only_impacted_service = val;
                            prefs.set(p);
                            save_feedback.set(None);
                        },
                    }
                }

                // WO Type Filter Chips (CM / PLM)
                div {
                    class: "pt-2 border-t border-slate-100 space-y-2",
                    p { class: "text-[11px] font-semibold text-slate-700", "Tipe Work Order yang Dipantau" }
                    div {
                        class: "grid grid-cols-2 gap-2",
                        button {
                            r#type: "button",
                            onclick: move |_| toggle_wo_type(prefs, save_feedback, "CM"),
                            class: if cm_enabled {
                                "py-2 px-3 rounded-xl border border-slate-900 bg-slate-900 text-white text-xs font-bold"
                            } else {
                                "py-2 px-3 rounded-xl border border-slate-200 bg-slate-50 text-slate-500 text-xs font-semibold"
                            },
                            if cm_enabled { "✓ CM (Corrective)" } else { "CM (Corrective)" }
                        }
                        button {
                            r#type: "button",
                            onclick: move |_| toggle_wo_type(prefs, save_feedback, "PLM"),
                            class: if plm_enabled {
                                "py-2 px-3 rounded-xl border border-slate-900 bg-slate-900 text-white text-xs font-bold"
                            } else {
                                "py-2 px-3 rounded-xl border border-slate-200 bg-slate-50 text-slate-500 text-xs font-semibold"
                            },
                            if plm_enabled { "✓ PLM (Preventive)" } else { "PLM (Preventive)" }
                        }
                    }
                }

                if let Some(res) = fb_opt {
                    match res {
                        Ok(msg) => rsx! {
                            div {
                                class: "rounded-xl bg-emerald-50 border border-emerald-200 px-3 py-2 text-[11px] font-semibold text-emerald-800",
                                "✓ {msg}"
                            }
                        },
                        Err(err) => rsx! {
                            div {
                                class: "rounded-xl bg-red-50 border border-red-200 px-3 py-2 text-[11px] font-semibold text-red-700",
                                "Gagal menyimpan: {err}"
                            }
                        },
                    }
                }

                button {
                    r#type: "button",
                    disabled: is_saving || is_loading,
                    onclick: on_save,
                    class: "w-full py-2.5 rounded-xl bg-slate-900 hover:bg-slate-800 disabled:opacity-50 text-white text-xs font-bold transition-colors",
                    if is_saving { "Menyimpan Preferensi..." } else { "Simpan Preferensi Notifikasi" }
                }
            }

            // 3. Kebijakan Retensi 30 Hari & Mode Aplikasi
            section {
                class: "bg-slate-100 rounded-2xl border border-slate-200 p-4 space-y-1.5 text-[11px] text-slate-600",
                p { class: "font-bold text-slate-800", "Informasi Sistem" }
                p { "• Mode Aplikasi: Pure Read-Only & Text-Only (tanpa ubah WO & tanpa render foto)." }
                p { "• Retensi Cache: Data snapshot & riwayat notifikasi disimpan selama 30 hari berjalan (auto-pruning tiap 6 jam)." }
                p { "• Zona Waktu Tampilan: WIB (UTC+7)." }
                p { "• Frontend Server: {endpoint}" }
            }

            // 4. Logout Button
            button {
                r#type: "button",
                onclick: on_logout,
                class: "w-full rounded-2xl bg-red-600 hover:bg-red-700 text-white text-xs font-bold py-3 shadow-xs transition-colors",
                "Keluar (Logout)"
            }
        }
    }
}

#[component]
fn ProfileRow(label: &'static str, value: String) -> Element {
    rsx! {
        div {
            class: "flex items-center justify-between gap-2",
            span { class: "text-slate-500", "{label}" }
            span { class: "font-semibold text-slate-900 text-right truncate", "{value}" }
        }
    }
}

#[component]
fn ToggleRow(
    title: &'static str,
    desc: &'static str,
    checked: bool,
    on_toggle: EventHandler<bool>,
) -> Element {
    rsx! {
        div {
            class: "py-3 flex items-center justify-between gap-3",
            div {
                class: "min-w-0",
                p { class: "text-xs font-bold text-slate-900", "{title}" }
                p { class: "text-[11px] text-slate-500 leading-snug mt-0.5", "{desc}" }
            }
            button {
                r#type: "button",
                role: "switch",
                aria_checked: "{checked}",
                onclick: move |_| on_toggle.call(!checked),
                class: if checked {
                    "relative shrink-0 w-11 h-6 rounded-full bg-emerald-600 transition-colors"
                } else {
                    "relative shrink-0 w-11 h-6 rounded-full bg-slate-300 transition-colors"
                },
                span {
                    class: if checked {
                        "block w-5 h-5 rounded-full bg-white shadow transform translate-x-5 transition-transform"
                    } else {
                        "block w-5 h-5 rounded-full bg-white shadow transform translate-x-0.5 transition-transform"
                    },
                }
            }
        }
    }
}
