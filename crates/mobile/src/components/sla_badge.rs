use chrono::Utc;
use dioxus::prelude::*;
use shared::SlaDisplayState;

use crate::state::AppContext;

/// Proactive SLA Badge with local live countdown (recalculates every 60s via `AppContext.clock_tick`).
/// Follows PRD §5.4 visual hierarchy:
/// - `OverTime` -> red confirmed pill
/// - `PotentialOverTime` -> orange pulsing warning pill (waiting for next TeleOWS batch)
/// - `Countdown` (<60m amber, >=60m emerald) -> `Sisa Xj Ym`
/// - `Normal` -> subtle slate pill
#[component]
pub fn SlaBadge(
    stage_code: String,
    sla_status: Option<String>,
    sla_target_at_utc: Option<String>,
    date_deadline_utc: Option<String>,
) -> Element {
    let ctx = use_context::<AppContext>();
    // Subscribe to 60s minute clock tick so countdown auto-updates without polling server
    let _tick = *ctx.clock_tick.read();

    let state = SlaDisplayState::compute(
        &stage_code,
        sla_status.as_deref(),
        sla_target_at_utc.as_deref(),
        date_deadline_utc.as_deref(),
        Utc::now(),
    );
    let label = state.short_label();

    let (pill_cls, prefix) = match state {
        SlaDisplayState::OverTime { .. } => (
            "bg-red-100 text-red-700 border-red-200 font-bold",
            "🔴",
        ),
        SlaDisplayState::PotentialOverTime { .. } => (
            "bg-orange-100 text-orange-800 border-orange-300 font-bold animate-pulse",
            "⚠",
        ),
        SlaDisplayState::Countdown { remaining_minutes } if remaining_minutes < 60 => (
            "bg-amber-100 text-amber-800 border-amber-200 font-semibold",
            "⏱",
        ),
        SlaDisplayState::Countdown { .. } => (
            "bg-emerald-100 text-emerald-800 border-emerald-200 font-semibold",
            "⏱",
        ),
        SlaDisplayState::Normal => (
            "bg-slate-100 text-slate-600 border-slate-200 font-medium",
            "✓",
        ),
    };

    rsx! {
        span {
            class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full border text-[10px] leading-tight whitespace-nowrap {pill_cls}",
            span { "{prefix}" }
            span { "{label}" }
        }
    }
}
