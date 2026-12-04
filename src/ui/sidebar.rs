use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{
    nav::{self, Route},
    ui,
};

const WIDTH: f32 = 240.0;

/// The shell's always-visible navigation column.
pub fn sidebar() -> impl IntoElement {
    view()
        .w(px(WIDTH))
        .flex_shrink_0()
        .border_r_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(
            view()
                .w(px(WIDTH))
                .flex_col()
                .gap_1()
                .px_3()
                .py_4()
                .child(sidebar_label("Library"))
                .child(sidebar_item(
                    "⌂",
                    "Home",
                    |in_new_tab| {
                        if in_new_tab {
                            nav::home_in_new_tab();
                        } else {
                            nav::home();
                        }
                    },
                    nav::active_is_home,
                ))
                .child(sidebar_item(
                    "▥",
                    "Charts",
                    |in_new_tab| nav::open_route(Route::Charts, in_new_tab),
                    || nav::active_route_is(&Route::Charts),
                )),
        )
}

fn sidebar_item(
    icon: &'static str,
    label: &'static str,
    on_press: impl Fn(bool) + Clone + 'static,
    selected: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    ui::new_tab_trigger(
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .w_full()
            .h_10()
            .px_3()
            .rounded_md()
            .text_color(move || theme().sidebar_foreground)
            .bg(move || {
                if selected() {
                    theme().sidebar_accent
                } else {
                    theme().sidebar
                }
            })
            .hover(|style| style.bg(move || theme().sidebar_accent))
            .active(|style| style.bg(move || theme().sidebar_accent))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(text(icon).w(px(20.0)).text_center())
            .child(text(label).text_sm()),
        label,
        on_press,
    )
}

fn sidebar_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || theme().muted_foreground)
        .px_3()
        .pb_2()
}
