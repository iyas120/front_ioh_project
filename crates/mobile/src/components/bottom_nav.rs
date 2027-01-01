use dioxus::prelude::*;

use crate::state::NavTab;

/// Fixed 4-tab Bottom Navigation Bar for narrow mobile viewports (PRD §5.1).
#[component]
pub fn BottomNav(
    active: NavTab,
    unread_count: i64,
    on_select: EventHandler<NavTab>,
) -> Element {
    let items = [
        (NavTab::Dashboard, "Dashboard", "📊"),
        (NavTab::WorkOrders, "Work Orders", "📋"),
        (NavTab::Notifications, "Notifikasi", "🔔"),
        (NavTab::Settings, "Filter & Profil", "⚙️"),
    ];

    rsx! {
        nav {
            class: "fixed bottom-0 left-1/2 -translate-x-1/2 w-full max-w-md z-30 bg-white/95 backdrop-blur border-t border-slate-200 px-1 py-1.5 grid grid-cols-4 gap-1",
            for (tab, label, icon) in items {
                button {
                    key: "{label}",
                    r#type: "button",
                    onclick: move |_| on_select.call(tab),
                    class: if active == tab {
                        "relative flex flex-col items-center justify-center py-1.5 rounded-xl bg-slate-900 text-white transition-colors"
                    } else {
                        "relative flex flex-col items-center justify-center py-1.5 rounded-xl text-slate-500 hover:bg-slate-100 hover:text-slate-900 transition-colors"
                    },
                    span { class: "text-base leading-none", "{icon}" }
                    span { class: "text-[10px] font-semibold mt-1 truncate max-w-full px-1", "{label}" }
                    if tab == NavTab::Notifications && unread_count > 0 {
                        span {
                            class: "absolute top-1 right-2.5 min-w-[18px] h-[18px] px-1 rounded-full bg-red-600 text-white text-[10px] font-bold flex items-center justify-center shadow-sm",
                            if unread_count > 99 { "99+" } else { "{unread_count}" }
                        }
                    }
                }
            }
        }
    }
}
