use nsh_base::{nav_stack, theme};
use nsh_core::prelude::*;

use crate::{
    nav::{self, Route},
    pages, ui,
};

pub fn shell() -> impl IntoElement {
    register_tab_shortcuts();
    view()
        .flex_1()
        .flex_col()
        .bg(move || theme().background)
        .child(ui::search_bar::search_bar())
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_row()
                .child(ui::sidebar::sidebar())
                .child(ui::tabs::workspace_tabs(render_tab_panel)),
        )
        .child(ui::player_dock::player_dock())
}

fn register_tab_shortcuts() {
    on_key("mod+t", |_| nav::new_tab());
    on_key("mod+w", |_| nav::close_active_tab());
    on_key("shift+mod+[", |_| nav::step_tab(-1));
    on_key("shift+mod+]", |_| nav::step_tab(1));
    for idx in 0..9 {
        let key = format!("mod+{}", idx + 1);
        on_key(&key, move |_| nav::select_tab_index(idx));
    }
}

fn render_tab_panel(tab_id: SharedString) -> AnyElement {
    let stack_id = tab_id.clone();
    nav_stack()
        .flex_1()
        .child(pages::home())
        .child(each(
            move || nav::tab_stack(&stack_id),
            |route: &Route| route.clone(),
            move |route, index| {
                let screen = match route.get_untracked() {
                    Route::Charts => pages::charts(),
                    Route::Search(query, target, filters) => {
                        pages::search(query, target, *filters)
                    }
                    Route::Artist(id) => pages::artist(id),
                    Route::Release(id) => pages::release(id, false),
                    Route::ReleaseGroup(id) => pages::release(id, true),
                };
                let tab_id = tab_id.clone();
                screen.on_dismiss(move || nav::truncate_tab(&tab_id, index.get_untracked()))
            },
        ))
        .into_element()
}
