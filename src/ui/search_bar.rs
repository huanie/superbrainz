use nsh_base::{Input, SelectItem, button, input, popover, theme};
use nsh_core::prelude::*;

use crate::{
    features::catalog::{
        countries,
        types::{DateFilter, Filters, Target},
    },
    nav::{self, Route},
    ui,
};

const TYPE_OPTIONS: &[(&str, &str)] = &[
    ("album", "Album"),
    ("single", "Single"),
    ("ep", "EP"),
    ("broadcast", "Broadcast"),
    ("other", "Other"),
];
const STATUS_OPTIONS: &[(&str, &str)] = &[
    ("official", "Official"),
    ("promotion", "Promotion"),
    ("bootleg", "Bootleg"),
    ("pseudo-release", "Pseudo-Release"),
    ("withdrawn", "Withdrawn"),
    ("cancelled", "Cancelled"),
];

pub fn search_bar() -> impl IntoElement {
    let draft = signal(String::new());
    let [genre, country, artist, release, recording, release_type, status, isrc, date_from, date_to] =
        std::array::from_fn(|_| signal(String::new()));
    let filter_signals = [
        genre,
        country,
        artist,
        release,
        recording,
        release_type,
        status,
        isrc,
        date_from,
        date_to,
    ];
    let target = signal(Target::All);
    let advanced = signal(false);

    let genre_items: Vec<SelectItem> = crate::features::catalog::genres::names()
        .lines()
        .map(|g| SelectItem::new(g, g))
        .collect();
    let country_items: Vec<SelectItem> = countries::all()
        .map(|(code, name)| SelectItem::new(code, name))
        .collect();

    let submit = move || {
        let query = draft.with_untracked(|s| s.trim().to_owned());
        let from = date_from.with_untracked(|s| non_empty(s));
        let to = date_to.with_untracked(|s| non_empty(s));
        let filters = Filters {
            artist: artist.with_untracked(|s| non_empty(s)),
            release: release.with_untracked(|s| non_empty(s)),
            recording: recording.with_untracked(|s| non_empty(s)),
            r#type: release_type.with_untracked(|s| non_empty(s)),
            status: status.with_untracked(|s| non_empty(s)),
            country: country.with_untracked(|s| non_empty(s)),
            date: (from.is_some() || to.is_some()).then_some(DateFilter {
                from,
                to,
                ..Default::default()
            }),
            isrc: isrc.with_untracked(|s| non_empty(s)),
            tag: genre.with_untracked(|s| non_empty(s)),
            ..Default::default()
        };
        if !query.is_empty() || !filters.is_empty() {
            nav::open(Route::Search(
                query,
                target.get_untracked(),
                Box::new(filters),
            ));
        }
    };

    let has_filters = move || {
        filter_signals
            .iter()
            .any(|f| f.with(|v| !v.trim().is_empty()))
    };
    let clear_filters = move || {
        batch(|| {
            for f in filter_signals {
                f.set(String::new());
            }
        });
    };

    view()
        .min_h(px(60.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .px_5()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    styled_input(draft, "Search artists, releases, tracks")
                        .on_submit(move |_: &str| submit())
                        .caret_color(|| color(theme().primary))
                        .h_9()
                        .px_3()
                        .flex_1()
                        .min_w(px(220.0))
                        .max_w(px(320.0))
                        .text_sm()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|style| style.border_color(move || theme().ring)),
                )
                .child(ui::search_target(target))
                .child(
                    popover()
                        .offset(px(6.0))
                        .trigger(
                            button()
                                .accessibility_label("Search filters")
                                .px_3()
                                .py_2()
                                .rounded(move || theme().radius)
                                .border_1()
                                .border_color(move || theme().border)
                                .hover(|style| style.bg(move || theme().accent))
                                .focus_visible(ui::focus_ring)
                                .child(text("Filters").text_sm().text_color(move || theme().foreground)),
                        )
                        .child(
                            view()
                                .w(px(480.0))
                                .max_w(px(600.0))
                                .gap_3()
                                .rounded_lg()
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().popover)
                                .p_4()
                                .child(
                                    text("Narrow results by")
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(filter_pair(
                                    ui::filter_searchable_select("Genre", genre, "Any genre", genre_items),
                                    filter_field("Artist", artist, "Any artist"),
                                ))
                                .child(filter_pair(
                                    filter_field("Release", release, "Any release"),
                                    filter_field("Track", recording, "Any track"),
                                ))
                                .child(filter_pair(
                                    ui::filter_searchable_select(
                                        "Country",
                                        country,
                                        "Any country",
                                        country_items,
                                    ),
                                    ui::filter_select("Type", release_type, "Any type", TYPE_OPTIONS),
                                ))
                                .child(when(
                                    move || supports_filter(target.get(), "date"),
                                    move || date_range(date_from, date_to),
                                ))
                                .child(
                                    button()
                                        .on_press(move || advanced.update(|open| *open = !*open))
                                        .accessibility_label("Toggle more search filters")
                                        .w_full()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .border_t_1()
                                        .border_color(move || theme().border)
                                        .py_2()
                                        .child(text(move || if advanced.get() { "⌃" } else { "⌄" }))
                                        .child(
                                            text("More filters")
                                                .text_sm()
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(when(
                                    move || advanced.get(),
                                    move || {
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_3()
                                            .child(when(
                                                move || supports_filter(target.get(), "status"),
                                                move || {
                                                    ui::filter_select(
                                                        "Status",
                                                        status,
                                                        "Any status",
                                                        STATUS_OPTIONS,
                                                    )
                                                },
                                            ))
                                            .child(when(
                                                move || supports_filter(target.get(), "isrc"),
                                                move || filter_field("ISRC", isrc, "Any ISRC"),
                                            ))
                                    },
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .border_t_1()
                                        .border_color(move || theme().border)
                                        .pt_3()
                                        .child(ui::body("Filters apply with your next search."))
                                        .child(when(has_filters, move || {
                                            button().on_press(clear_filters).px_2().py_1().child(
                                                text("Clear filters")
                                                    .text_xs()
                                                    .text_color(move || theme().foreground),
                                            )
                                        })),
                                ),
                        ),
                )
                .child(ui::action("Search", submit)),
        )
        .child(ui::accounts::accounts_button())
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn styled_input(value: Signal<String>, placeholder: &'static str) -> Input {
    input()
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .text_color(move || theme().foreground)
}

fn filter_field(
    label: &'static str,
    value: Signal<String>,
    placeholder: &'static str,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(180.0))
        .gap_1()
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            styled_input(value, placeholder)
                .h_8()
                .w_full()
                .px_2()
                .text_xs()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().input)
                .focus(|style| style.border_color(move || theme().ring)),
        )
}

fn supports_filter(target: Target, filter: &str) -> bool {
    use Target::*;
    matches!(
        (target, filter),
        (_, "artist" | "tag")
            | (Artist, "country")
            | (
                All,
                "release" | "type" | "status" | "country" | "date" | "recording"
            )
            | (Release, "release" | "type" | "date")
            | (
                Recording,
                "release" | "recording" | "type" | "status" | "country" | "date" | "isrc"
            )
    )
}

fn filter_pair(left: impl IntoElement, right: impl IntoElement) -> impl IntoElement {
    view().flex_row().gap_3().child(left).child(right)
}

fn date_range(from: Signal<String>, to: Signal<String>) -> impl IntoElement {
    view()
        .w_full()
        .gap_1()
        .child(
            text("Released")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().input)
                .child(styled_input(from, "From").h_9().flex_1().min_w(px(0.0)).px_3().text_sm())
                .child(view().h_9().border_l_1().border_color(move || theme().border))
                .child(styled_input(to, "To").h_9().flex_1().min_w(px(0.0)).px_3().text_sm()),
        )
        .child(ui::body("A year, or a year and month — 1971 or 1971-06."))
}
