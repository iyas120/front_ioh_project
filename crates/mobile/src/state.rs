use dioxus::prelude::*;
use shared::{ControllerProfile, SyncFreshnessStatus};

use crate::api::WoFilterParams;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Dashboard,
    WorkOrders,
    Notifications,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum WsConnState {
    Disconnected,
    Connecting,
    Live,
    Reconnecting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum ActiveToast {
    Single {
        seq: u64,
        task_id: i64,
        ticket_no: String,
        summary: String,
        is_urgent: bool,
    },
    BatchDigest {
        seq: u64,
        sync_batch_id: String,
        total_changed: usize,
        summary: String,
        has_breach: bool,
    },
}

impl ActiveToast {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn seq(&self) -> u64 {
        match self {
            Self::Single { seq, .. } | Self::BatchDigest { seq, .. } => *seq,
        }
    }
}

#[derive(Clone, Copy)]
pub struct AppContext {
    pub token: Signal<Option<String>>,
    pub profile: Signal<Option<ControllerProfile>>,
    pub sync_status: Signal<SyncFreshnessStatus>,
    pub unread_count: Signal<i64>,
    pub ws_state: Signal<WsConnState>,
    pub active_tab: Signal<NavTab>,
    pub selected_wo_id: Signal<Option<i64>>,
    pub wo_filter: Signal<WoFilterParams>,
    pub notif_batch_filter: Signal<Option<String>>,
    pub active_toast: Signal<Option<ActiveToast>>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub toast_seq: Signal<u64>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub data_revision: Signal<u64>,
    pub clock_tick: Signal<u64>,
    pub bootstrapping: Signal<bool>,
}

impl AppContext {
    pub fn provide() -> Self {
        let ctx = Self {
            token: use_signal(|| None),
            profile: use_signal(|| None),
            sync_status: use_signal(SyncFreshnessStatus::default),
            unread_count: use_signal(|| 0_i64),
            ws_state: use_signal(|| WsConnState::Disconnected),
            active_tab: use_signal(|| NavTab::Dashboard),
            selected_wo_id: use_signal(|| None),
            wo_filter: use_signal(WoFilterParams::default),
            notif_batch_filter: use_signal(|| None),
            active_toast: use_signal(|| None),
            toast_seq: use_signal(|| 0_u64),
            data_revision: use_signal(|| 0_u64),
            clock_tick: use_signal(|| 0_u64),
            bootstrapping: use_signal(|| true),
        };
        use_context_provider(|| ctx);
        ctx
    }

    pub fn set_authenticated(
        mut self,
        access_token: String,
        profile: ControllerProfile,
        sync_status: Option<SyncFreshnessStatus>,
        unread_count: Option<i64>,
    ) {
        self.token.set(Some(access_token));
        self.profile.set(Some(profile));
        if let Some(st) = sync_status {
            self.sync_status.set(st);
        }
        if let Some(cnt) = unread_count {
            self.unread_count.set(cnt);
        }
        self.active_tab.set(NavTab::Dashboard);
        self.selected_wo_id.set(None);
        self.bootstrapping.set(false);
    }

    pub fn clear_session(mut self) {
        self.token.set(None);
        self.profile.set(None);
        self.unread_count.set(0);
        self.ws_state.set(WsConnState::Disconnected);
        self.active_tab.set(NavTab::Dashboard);
        self.selected_wo_id.set(None);
        self.wo_filter.set(WoFilterParams::default());
        self.notif_batch_filter.set(None);
        self.active_toast.set(None);
        self.bootstrapping.set(false);
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn next_toast_seq(mut self) -> u64 {
        let next = *self.toast_seq.read() + 1;
        self.toast_seq.set(next);
        next
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn bump_data_revision(mut self) {
        let next = *self.data_revision.read() + 1;
        self.data_revision.set(next);
    }

    pub fn open_wo_detail(mut self, task_id: i64) {
        self.selected_wo_id.set(Some(task_id));
        self.active_tab.set(NavTab::WorkOrders);
    }

    pub fn open_wo_list_with_filter(mut self, filter: WoFilterParams) {
        self.selected_wo_id.set(None);
        self.wo_filter.set(filter);
        self.active_tab.set(NavTab::WorkOrders);
    }

    pub fn open_notifications_batch(mut self, batch_id: String) {
        self.selected_wo_id.set(None);
        self.notif_batch_filter.set(Some(batch_id));
        self.active_tab.set(NavTab::Notifications);
    }
}
