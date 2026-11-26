use nsh_base::{nav_page, theme};
use nsh_core::{element::Screen, prelude::*};

use crate::ui;

pub fn charts() -> Screen {
    nav_page()
        .title("Charts")
        .header(
            view()
                .h(px(52.0))
                .flex_row()
                .items_center()
                .px_5()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text("Charts")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .gap_5()
                .p_6()
                .child(ui::heading("Charts"))
                .child(
                    ui::surface()
                        .p_5()
                        .gap_3()
                        .child(
                            text("Charts are not available yet")
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(ui::body(
                            "Chart sources and ranking policies are still undecided.",
                        )),
                ),
        )
}
