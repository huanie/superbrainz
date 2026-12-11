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
        .child(ui::playlist_dialog::playlist_dialog_host())
        .child(ui::toast::toast_host())
}

fn register_tab_shortcuts() {
    on_key("mod+t", |_| nav::new_tab());
    on_key("mod+w", |_| nav::close_active_tab());
    if apple_keys() {
        on_key("mod+[", |_| nav::go_back());
        on_key("mod+]", |_| nav::go_forward());
    } else {
        on_key("alt+left", |_| nav::go_back());
        on_key("alt+right", |_| nav::go_forward());
    }
    on_key("shift+mod+[", |_| nav::step_tab(-1));
    on_key("shift+mod+]", |_| nav::step_tab(1));
    on_key("shift+ctrl+tab", |_| nav::step_tab(-1));
    on_key("ctrl+tab", |_| nav::step_tab(1));
    on_key("ctrl+pageup", |_| nav::step_tab(-1));
    on_key("ctrl+pagedown", |_| nav::step_tab(1));
    for idx in 0..9 {
        let key = format!("mod+{}", idx + 1);
        on_key(&key, move |_| nav::select_tab_index(idx));
    }
}

fn render_tab_panel(tab_id: SharedString) -> AnyElement {
    let stack_id = tab_id.clone();
    nav_stack()
        .flex_1()
        .child(each(
            move || nav::tab_stack(&stack_id),
            |entry: &nav::HistoryEntry| entry.id,
            move |entry, index| {
                let screen = match entry.get_untracked().route {
                    Route::Home => pages::home(),
                    Route::Charts => pages::charts(),
                    Route::Imported => pages::imported(),
                    Route::Playlist(id) => pages::playlist_detail(tab_id.clone(), id),
                    Route::AllSongs => pages::all_songs(tab_id.clone()),
                    Route::Search(query, target, filters) => {
                        pages::search(tab_id.clone(), query, target, *filters)
                    }
                    Route::Artist(id) => pages::artist(tab_id.clone(), id),
                    Route::Release(id) => pages::release(tab_id.clone(), id, false),
                    Route::ReleaseGroup(id) => pages::release(tab_id.clone(), id, true),
                };
                let tab_id = tab_id.clone();
                screen.on_dismiss(move || nav::dismiss_tab_entry(&tab_id, index.get_untracked()))
            },
        ))
        .into_element()
}
