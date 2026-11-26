use nsh_base::{PopoverEvent, button, popover, theme};
use nsh_core::{
    geometry::{Bounds, Point, Points},
    prelude::*,
};

use crate::{nav, ui};

const TAB_WIDTH: f32 = 180.0;
const TAB_BAR_HEIGHT: f32 = 36.0;
const SCROLL_BUTTON_WIDTH: f32 = 28.0;
const DRAG_SLOP: f32 = 6.0;

#[derive(Clone, Debug, PartialEq)]
struct TabDrag {
    id: SharedString,
    page_x: f32,
    page_y: f32,
    drop_index: usize,
}

#[derive(Clone, Copy)]
struct DragContext {
    strip_ref: ElementRef,
    strip_page_x: Signal<f32>,
    scroll_x: Memo<f32>,
    dragging: Signal<Option<TabDrag>>,
}

impl DragContext {
    fn refresh_strip_origin(self) {
        let strip_ref = self.strip_ref;
        let strip_page_x = self.strip_page_x;
        spawn(async move {
            if let Some(m) = strip_ref.measure().await {
                strip_page_x.set(m.page.x.0);
            }
        });
    }

    fn drop_index_for(self, page_x: f32) -> usize {
        let count = nav::tab_count();
        let content_x = (page_x - self.strip_page_x.get_untracked()) + self.scroll_x.get_untracked();
        ((content_x / TAB_WIDTH).round() as isize).clamp(0, count as isize) as usize
    }

    fn start(self, id: SharedString, page: Point<Points>) {
        self.refresh_strip_origin();
        let drop_index = self.drop_index_for(page.x.0);
        self.dragging.set(Some(TabDrag {
            id,
            page_x: page.x.0,
            page_y: page.y.0,
            drop_index,
        }));
    }

    fn move_to(self, page: Point<Points>) {
        let drop_index = self.drop_index_for(page.x.0);
        self.dragging.update(|state| {
            if let Some(drag) = state.as_mut() {
                drag.page_x = page.x.0;
                drag.page_y = page.y.0;
                drag.drop_index = drop_index;
            }
        });
    }

    fn finish(self) {
        if let Some(drag) = self.dragging.get_untracked() {
            self.dragging.set(None);
            nav::move_tab(&drag.id, drag.drop_index);
        }
    }

    fn cancel(self) {
        self.dragging.set(None);
    }
}

/// Main workspace tab strip with horizontal scrolling, edge overflow cues,
/// scroll buttons, an all-tabs overflow popover, drag-to-reorder, and mounted panel slots.
pub fn workspace_tabs(
    render_panel: impl Fn(SharedString) -> AnyElement + 'static,
) -> impl IntoElement {
    let strip_ref = element_ref();
    let bar_w = signal(0.0_f32);
    let strip_w = signal(0.0_f32);
    let strip_page_x = signal(0.0_f32);
    let scroll_x = signal(0.0_f32);
    let menu_open = signal(false);
    let dragging = signal(None::<TabDrag>);

    let overflows = computed(move || {
        let width = bar_w.get();
        if width <= 0.0 {
            return false;
        }
        let available = (width - TAB_BAR_HEIGHT).max(0.0);
        nav::tab_count() as f32 * TAB_WIDTH > available + 1.0
    });

    let max_scroll = computed(move || {
        let vw = strip_w.get();
        if vw <= 0.0 {
            return 0.0;
        }
        (nav::tab_count() as f32 * TAB_WIDTH - vw).max(0.0)
    });

    let clamped_scroll_x = computed(move || scroll_x.get().clamp(0.0, max_scroll.get()));
    let drag_cx = DragContext {
        strip_ref,
        strip_page_x,
        scroll_x: clamped_scroll_x,
        dragging,
    };
    let can_scroll_left = computed(move || clamped_scroll_x.get() > 1.0);
    let can_scroll_right = computed(move || max_scroll.get() - clamped_scroll_x.get() > 1.0);

    let hidden_count = computed(move || {
        let vw = strip_w.get();
        let count = nav::tab_count();
        if vw <= 0.0 || count == 0 {
            return 0;
        }
        let sx = clamped_scroll_x.get();
        (0..count)
            .filter(|&i| {
                let left = i as f32 * TAB_WIDTH;
                let right = left + TAB_WIDTH;
                left < sx - 1.0 || right > sx + vw + 1.0
            })
            .count()
    });

    let scroll_to_x = move |target: f32| {
        let clamped = target.clamp(0.0, max_scroll.get_untracked());
        scroll_x.set(clamped);
        strip_ref.scroll_to(Point::new(px(clamped), px(0.0)), !reduce_motion());
    };

    // Keep the active tab in view when tabs are added, closed, or switched via keyboard/popover.
    effect(move || {
        let active_index = nav::active_tab_index();
        let count = nav::tab_count();
        let vw = strip_w.get();
        if vw <= 0.0 || count == 0 {
            return;
        }
        let max_s = (count as f32 * TAB_WIDTH - vw).max(0.0);
        let prev = scroll_x.get_untracked();
        let mut target = prev.clamp(0.0, max_s);
        if let Some(index) = active_index {
            let tab_left = index as f32 * TAB_WIDTH;
            let tab_right = tab_left + TAB_WIDTH;
            if tab_left < target {
                target = tab_left;
            } else if tab_right > target + vw {
                target = (tab_right - vw).max(0.0);
            }
        }
        target = target.clamp(0.0, max_s);
        if (target - prev).abs() > 0.5 {
            scroll_x.set(target);
            strip_ref.scroll_to(Point::new(px(target), px(0.0)), !reduce_motion());
        }
    });

    // Close the overflow popover automatically if tabs no longer overflow.
    effect(move || {
        if !overflows.get() && menu_open.get_untracked() {
            menu_open.set(false);
        }
    });

    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .h(px(TAB_BAR_HEIGHT))
                .flex_shrink_0()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .on_layout(move |bounds: &Bounds<Points>| {
                    bar_w.set(bounds.size.width.0);
                })
                .child(when(
                    move || overflows.get(),
                    move || {
                        scroll_step_button(
                            "‹",
                            "Scroll tabs left",
                            can_scroll_left,
                            true,
                            move || scroll_to_x(clamped_scroll_x.get_untracked() - TAB_WIDTH),
                        )
                    },
                ))
                .child(
                    view()
                        .relative()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .overflow_hidden()
                        .child(
                            scroll()
                                .horizontal()
                                .scrollbar(false)
                                .flex_1()
                                .min_w(px(0.0))
                                .h_full()
                                .element_ref(&strip_ref)
                                .on_layout(move |bounds: &Bounds<Points>| {
                                    strip_w.set(bounds.size.width.0);
                                    drag_cx.refresh_strip_origin();
                                })
                                .on_scroll(move |event: &ScrollEvent| {
                                    scroll_x.set(event.offset.x.0.max(0.0));
                                })
                                .child(
                                    view()
                                        .relative()
                                        .role(AccessibilityRole::Tablist)
                                        .label("Open tabs")
                                        .flex_row()
                                        .items_center()
                                        .h_full()
                                        .child(each(
                                            nav::tab_ids,
                                            |id: &SharedString| id.clone(),
                                            move |id, _| render_tab_item(id.get_untracked(), drag_cx),
                                        ))
                                        .child(when(
                                            move || dragging.with(Option::is_some),
                                            move || {
                                                view()
                                                    .absolute()
                                                    .top_1()
                                                    .bottom_1()
                                                    .w(px(2.0))
                                                    .rounded_full()
                                                    .pointer_events(PointerEvents::None)
                                                    .bg(move || theme().ring)
                                                    .left(move || {
                                                        let slot = dragging.with(|d| {
                                                            d.as_ref().map_or(0, |d| d.drop_index)
                                                        });
                                                        px((slot as f32 * TAB_WIDTH - 1.0).max(0.0))
                                                    })
                                            },
                                        )),
                                ),
                        )
                        .child(when(
                            move || can_scroll_left.get(),
                            || edge_overflow_cue(true),
                        ))
                        .child(when(
                            move || can_scroll_right.get(),
                            || edge_overflow_cue(false),
                        )),
                )
                .child(when(
                    move || overflows.get(),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .h_full()
                            .flex_shrink_0()
                            .child(scroll_step_button(
                                "›",
                                "Scroll tabs right",
                                can_scroll_right,
                                false,
                                move || scroll_to_x(clamped_scroll_x.get_untracked() + TAB_WIDTH),
                            ))
                            .child(overflow_tabs_menu(menu_open, hidden_count))
                    },
                ))
                .child(
                    view()
                        .w(px(TAB_BAR_HEIGHT))
                        .h_full()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .border_l_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(
                            button()
                                .on_press(nav::new_tab)
                                .accessibility_label("New tab")
                                .size(px(28.0))
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .hover(|style| style.bg(move || theme().accent))
                                .active(|style| style.opacity(0.7))
                                .transition_colors()
                                .duration(ui::motion::FAST_MS)
                                .focus_visible(ui::focus_ring)
                                .child(text("+").text_sm()),
                        ),
                ),
        )
        .child(
            view()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .child(each(
                    nav::tab_ids,
                    |id: &SharedString| id.clone(),
                    move |id, _| {
                        let panel_id = id.get_untracked();
                        let shown_id = panel_id.clone();
                        view()
                            .absolute()
                            .inset_0()
                            .style_when(
                                move || nav::active_tab_id() != shown_id,
                                |style| style.invisible().pointer_events(PointerEvents::None),
                            )
                            .child(render_panel(panel_id))
                    },
                )),
        )
        .child(when(
            move || dragging.with(Option::is_some),
            move || {
                overlay()
                    .pointer_events(PointerEvents::None)
                    .focusable(false)
                    .left(move || {
                        px(dragging.with(|d| d.as_ref().map_or(0.0, |d| d.page_x))
                            - TAB_WIDTH * 0.5)
                    })
                    .top(move || {
                        px(dragging.with(|d| d.as_ref().map_or(0.0, |d| d.page_y))
                            - TAB_BAR_HEIGHT * 0.5)
                    })
                    .w(px(TAB_WIDTH))
                    .h(px(TAB_BAR_HEIGHT))
                    .flex_row()
                    .items_center()
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    .shadow_md()
                    .child(
                        text(move || {
                            dragging.with(|d| {
                                d.as_ref()
                                    .map(|d| nav::tab_title(&d.id))
                                    .unwrap_or_default()
                            })
                        })
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground)
                        .truncate(),
                    )
            },
        ))
}

fn edge_overflow_cue(left: bool) -> impl IntoElement {
    let base = view()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(3.0))
        .pointer_events(PointerEvents::None)
        .bg(move || theme().foreground.opacity(0.16));
    if left { base.left_0() } else { base.right_0() }
}

fn scroll_step_button(
    glyph: &'static str,
    label: &'static str,
    enabled: Memo<bool>,
    border_right: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let container = view()
        .w(px(SCROLL_BUTTON_WIDTH))
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .border_color(move || theme().border)
        .bg(move || theme().background);
    let container = if border_right {
        container.border_r_1()
    } else {
        container.border_l_1()
    };
    container.child(
        button()
            .on_press(on_press)
            .disabled(move || !enabled.get())
            .accessibility_label(label)
            .size(px(24.0))
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|style| style.bg(move || theme().accent))
            .active(|style| style.opacity(0.7))
            .disabled_style(|style| style.opacity(0.3))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(
                text(glyph)
                    .text_sm()
                    .text_color(move || theme().foreground),
            ),
    )
}

fn overflow_tabs_menu(menu_open: Signal<bool>, hidden_count: Memo<usize>) -> impl IntoElement {
    view()
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .px_1()
        .border_l_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .child(
            popover()
                .open(move || Some(menu_open.get()))
                .on_open_change(move |event: &PopoverEvent| {
                    if let PopoverEvent::OpenChange(open, _) = *event {
                        menu_open.set(open);
                    }
                })
                .align(Align::End)
                .offset(px(4.0))
                .trigger(
                    button()
                        .accessibility_label("All tabs")
                        .h(px(26.0))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded_md()
                        .bg(move || {
                            if menu_open.get() {
                                theme().accent
                            } else {
                                theme().muted
                            }
                        })
                        .hover(|style| style.bg(move || theme().accent))
                        .active(|style| style.opacity(0.75))
                        .transition_colors()
                        .duration(ui::motion::FAST_MS)
                        .focus_visible(ui::focus_ring)
                        .child(
                            text(move || {
                                let hidden = hidden_count.get();
                                if hidden > 0 {
                                    SharedString::from(format!("+{hidden}"))
                                } else {
                                    SharedString::from(format!("{}", nav::tab_count()))
                                }
                            })
                            .tabular_nums()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                        )
                        .child(
                            text("▾")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .w(px(240.0))
                        .rounded_lg()
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .shadow_md()
                        .p_1()
                        .child(
                            scroll().w_full().max_h(px(320.0)).child(
                                view().flex_col().gap_0p5().child(each(
                                    nav::tab_ids,
                                    |id: &SharedString| id.clone(),
                                    move |id, _| {
                                        render_overflow_menu_row(id.get_untracked(), menu_open)
                                    },
                                )),
                            ),
                        ),
                ),
        )
}

fn render_overflow_menu_row(id: SharedString, menu_open: Signal<bool>) -> impl IntoElement {
    let active_id = id.clone();
    let title_id = id.clone();
    let a11y_id = id.clone();
    let select_id = id.clone();
    let close_id = id;
    let is_active = computed(move || nav::active_tab_id() == active_id);

    view()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded_md()
        .px_2()
        .py_1()
        .bg(move || {
            if is_active.get() {
                theme().accent
            } else {
                theme().popover
            }
        })
        .hover(|style| style.bg(move || theme().accent))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .child(
            button()
                .on_press(move || {
                    nav::select_tab(&select_id);
                    menu_open.set(false);
                })
                .accessibility_label(move || {
                    Some(SharedString::from(format!(
                        "Switch to {}",
                        nav::tab_title(&a11y_id)
                    )))
                })
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .py_0p5()
                .focus_visible(ui::focus_ring)
                .child(
                    text(move || if is_active.get() { "•" } else { " " })
                        .w(px(10.0))
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(move || nav::tab_title(&title_id))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .style_when(move || is_active.get(), |s| s.font_weight(FontWeight::MEDIUM))
                        .text_color(move || {
                            if is_active.get() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        })
                        .truncate(),
                ),
        )
        .child(
            button()
                .on_press(move || nav::close_tab(&close_id))
                .accessibility_label("Close tab from list")
                .size(px(20.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded_sm()
                .hover(|style| style.bg(move || theme().muted))
                .active(|style| style.opacity(0.65))
                .transition_colors()
                .duration(ui::motion::FAST_MS)
                .child(
                    text("×")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

fn render_tab_item(id: SharedString, drag_cx: DragContext) -> impl IntoElement {
    let active_id = id.clone();
    let select_id = id.clone();
    let drag_id = id.clone();
    let drag_style_id = id.clone();
    let title_id = id.clone();
    let label_id = id.clone();
    let close_id = id.clone();
    let middle_close_id = id.clone();
    let menu_close_id = id;
    let is_active = computed(move || nav::active_tab_id() == active_id);

    ui::styled_context_menu(
        view()
            .role(AccessibilityRole::Tab)
            .label(move || SharedString::from(format!("Tab: {}", nav::tab_title(&label_id))))
            .accessibility_state(move || AccessibilityState {
                selected: is_active.get(),
                ..AccessibilityState::default()
            })
            .focusable(true)
            .on_press(move || nav::select_tab(&select_id))
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Middle) {
                    nav::close_tab(&middle_close_id);
                }
            })
            .claim_touches(TouchClaim::on_move().ask(move |request: &ClaimRequest| {
                if nav::tab_count() <= 1 {
                    return;
                }
                let moved = request.event.gesture.delta;
                if moved.x.0.hypot(moved.y.0) >= DRAG_SLOP {
                    request.claim();
                }
            }))
            .keep_touches(true)
            .on_responder_grant(move |e: &ResponderEvent| drag_cx.start(drag_id.clone(), e.page))
            .on_responder_move(move |e: &ResponderEvent| drag_cx.move_to(e.page))
            .on_responder_release(move |_: &ResponderEvent| drag_cx.finish())
            .on_responder_terminate(move |_: &ResponderEvent| drag_cx.cancel())
            .style_when(
                move || {
                    drag_cx
                        .dragging
                        .with(|d| d.as_ref().is_some_and(|d| d.id == drag_style_id))
                },
                |style| style.opacity(0.45),
            )
            .relative()
            .w(px(TAB_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .border_r_1()
            .border_color(move || theme().border)
            .bg(move || {
                if is_active.get() {
                    theme().accent
                } else {
                    theme().background
                }
            })
            .hover(|style| style.bg(move || theme().accent))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(
                text(move || nav::tab_title(&title_id))
                    .flex_1()
                    .min_w(px(0.0))
                    .text_xs()
                    .style_when(move || is_active.get(), |s| {
                        s.font_weight(FontWeight::SEMIBOLD)
                    })
                    .text_color(move || {
                        if is_active.get() {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    })
                    .truncate(),
            )
            .child(
                button()
                    .on_press(move || nav::close_tab(&close_id))
                    .accessibility_label("Close tab")
                    .size(px(20.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|style| style.bg(move || theme().muted))
                    .active(|style| style.opacity(0.65))
                    .transition_colors()
                    .duration(ui::motion::FAST_MS)
                    .child(
                        text("×")
                            .text_xs()
                            .text_color(move || {
                                if is_active.get() {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
            )
            .child(when(
                move || is_active.get(),
                || {
                    view()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .pointer_events(PointerEvents::None)
                        .bg(move || theme().primary)
                },
            )),
    )
    .child(ui::menu_action("New Tab", nav::new_tab))
    .child(ui::menu_action("Close Tab", move || {
        nav::close_tab(&menu_close_id)
    }))
}
