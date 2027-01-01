use dioxus::prelude::*;

use crate::api;
use crate::state::AppContext;

#[component]
pub fn LoginPage() -> Element {
    let ctx = use_context::<AppContext>();
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut submitting = use_signal(|| false);
    let mut error_msg = use_signal(|| Option::<String>::None);

    let on_submit = move |evt: FormEvent| {
        evt.prevent_default();
        if *submitting.read() {
            return;
        }
        let u = username.read().trim().to_string();
        let p = password.read().clone();
        if u.is_empty() || p.is_empty() {
            error_msg.set(Some("Username dan password wajib diisi.".to_string()));
            return;
        }

        submitting.set(true);
        error_msg.set(None);

        spawn(async move {
            match api::login(&u, &p).await {
                Ok(resp) => {
                    api::save_token(&resp.access_token);
                    let sync_st = api::fetch_sync_status(&resp.access_token).await.ok();
                    let unread = api::fetch_notifications(&resp.access_token, true, None, 1)
                        .await
                        .ok()
                        .map(|n| n.unread_count);
                    ctx.set_authenticated(resp.access_token, resp.profile, sync_st, unread);
                }
                Err(msg) => {
                    error_msg.set(Some(msg));
                }
            }
            submitting.set(false);
        });
    };

    let endpoint = api::display_server_endpoint();

    rsx! {
        div {
            class: "min-h-screen flex flex-col justify-center px-6 py-10 bg-gradient-to-b from-slate-900 via-slate-900 to-slate-800 text-white",
            div {
                class: "mb-8 text-center",
                div {
                    class: "mx-auto w-14 h-14 rounded-2xl bg-emerald-500/15 border border-emerald-400/30 flex items-center justify-center text-2xl mb-4 shadow-lg",
                    "📡"
                }
                h1 {
                    class: "text-xl font-bold tracking-tight text-white",
                    "IOH Controller Monitor"
                }
                p {
                    class: "text-xs text-slate-300 mt-1.5",
                    "Monitoring WO & SLA Real-Time · Pure Read-Only"
                }
            }

            form {
                onsubmit: on_submit,
                class: "bg-white text-slate-900 rounded-2xl p-5 shadow-2xl space-y-4",
                div {
                    label {
                        class: "block text-xs font-semibold text-slate-700 mb-1.5",
                        "Username / Login Odoo 20"
                    }
                    input {
                        r#type: "text",
                        placeholder: "contoh: admin atau rts.batang",
                        autocomplete: "username",
                        value: "{username}",
                        oninput: move |e| username.set(e.value()),
                        class: "w-full rounded-xl border border-slate-300 bg-slate-50 px-3.5 py-2.5 text-sm text-slate-900 placeholder:text-slate-400 focus:border-slate-900 focus:bg-white focus:outline-none",
                    }
                }

                div {
                    label {
                        class: "block text-xs font-semibold text-slate-700 mb-1.5",
                        "Password"
                    }
                    input {
                        r#type: "password",
                        placeholder: "••••••••",
                        autocomplete: "current-password",
                        value: "{password}",
                        oninput: move |e| password.set(e.value()),
                        class: "w-full rounded-xl border border-slate-300 bg-slate-50 px-3.5 py-2.5 text-sm text-slate-900 placeholder:text-slate-400 focus:border-slate-900 focus:bg-white focus:outline-none",
                    }
                }

                if let Some(err) = error_msg.read().as_ref() {
                    div {
                        class: "rounded-xl bg-red-50 border border-red-200 px-3.5 py-2.5 text-xs font-medium text-red-700",
                        "{err}"
                    }
                }

                button {
                    r#type: "submit",
                    disabled: *submitting.read(),
                    class: "w-full rounded-xl bg-slate-900 hover:bg-slate-800 disabled:opacity-60 text-white font-semibold text-sm py-3 transition-colors shadow-sm",
                    if *submitting.read() {
                        "Menghubungkan ke Server..."
                    } else {
                        "Masuk dengan Akun Odoo"
                    }
                }
            }

            div {
                class: "mt-6 text-center space-y-1",
                p {
                    class: "text-[11px] text-slate-400",
                    "Frontend Server: {endpoint}"
                }
                p {
                    class: "text-[10px] text-slate-500",
                    "Kredensial diverifikasi ke Odoo 20 via sesi terenkripsi"
                }
            }
        }
    }
}
