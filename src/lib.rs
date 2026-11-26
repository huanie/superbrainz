//! MusicBrainz catalog browser, written entirely in Rust.

mod db;
mod features;
mod nav;
mod pages;
mod shell;
mod ui;

use nsh_base::theme;
use nsh_core::prelude::*;

#[native_module("superbrainz/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    view()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(shell::shell())
}
