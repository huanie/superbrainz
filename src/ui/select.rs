use std::collections::HashMap;

use nsh_base::{SelectElement, SelectEntry, SelectItem, select, theme};
use nsh_core::prelude::*;

use super::focus_ring;
use crate::features::catalog::types::Target;

fn styled_select() -> SelectElement {
    select()
        .offset(px(4.0))
        .popup_style(|style| {
            style
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_md()
        })
        .item_class("rounded-md focus:bg-accent selected:bg-accent")
        .render_item(|item: &SelectEntry| view().px_3().py_2().child(text(item.title.clone()).text_sm()))
}

fn select_trigger() -> View {
    view()
        .h_9()
        .flex_row()
        .items_center()
        .justify_between()
        .px_3()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .hover(|style| style.bg(move || theme().accent))
        .focus_visible(focus_ring)
}

fn filter_select_inner(
    label: &'static str,
    value: Signal<String>,
    placeholder: &'static str,
    items: Vec<SelectItem>,
    searchable: bool,
) -> impl IntoElement {
    let labels: HashMap<SharedString, SharedString> = items
        .iter()
        .map(|item| (item.value.clone(), item.title.clone()))
        .collect();
    let control = styled_select()
        .items(items)
        .cleanable(true)
        .value(move || {
            value.with(|selected| (!selected.is_empty()).then(|| SharedString::from(selected.clone())))
        })
        .on_change(move |selected: &Option<SharedString>| {
            value.set(selected.as_deref().unwrap_or_default().to_owned())
        })
        .accessibility_label(label)
        .trigger(
            select_trigger()
                .w_full()
                .gap_2()
                .child(
                    text(move || {
                        value.with(|selected| {
                            labels
                                .get(selected.as_str())
                                .cloned()
                                .unwrap_or_else(|| SharedString::from(placeholder))
                        })
                    })
                    .truncate()
                    .text_sm()
                    .text_color(move || {
                        if value.with(String::is_empty) {
                            theme().muted_foreground
                        } else {
                            theme().foreground
                        }
                    }),
                )
                .child(text("▾").text_color(move || theme().muted_foreground)),
        )
        .when(searchable, |control| {
            control
                .searchable(true)
                .search_placeholder(format!("Search {label}"))
                .search_accessibility_label(format!("Search {label}"))
                .placeholder(placeholder)
                .empty(text(format!("No {label} matches")))
        });
    view()
        .flex_1()
        .min_w(px(180.0))
        .gap_1()
        .child(text(label).text_xs().text_color(move || theme().muted_foreground))
        .child(control)
}

pub fn search_target(target: Signal<Target>) -> impl IntoElement {
    let label = move || match target.get() {
        Target::All => "All results",
        Target::Artist => "Artists",
        Target::Release => "Releases",
        Target::Recording => "Tracks",
    };
    styled_select()
        .items(vec![
            SelectItem::new("all", "All results"),
            SelectItem::new("artist", "Artists"),
            SelectItem::new("release", "Releases"),
            SelectItem::new("recording", "Tracks"),
        ])
        .value(move || {
            Some(SharedString::from(match target.get() {
                Target::All => "all",
                Target::Artist => "artist",
                Target::Release => "release",
                Target::Recording => "recording",
            }))
        })
        .on_change(move |next: &Option<SharedString>| {
            target.set(match next.as_deref() {
                Some("artist") => Target::Artist,
                Some("release") => Target::Release,
                Some("recording") => Target::Recording,
                _ => Target::All,
            })
        })
        .accessibility_label("Show results as")
        .trigger(
            select_trigger()
                .min_w(px(140.0))
                .gap_3()
                .child(text(label).text_sm().text_color(move || theme().foreground))
                .child(text("▾").text_color(move || theme().muted_foreground)),
        )
}

pub fn filter_select(
    label: &'static str,
    value: Signal<String>,
    placeholder: &'static str,
    options: &'static [(&'static str, &'static str)],
) -> impl IntoElement {
    let items = options
        .iter()
        .map(|(v, title)| SelectItem::new(*v, *title))
        .collect();
    filter_select_inner(label, value, placeholder, items, false)
}

pub fn filter_searchable_select(
    label: &'static str,
    value: Signal<String>,
    placeholder: &'static str,
    items: Vec<SelectItem>,
) -> impl IntoElement {
    filter_select_inner(label, value, placeholder, items, true)
}
