//! MusicBrainz catalog browser, written entirely in Rust.

mod db;
mod features;
mod nav;
mod pages;
mod shell;
mod ui;

use nsh_base::theme;
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

#[native_module("superbrainz/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    registry.assets(assets!());
}

#[component]
pub fn App() -> impl IntoElement {
    effect(features::auth::restore_sessions);
    effect(features::ratings::sync_with_auth);
    effect(features::playlists::ensure_loaded);

    let content = || {
        view()
            .flex_1()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .child(shell::shell())
    };
    app_window()
        .id("main")
        .title("SuperBrainz")
        .default_size(size(px(1280.0), px(800.0)))
        .content(content)
}
