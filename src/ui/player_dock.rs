use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::ui;

pub fn player_dock() -> impl IntoElement {
    view()
        .h(px(76.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .px_5()
        .border_t_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .min_w(px(150.0))
                .child(
                    view()
                        .size(px(40.0))
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .bg(move || theme().muted)
                        .child(text("♫").text_color(move || theme().muted_foreground)),
                )
                .child(
                    view()
                        .gap_1()
                        .child(
                            text("Nothing playing")
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(ui::body("Select a track to play")),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_4()
                .child(player_button("⏮", "Previous track"))
                .child(player_button("▶", "Play"))
                .child(player_button("⏭", "Next track")),
        )
        .child(
            view()
                .w(px(180.0))
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .child(ui::body("Playback unavailable")),
        )
}

fn player_button(glyph: &'static str, label: &'static str) -> impl IntoElement {
    button()
        .disabled(true)
        .accessibility_label(label)
        .on_press(|| {})
        .size(px(34.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .text_color(move || theme().foreground)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(ui::motion::PRESS_STRONG_OPACITY))
        .disabled_style(|style| style.opacity(0.45))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .focus_visible(ui::focus_ring)
        .child(text(glyph))
}
