use nsh_base::{nav_page, theme};
use nsh_core::prelude::*;

use crate::ui;

pub fn charts() -> NavPage {
    nav_page().title("Charts").child(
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
