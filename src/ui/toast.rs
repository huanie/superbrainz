//! App-level bottom-right toast stack overlay backed by `nsh_base::toast`.

use std::time::Duration;

use nsh_base::{
    Anchor, ToastManager, ToastMotion, ToastOptions, ToastStackState, ToastTransitionStatus,
    button, theme, toast, toast_stack,
};
use nsh_core::{prelude::*, time::now};

use crate::ui;

const AUTO_DISMISS_SECS: u64 = 4;
const MAX_VISIBLE_TOASTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Loading,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastData {
    pub message: SharedString,
    pub kind: ToastKind,
}

impl ToastData {
    fn new(message: impl Into<SharedString>, kind: ToastKind) -> Self {
        Self {
            message: message.into(),
            kind,
        }
    }
}

#[derive(Clone)]
struct ToastHub {
    next_id: u64,
    manager: ToastManager<u64, ToastData>,
    shown: Vec<(u64, ToastData, ToastTransitionStatus)>,
}

impl Default for ToastHub {
    fn default() -> Self {
        Self {
            next_id: 1,
            manager: ToastManager::new(ToastMotion::sonner()),
            shown: Vec::new(),
        }
    }
}

impl ToastHub {
    fn sync_shown(&mut self) {
        self.shown = self
            .manager
            .visible(MAX_VISIBLE_TOASTS)
            .map(|(id, data, status)| (*id, data.clone(), status))
            .collect();
    }
}

fn hub() -> Signal<ToastHub> {
    global::<ToastHub>()
}

/// Pushes a persistent loading toast and returns its ID for later replacement.
pub fn show_loading(message: impl Into<SharedString>) -> u64 {
    let data = ToastData::new(message, ToastKind::Loading);
    let mut allocated = 0_u64;
    hub().update(|h| {
        allocated = h.next_id;
        h.next_id = h.next_id.saturating_add(1);
        h.manager
            .push(allocated, data, ToastOptions::timeout(None), now());
        h.sync_shown();
    });
    allocated
}

/// Replaces a loading toast (or inserts a new one) with a success message that auto-dismisses.
pub fn finish_success(id: u64, message: impl Into<SharedString>) {
    let data = ToastData::new(message, ToastKind::Success);
    hub().update(|h| {
        h.manager.push(
            id,
            data,
            ToastOptions::timeout(Some(Duration::from_secs(AUTO_DISMISS_SECS))),
            now(),
        );
        h.sync_shown();
    });
}

/// Replaces a loading toast (or inserts a new one) with an error message that auto-dismisses.
pub fn finish_error(id: u64, message: impl Into<SharedString>) {
    let data = ToastData::new(message, ToastKind::Error);
    hub().update(|h| {
        h.manager.push(
            id,
            data,
            ToastOptions::timeout(Some(Duration::from_secs(AUTO_DISMISS_SECS))),
            now(),
        );
        h.sync_shown();
    });
}

/// Shows a standalone success toast.
pub fn show_success(message: impl Into<SharedString>) {
    let data = ToastData::new(message, ToastKind::Success);
    hub().update(|h| {
        let id = h.next_id;
        h.next_id = h.next_id.saturating_add(1);
        h.manager.push(
            id,
            data,
            ToastOptions::timeout(Some(Duration::from_secs(AUTO_DISMISS_SECS))),
            now(),
        );
        h.sync_shown();
    });
}

/// Shows a standalone error toast.
pub fn show_error(message: impl Into<SharedString>) {
    let data = ToastData::new(message, ToastKind::Error);
    hub().update(|h| {
        let id = h.next_id;
        h.next_id = h.next_id.saturating_add(1);
        h.manager.push(
            id,
            data,
            ToastOptions::timeout(Some(Duration::from_secs(AUTO_DISMISS_SECS))),
            now(),
        );
        h.sync_shown();
    });
}

fn dismiss(id: u64) {
    hub().update(|h| {
        if h.manager.dismiss(&id, now()) {
            h.sync_shown();
        }
    });
}

fn dismiss_newest() {
    hub().update(|h| {
        let newest = h
            .manager
            .iter()
            .rev()
            .find(|(_, _, status)| *status != ToastTransitionStatus::Ending)
            .map(|(id, _, _)| *id);
        if let Some(id) = newest
            && h.manager.dismiss(&id, now())
        {
            h.sync_shown();
        }
    });
}

/// Mounts the app-level bottom-right toast overlay above `player_dock`.
pub fn toast_host() -> impl IntoElement {
    let stack_state = ToastStackState::new();
    set_interval(Duration::from_millis(50), move || {
        let expanded = untracked(|| stack_state.is_expanded());
        let needs_tick = hub().with_untracked(|h| !h.manager.is_empty());
        if !needs_tick {
            return;
        }
        hub().update(|h| {
            if h.manager.advance(now(), expanded).changed {
                h.sync_shown();
            }
        });
    });

    let shown = computed(move || hub().with(|h| h.shown.clone()));

    overlay()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(
            view()
                .absolute()
                .right(px(16.0))
                .bottom(px(92.0))
                .w(px(340.0))
                .pointer_events(PointerEvents::BoxNone)
                .child(
                    toast_stack()
                        .placement(Anchor::BottomRight)
                        .state(stack_state)
                        .w_full()
                        .on_cancel(dismiss_newest)
                        .child(each(
                            shown,
                            |(id, _, _)| *id,
                            move |item, _| toast_card(item),
                        )),
                ),
        )
}

fn toast_card(item: ReadSignal<(u64, ToastData, ToastTransitionStatus)>) -> impl IntoElement {
    let is_error = move || item.with(|(_, d, _)| d.kind == ToastKind::Error);
    let is_loading = move || item.with(|(_, d, _)| d.kind == ToastKind::Loading);

    let card = toast()
        .transition_status(move || item.with(|(_, _, status)| *status))
        .accessibility_label(move || Some(item.with(|(_, d, _)| d.message.clone())))
        .on_dismiss_request(move || {
            let id = item.with_untracked(|(id, _, _)| *id);
            dismiss(id);
        })
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3p5()
        .py_2p5()
        .rounded_lg()
        .border_1()
        .border_color(move || {
            if is_error() {
                theme().destructive
            } else {
                theme().border
            }
        })
        .bg(move || theme().popover)
        .shadow_md()
        .when(!reduce_motion(), |t| {
            t.transition_all()
                .duration(ui::motion::FAST_MS)
                .starting_class("opacity-0 translate-y-2")
                .ending_class("opacity-0 scale-95")
        });

    card.child(
        view()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .gap_2()
            .child(when(is_loading, || {
                text("…")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            }))
            .child(
                text(move || item.with(|(_, d, _)| d.message.clone()))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if is_error() {
                            theme().destructive
                        } else {
                            theme().popover_foreground
                        }
                    }),
            ),
    )
    .child(
        button()
            .accessibility_label("Dismiss notification")
            .on_press(move || {
                let id = item.with_untracked(|(id, _, _)| *id);
                dismiss(id);
            })
            .size(px(20.0))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.opacity(ui::motion::PRESS_OPACITY))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(
                text("×")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            ),
    )
}
