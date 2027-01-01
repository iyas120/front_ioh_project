use dioxus::prelude::*;
use shared::ControllerProfile;

use crate::state::WsConnState;

#[component]
pub fn TopBar(profile: ControllerProfile, ws_state: WsConnState) -> Element {
    let role_badge = profile
        .primary_role
        .map(|r| r.display_badge())
        .unwrap_or("USER");

    let region_sub = profile
        .employee
        .as_ref()
        .and_then(|e| e.home_region_name.clone())
        .or_else(|| {
            profile
                .scope
                .allowed_projects
                .first()
                .map(|p| p.name.clone())
        })
        .unwrap_or_else(|| "IOH Field Monitoring".to_string());

    let (ws_pill_cls, ws_dot_cls, ws_label) = match ws_state {
        WsConnState::Live => (
            "bg-emerald-50 text-emerald-700 border-emerald-200",
            "bg-emerald-500",
            "Live WSS",
        ),
        WsConnState::Reconnecting => (
            "bg-amber-50 text-amber-800 border-amber-200",
            "bg-amber-500 animate-pulse",
            "Reconnecting",
        ),
        WsConnState::Connecting => (
            "bg-amber-50 text-amber-700 border-amber-200",
            "bg-amber-400 animate-pulse",
            "Connecting",
        ),
        WsConnState::Disconnected => (
            "bg-slate-100 text-slate-600 border-slate-200",
            "bg-slate-400",
            "Offline",
        ),
    };

    rsx! {
        header {
            class: "sticky top-0 z-30 bg-white/95 backdrop-blur border-b border-slate-200 px-4 py-3 flex items-center justify-between gap-2",
            div {
                class: "min-w-0 flex-1",
                div {
                    class: "flex items-center gap-2",
                    span {
                        class: "text-sm font-bold text-slate-900 truncate",
                        "{profile.name}"
                    }
                    span {
                        class: "shrink-0 inline-flex items-center px-2 py-0.5 rounded-md text-[10px] font-bold tracking-wide bg-slate-900 text-white",
                        "{role_badge}"
                    }
                }
                p {
                    class: "text-[11px] text-slate-500 truncate mt-0.5",
                    "{region_sub} · Read-Only"
                }
            }
            div {
                class: "shrink-0 inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full border text-[11px] font-semibold {ws_pill_cls}",
                span { class: "w-2 h-2 rounded-full {ws_dot_cls}" }
                span { "{ws_label}" }
            }
        }
    }
}
