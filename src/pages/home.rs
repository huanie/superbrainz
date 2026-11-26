use nsh_base::{nav_page, theme};
use nsh_core::{element::Screen, prelude::*};

use crate::ui;

pub fn home() -> Screen {
    nav_page().title("Discover").child(ui::page_scroll(
        960.0,
        view()
            .gap_8()
            .child(text("Discover").text_3xl().font_weight(FontWeight::SEMIBOLD))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .gap_6()
                    .child(
                        view()
                            .w(px(640.0))
                            .max_w(px(640.0))
                            .min_w(px(320.0))
                            .gap_3()
                            .child(section_heading("News"))
                            .child(section_empty("No news available yet.")),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(240.0))
                            .gap_3()
                            .child(section_heading("Recommendations"))
                            .child(section_empty("No recommendations yet.")),
                    ),
            ),
    ))
}

fn section_heading(label: &'static str) -> impl IntoElement {
    text(label).text_xl().font_weight(FontWeight::SEMIBOLD)
}

fn section_empty(label: &'static str) -> impl IntoElement {
    view()
        .mt_4()
        .border_t_1()
        .border_color(move || theme().border)
        .pt_4()
        .child(ui::body(label))
}
