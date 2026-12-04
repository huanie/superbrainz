use std::rc::Rc;

use nsh_base::{
    button,
    dock::{DockAreaEvent, DockAreaLayout, DockPanel, DockTab, dock_area},
    theme,
};
use nsh_core::{
    element::desktop::{MenuItem, popup_menu_at},
    prelude::*,
};

use crate::{nav, ui};

const TAB_WIDTH: f32 = 180.0;
const TAB_BAR_HEIGHT: f32 = 36.0;
const TAB_INNER_HEIGHT: f32 = TAB_BAR_HEIGHT - 1.0;

/// Main workspace tab area backed directly by `nsh_base::dock_area()`.
pub fn workspace_tabs(
    render_panel: impl Fn(SharedString) -> AnyElement + 'static,
) -> impl IntoElement {
    let render_panel = Rc::new(render_panel);

    dock_area()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .compact(false)
        .layout(move || Some(nav::dock_layout()))
        .on_layout_change(|layout: &DockAreaLayout| {
            nav::apply_dock_layout(layout.clone());
        })
        .on_panel_active_change(|event: &DockAreaEvent| {
            if let DockAreaEvent::PanelActiveChange(panel, true) = event {
                nav::set_active_tab(panel.as_str());
            }
        })
        .group_style(|style| style.bg(move || theme().background))
        .tab_bar_style(|style| {
            style
                .flex_row()
                .items_stretch()
                .h(px(TAB_BAR_HEIGHT))
                .flex_shrink_0()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
        })
        .tab_style(|style| style.h(px(TAB_INNER_HEIGHT)).flex_shrink_0())
        .content_style(|style| style.bg(move || theme().background))
        .handle_style(|style| {
            style
                .bg(move || theme().border)
                .group_hover(|s| s.bg(move || theme().ring))
                .group_active(|s| s.bg(move || theme().ring))
        })
        .drop_indicator_style(|style| {
            style
                .rounded_md()
                .border_2()
                .border_color(move || theme().ring)
                .bg(move || theme().ring.opacity(0.14))
        })
        .render_panel(move |panel: &DockPanel| render_panel(panel.id.key().clone()))
        .render_tab(|tab: &DockTab| render_tab_item(tab.clone()))
        .render_toolbar(|tab: &DockTab| render_new_tab_button(tab.group))
        .render_drag_preview(|tab: &DockTab| render_drag_preview(tab.panel.key().clone()))
}

fn render_drag_preview(id: SharedString) -> impl IntoElement {
    view()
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
            text(move || nav::tab_title(&id))
                .flex_1()
                .min_w(px(0.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground)
                .truncate(),
        )
}

fn render_new_tab_button(group_id: u64) -> impl IntoElement {
    view()
        .h_full()
        .flex_row()
        .items_stretch()
        .justify_end()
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
                        .on_press(move || nav::new_tab_in_group(group_id))
                        .accessibility_label("New tab")
                        .size(px(28.0))
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .hover(|style| style.bg(move || theme().accent))
                        .active(|style| style.opacity(ui::motion::PRESS_STRONG_OPACITY))
                        .transition_colors()
                        .duration(ui::motion::FAST_MS)
                        .focus_visible(ui::focus_ring)
                        .child(text("+").text_sm()),
                ),
        )
}

fn render_tab_item(tab: DockTab) -> impl IntoElement {
    let id = tab.panel.key().clone();
    let group_id = tab.group;
    let is_group_active = tab.active;
    let focus_id = id.clone();
    let press_id = id.clone();
    let title_id = id.clone();
    let close_id = id.clone();
    let middle_close_id = id.clone();
    let menu_close_id = id;
    let is_focused = computed(move || nav::active_tab_id() == focus_id);
    let menu_items = vec![
        MenuItem::new("New Tab").on_select(move || nav::new_tab_in_group(group_id)),
        MenuItem::new("Close Tab").on_select(move || nav::close_tab(&menu_close_id)),
    ];

    view()
        .on_press_down(move || nav::set_active_tab(&press_id))
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Middle) {
                nav::close_tab(&middle_close_id);
            }
        })
        .on_context_menu(move |event: &ContextMenuEvent| {
            let items = menu_items.clone();
            let pos = event.page_position;
            spawn(async move {
                let _ = popup_menu_at(items, pos).await;
            });
        })
        .relative()
        .w(px(TAB_WIDTH))
        .h(px(TAB_INNER_HEIGHT))
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .border_r_1()
        .border_color(move || theme().border)
        .bg(move || {
            if is_group_active {
                theme().accent
            } else {
                theme().background
            }
        })
        .hover(|style| style.bg(move || theme().accent))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .child(
            text(move || nav::tab_title(&title_id))
                .flex_1()
                .min_w(px(0.0))
                .text_xs()
                .when(is_group_active, |s| s.font_weight(FontWeight::SEMIBOLD))
                .text_color(move || {
                    if is_group_active {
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
                .active(|style| style.opacity(ui::motion::REFRESH_DIM_OPACITY))
                .transition_colors()
                .duration(ui::motion::FAST_MS)
                .focus_visible(ui::focus_ring)
                .child(
                    text("×")
                        .text_xs()
                        .text_color(move || {
                            if is_group_active {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(when(
            move || is_group_active,
            move || {
                view()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.0))
                    .pointer_events(PointerEvents::None)
                    .bg(move || {
                        if is_focused.get() {
                            theme().primary
                        } else {
                            theme().muted_foreground.opacity(0.4)
                        }
                    })
            },
        ))
}
