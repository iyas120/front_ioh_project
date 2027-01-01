mod api;
mod components;
mod pages;
mod state;
mod ws_client;

use dioxus::prelude::*;
use shared::ControllerProfile;

use crate::components::bottom_nav::BottomNav;
use crate::components::freshness_bar::FreshnessBar;
use crate::components::notif_toast::NotifToast;
use crate::components::top_bar::TopBar;
use crate::pages::dashboard_home::DashboardHome;
use crate::pages::login::LoginPage;
use crate::pages::notif_inbox::NotifInbox;
use crate::pages::settings::SettingsPage;
use crate::pages::wo_detail::WoDetail;
use crate::pages::wo_list::WoList;
use crate::state::{AppContext, NavTab};

const TAILWIND_CSS: Asset = asset!("/assets/tailwind.css");

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut ctx = AppContext::provide();

    // Restore saved session token on startup (Web LocalStorage)
    use_effect(move || {
        spawn(async move {
            if let Some(saved_tok) = api::load_saved_token() {
                match api::fetch_me(&saved_tok).await {
                    Ok(prof) => {
                        let sync_st = api::fetch_sync_status(&saved_tok).await.ok();
                        let unread = api::fetch_notifications(&saved_tok, true, None, 1)
                            .await
                            .ok()
                            .map(|n| n.unread_count);
                        ctx.set_authenticated(saved_tok, prof, sync_st, unread);
                        return;
                    }
                    Err(_) => {
                        api::clear_saved_token();
                    }
                }
            }
            ctx.bootstrapping.set(false);
        });
    });

    let bootstrapping = *ctx.bootstrapping.read();
    let profile_opt = ctx.profile.read().clone();
    let token_opt = ctx.token.read().clone();

    rsx! {
        document::Link { rel: "stylesheet", href: TAILWIND_CSS }
        div {
            class: "min-h-screen bg-slate-200/70 text-slate-900 antialiased",
            div {
                class: "max-w-md mx-auto min-h-screen bg-slate-50 shadow-xl ring-1 ring-slate-200/80 flex flex-col",
                if bootstrapping {
                    div {
                        class: "flex-1 flex flex-col items-center justify-center gap-3 p-6 text-slate-500",
                        div { class: "text-3xl animate-pulse", "📡" }
                        p { class: "text-xs font-medium", "Memeriksa sesi Controller..." }
                    }
                } else if let (Some(profile), Some(token)) = (profile_opt, token_opt) {
                    AuthenticatedShell { profile, token }
                } else {
                    LoginPage {}
                }
            }
        }
    }
}

#[component]
fn AuthenticatedShell(profile: ControllerProfile, token: String) -> Element {
    let mut ctx = use_context::<AppContext>();
    let active_tab = *ctx.active_tab.read();
    let selected_wo_id = *ctx.selected_wo_id.read();
    let sync_status = ctx.sync_status.read().clone();
    let unread_count = *ctx.unread_count.read();
    let ws_state = *ctx.ws_state.read();

    // Launch real-time WebSocket auto-reconnect loop & 60s local SLA countdown clock once on mount
    let mut ws_started = use_signal(|| false);
    let token_for_ws = token.clone();
    use_effect(move || {
        if !*ws_started.read() {
            ws_started.set(true);
            ws_client::start_ws_loop(ctx, token_for_ws.clone());
            ws_client::start_minute_clock(ctx, token_for_ws.clone());
        }
    });

    rsx! {
        TopBar { profile: profile.clone(), ws_state }
        FreshnessBar { status: sync_status }
        NotifToast {}

        main {
            class: "flex-1 px-4 pt-4 pb-24 space-y-4",
            match active_tab {
                NavTab::Dashboard => rsx! {
                    DashboardHome { profile: profile.clone(), token: token.clone() }
                },
                NavTab::WorkOrders => rsx! {
                    if let Some(task_id) = selected_wo_id {
                        WoDetail { task_id, token: token.clone() }
                    } else {
                        WoList { token: token.clone() }
                    }
                },
                NavTab::Notifications => rsx! {
                    NotifInbox { token: token.clone() }
                },
                NavTab::Settings => rsx! {
                    SettingsPage { profile: profile.clone(), token: token.clone() }
                },
            }
        }

        BottomNav {
            active: active_tab,
            unread_count,
            on_select: move |tab| {
                if tab == NavTab::WorkOrders {
                    ctx.selected_wo_id.set(None);
                }
                ctx.active_tab.set(tab);
            },
        }
    }
}
