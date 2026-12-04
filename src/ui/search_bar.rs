use nsh_base::{SelectItem, button, theme};
use nsh_core::prelude::*;

use crate::{
    features::{
        catalog::{
            countries,
            types::{DateFilter, Filters, Target},
        },
        non_empty,
    },
    nav::{self, Route},
    ui,
};

/// Equal-width left and right zones keep the search cluster at true center.
const SIDE_WIDTH: f32 = 200.0;
const LOGO: ImageAsset = asset!("logo.svg");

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

    let genre_items: Vec<SelectItem> = crate::features::catalog::genres::names()
        .lines()
        .map(|g| SelectItem::new(g, g))
        .collect();
    let country_items: Vec<SelectItem> = countries::all()
        .map(|(code, name)| SelectItem::new(code, name))
        .collect();

    let submit = move || {
        let query = draft.with_untracked(|s| s.trim().to_owned());
        let selected_target = target.get_untracked();
        let supports_date = supports_filter(selected_target, "date");
        let from = supports_date
            .then(|| date_from.with_untracked(|s| non_empty(s)))
            .flatten();
        let to = supports_date
            .then(|| date_to.with_untracked(|s| non_empty(s)))
            .flatten();
        let filters = Filters {
            artist: artist.with_untracked(|s| non_empty(s)),
            release: supports_filter(selected_target, "release")
                .then(|| release.with_untracked(|s| non_empty(s)))
                .flatten(),
            recording: supports_filter(selected_target, "recording")
                .then(|| recording.with_untracked(|s| non_empty(s)))
                .flatten(),
            r#type: supports_filter(selected_target, "type")
                .then(|| release_type.with_untracked(|s| non_empty(s)))
                .flatten(),
            status: supports_filter(selected_target, "status")
                .then(|| status.with_untracked(|s| non_empty(s)))
                .flatten(),
            country: supports_filter(selected_target, "country")
                .then(|| country.with_untracked(|s| non_empty(s)))
                .flatten(),
            date: (from.is_some() || to.is_some()).then_some(DateFilter { from, to }),
            isrc: supports_filter(selected_target, "isrc")
                .then(|| isrc.with_untracked(|s| non_empty(s)))
                .flatten(),
            tag: genre.with_untracked(|s| non_empty(s)),
        };
        if !query.is_empty() || !filters.is_empty() {
            nav::open(Route::Search(
                query,
                selected_target,
                Box::new(filters),
            ));
        }
    };

    let active_filter_count = move || {
        filter_signals
            .iter()
            .filter(|f| f.with(|v| !v.trim().is_empty()))
            .count()
    };
    let has_filters = move || active_filter_count() > 0;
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
        .items_stretch()
        .border_b_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .child(brand())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_center()
                .gap_3()
                .px_3()
                .py_2()
                .child(history_controls())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .max_w(px(720.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    ui::text_input(draft, "Search artists, releases, tracks")
                        .on_submit(move |_: &str| submit())
                        .h_9()
                        .px_3()
                        .flex_1()
                        .min_w(px(220.0))
                        .max_w(px(480.0))
                        .text_sm()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|style| style.border_color(move || theme().ring)),
                )
                .child(ui::search_target(target))
                .child(
                    ui::styled_popover()
                        .trigger(
                            button()
                                .accessibility_label(move || {
                                    let count = active_filter_count();
                                    if count == 0 {
                                        SharedString::from("Search filters")
                                    } else {
                                        SharedString::from(format!("Search filters ({count} active)"))
                                    }
                                })
                                .selected(has_filters)
                                .px_3()
                                .py_2()
                                .rounded(move || theme().radius)
                                .border_1()
                                .border_color(move || {
                                    if has_filters() {
                                        theme().ring
                                    } else {
                                        theme().border
                                    }
                                })
                                .bg(move || {
                                    if has_filters() {
                                        theme().accent
                                    } else {
                                        theme().background
                                    }
                                })
                                .hover(|style| style.bg(move || theme().accent))
                                .transition_colors()
                                .duration(ui::motion::FAST_MS)
                                .focus_visible(ui::focus_ring)
                                .child(
                                    text(move || {
                                        let count = active_filter_count();
                                        if count == 0 {
                                            SharedString::from("Filters")
                                        } else {
                                            SharedString::from(format!("Filters ({count})"))
                                        }
                                    })
                                    .tabular_nums()
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            view()
                                .w(px(480.0))
                                .max_w(px(600.0))
                                .gap_3()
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
                                .child(when(
                                    move || {
                                        let current = target.get();
                                        supports_filter(current, "release")
                                            || supports_filter(current, "recording")
                                    },
                                    move || {
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_3()
                                            .child(when(
                                                move || supports_filter(target.get(), "release"),
                                                move || filter_field("Release", release, "Any release"),
                                            ))
                                            .child(when(
                                                move || supports_filter(target.get(), "recording"),
                                                move || filter_field("Track", recording, "Any track"),
                                            ))
                                    },
                                ))
                                .child(when(
                                    move || {
                                        let current = target.get();
                                        supports_filter(current, "country")
                                            || supports_filter(current, "type")
                                    },
                                    move || {
                                        let country_items = country_items.clone();
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_3()
                                            .child(when(
                                                move || supports_filter(target.get(), "country"),
                                                move || {
                                                    ui::filter_searchable_select(
                                                        "Country",
                                                        country,
                                                        "Any country",
                                                        country_items.clone(),
                                                    )
                                                },
                                            ))
                                            .child(when(
                                                move || supports_filter(target.get(), "type"),
                                                move || {
                                                    ui::filter_select(
                                                        "Type",
                                                        release_type,
                                                        "Any type",
                                                        TYPE_OPTIONS,
                                                    )
                                                },
                                            ))
                                    },
                                ))
                                .child(when(
                                    move || {
                                        let current = target.get();
                                        supports_filter(current, "status")
                                            || supports_filter(current, "isrc")
                                    },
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
                                .child(when(
                                    move || supports_filter(target.get(), "date"),
                                    move || date_range(date_from, date_to),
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
                                            ui::ghost_button("Clear filters", clear_filters)
                                        })),
                                ),
                        ),
                )
                .child(ui::primary_button("Search", submit)),
        )
        .child(
            view()
                .w(px(SIDE_WIDTH))
                .flex_shrink_0()
                .flex_row()
                .justify_end()
                .child(ui::accounts::accounts_button()),
        ),
        )
}

fn history_controls() -> impl IntoElement {
    view()
        .w(px(SIDE_WIDTH))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1()
        .child(ui::toolbar_icon_button(
            "←",
            "Go back",
            || !nav::can_go_back(),
            nav::go_back,
        ))
        .child(ui::toolbar_icon_button(
            "→",
            "Go forward",
            || !nav::can_go_forward(),
            nav::go_forward,
        ))
}

/// Logo mark and wordmark in a sidebar-width cell; returns the active tab to Home.
fn brand() -> impl IntoElement {
    view()
        .w(px(240.0))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .px_3()
        .border_r_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(
        ui::new_tab_trigger(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .h_9()
                .px_2()
                .rounded(move || theme().radius)
                .hover(|style| style.bg(move || theme().accent))
                .active(|style| style.opacity(ui::motion::PRESS_SUBTLE_OPACITY))
                .transition_colors()
                .duration(ui::motion::FAST_MS)
                .focus_visible(ui::focus_ring)
                .child(svg(LOGO).size(px(24.0)))
                .child(
                    text("SuperBrainz")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
            "SuperBrainz home",
            |in_new_tab| {
                if in_new_tab {
                    nav::home_in_new_tab();
                } else {
                    nav::home();
                }
            },
        ),
    )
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
            ui::text_input(value, placeholder)
                .h_9()
                .w_full()
                .px_3()
                .text_sm()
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
                "release" | "type" | "status" | "country" | "date" | "recording" | "isrc"
            )
            | (Release, "release" | "type" | "status" | "date")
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
                .child(ui::text_input(from, "From").h_9().flex_1().min_w(px(0.0)).px_3().text_sm())
                .child(view().h_9().border_l_1().border_color(move || theme().border))
                .child(ui::text_input(to, "To").h_9().flex_1().min_w(px(0.0)).px_3().text_sm()),
        )
        .child(ui::body("A year, or a year and month — 1971 or 1971-06."))
}
