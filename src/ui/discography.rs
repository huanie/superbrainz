use std::collections::HashMap;

use nsh_base::theme;
use nsh_core::{element::ScrollEvent, prelude::*};

use super::{
    focus_ring, motion, new_tab_trigger_without_context_menu,
    playlist_menu::{self, AlbumMenuTarget},
    pluralize, reactive_cover, surface,
};
use crate::{
    features::catalog::types::{ReleaseGroupItem, ReleaseGroupReviewSummary},
    nav::Route,
};

pub const DISCOGRAPHY_ROW_HEIGHT: f32 = 72.0;
pub const DISCOGRAPHY_VISIBLE_ROWS: usize = 5;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ReviewSummaryState {
    #[default]
    Loading,
    Loaded(ReleaseGroupReviewSummary),
    Error,
}

pub fn format_review_count(count: usize) -> SharedString {
    pluralize(count, "review", "reviews")
}

pub fn format_rating_count(count: usize) -> SharedString {
    pluralize(count, "rating", "ratings")
}

pub fn format_rating_value(rating: f64) -> SharedString {
    SharedString::from(format!("★ {rating:.1}"))
}

pub fn format_rating_a11y(rating: f64) -> SharedString {
    SharedString::from(format!("Average rating {rating:.1} out of 5"))
}

pub fn section_heading(
    title: &'static str,
    releases: Memo<Vec<ReleaseGroupItem>>,
    subheading: bool,
) -> impl IntoElement {
    let heading = text(move || SharedString::from(format!("{title} ({})", releases.with(Vec::len))))
        .role(AccessibilityRole::Header)
        .tabular_nums()
        .font_weight(FontWeight::SEMIBOLD);
    if subheading {
        heading.text_sm()
    } else {
        heading.text_lg()
    }
}

pub fn discography_section(
    title: &'static str,
    releases: Memo<Vec<ReleaseGroupItem>>,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    subheading: bool,
    on_open: impl Fn(String, bool) + Clone + 'static,
    on_scroll_range: impl Fn(usize, usize) + Clone + 'static,
) -> impl IntoElement {
    let max_height = DISCOGRAPHY_VISIBLE_ROWS as f32 * DISCOGRAPHY_ROW_HEIGHT;
    let open_rg_id = signal(None::<SharedString>);
    let hover_star = signal(None::<u8>);
    let last_range = stored(None::<(usize, usize)>);

    view()
        .gap_3()
        .child(section_heading(title, releases, subheading))
        .child(
            surface().overflow_hidden().child(
                scroll()
                    .w_full()
                    .max_h(px(max_height))
                    .label(format!("{title} list"))
                    .on_scroll(move |event: &ScrollEvent| {
                        let total = releases.with_untracked(Vec::len);
                        let offset_y = f32::from(event.offset.y).max(0.0);
                        let viewport_h = f32::from(event.size.height);
                        let visible_rows = if viewport_h > 0.0 {
                            (viewport_h / DISCOGRAPHY_ROW_HEIGHT).ceil() as usize
                        } else {
                            DISCOGRAPHY_VISIBLE_ROWS
                        };
                        let first = (offset_y / DISCOGRAPHY_ROW_HEIGHT).floor() as usize;
                        let last = (first + visible_rows).min(total);
                        if last_range.with(|prev| *prev == Some((first, last))) {
                            return;
                        }
                        last_range.replace(Some((first, last)));
                        on_scroll_range(first, last);
                    })
                    .child(
                        virtual_list(
                            move || releases.with(Vec::len),
                            move |at| {
                                let on_open = on_open.clone();
                                let item = computed(move || {
                                    releases.with(|list| list.get(at.index()).cloned())
                                });
                            let rg_id = computed(move || {
                                item.with(|r| {
                                    r.as_ref()
                                        .map(|r| SharedString::from(r.id.clone()))
                                        .unwrap_or_default()
                                })
                            });
                            let title = computed(move || {
                                item.with(|r| {
                                    r.as_ref()
                                        .map(|r| SharedString::from(r.title.clone()))
                                        .unwrap_or_default()
                                })
                            });
                            let cover_url = computed(move || {
                                item.with(|r| {
                                    r.as_ref()
                                        .map(|r| SharedString::from(r.cover_art_url.clone()))
                                        .unwrap_or_default()
                                })
                            });
                            let date = computed(move || {
                                item.with(|r| {
                                    r.as_ref()
                                        .and_then(|r| r.first_release_date.clone())
                                        .map(SharedString::from)
                                        .unwrap_or_else(|| SharedString::from("Date unknown"))
                                })
                            });
                            let state = computed(move || {
                                item.with(|r| {
                                    r.as_ref()
                                        .and_then(|r| {
                                            summaries.with(|map| map.get(&r.id).cloned())
                                        })
                                        .unwrap_or_default()
                                })
                            });

                            let menu_key = computed(move || {
                                let id = rg_id.get();
                                (!id.is_empty()).then(|| SharedString::from(format!("discog:{id}")))
                            });
                            let is_menu_open = move || {
                                menu_key
                                    .get()
                                    .is_some_and(|k| playlist_menu::is_menu_open(k.as_ref()))
                            };
                            let open_row_menu = move |at: Point<Points>| {
                                let info = item.with_untracked(|r| {
                                    r.as_ref().map(|r| (r.id.clone(), r.title.clone()))
                                });
                                if let Some((id, album_title)) = info {
                                    let key = SharedString::from(format!("discog:{id}"));
                                    playlist_menu::open_album_menu(
                                        AlbumMenuTarget::ReleaseGroup {
                                            rg_id: id.clone(),
                                            title: album_title,
                                        },
                                        Some(Route::ReleaseGroup(id)),
                                        Some(key),
                                        at,
                                    );
                                }
                            };

                            view()
                                .w_full()
                                .h(px(DISCOGRAPHY_ROW_HEIGHT))
                                .flex_row()
                                .items_center()
                                .group()
                                .style_when(
                                    move || at.index() > 0,
                                    |row| row.border_t_1().border_color(move || theme().border),
                                )
                                .style_when(is_menu_open, |s| s.bg(move || theme().accent))
                                .hover(|style| style.bg(move || theme().accent))
                                .active(|style| style.bg(move || theme().muted))
                                .transition_colors()
                                .duration(motion::FAST_MS)
                                .on_context_menu(move |event: &ContextMenuEvent| {
                                    open_row_menu(event.page_position);
                                })
                                .child(
                                    view().flex_1().min_w(px(0.0)).h_full().child(
                                        new_tab_trigger_without_context_menu(
                                            view()
                                                .w_full()
                                                .h_full()
                                                .pl_4()
                                                .pr_2()
                                                .py_3()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_4()
                                                .rounded_md()
                                                .focus_visible(focus_ring)
                                                .child(
                                                    view()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_3()
                                                        .child(reactive_cover(
                                                            move || cover_url.get(),
                                                            move || title.get(),
                                                            48.0,
                                                        ))
                                                        .child(
                                                            view()
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .gap_1()
                                                                .child(
                                                                    text(move || title.get())
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_sm()
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        ),
                                                                )
                                                                .child(
                                                                    text(move || date.get())
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_xs()
                                                                        .text_color(move || {
                                                                            theme()
                                                                                .muted_foreground
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(review_stats_lanes(state)),
                                            move || SharedString::from(format!("Open {}", title.get())),
                                            move |in_new_tab| {
                                                if let Some(id) = item.with_untracked(|r| {
                                                    r.as_ref().map(|r| r.id.clone())
                                                }) {
                                                    on_open(id, in_new_tab);
                                                }
                                            },
                                        ),
                                    ),
                                )
                                .child(
                                    view()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .pr_3()
                                        .child(super::rating::discography_rating_button(
                                            move || rg_id.get(),
                                            move || title.get(),
                                            open_rg_id,
                                            hover_star,
                                        ))
                                        .child(playlist_menu::row_more_button(
                                            move || menu_key.get(),
                                            move || {
                                                SharedString::from(format!(
                                                    "More actions for {}",
                                                    title.get()
                                                ))
                                            },
                                            open_row_menu,
                                        )),
                                )
                        })
                        .viewport(ListViewport::Parent)
                        .keys(move || {
                            releases.with(|list| list.iter().map(|r| r.id.clone()).collect::<Vec<_>>())
                        })
                        .estimated_item_size(px(DISCOGRAPHY_ROW_HEIGHT)),
                    ),
            ),
        )
}

fn review_stats_lanes(state: Memo<ReviewSummaryState>) -> impl IntoElement {
    let rating_text = move || {
        state.with(|s| match s {
            ReviewSummaryState::Loading => SharedString::from("…"),
            ReviewSummaryState::Error => SharedString::from("—"),
            ReviewSummaryState::Loaded(summary) => summary
                .average_rating
                .as_ref()
                .map_or_else(|| SharedString::from("—"), |avg| format_rating_value(avg.rating)),
        })
    };
    let rating_a11y = move || {
        state.with(|s| match s {
            ReviewSummaryState::Loaded(summary) => summary.average_rating.as_ref().map_or_else(
                || SharedString::from("No average rating"),
                |avg| format_rating_a11y(avg.rating),
            ),
            ReviewSummaryState::Loading => SharedString::from("Loading rating"),
            ReviewSummaryState::Error => SharedString::from("Rating unavailable"),
        })
    };
    let has_rating = move || {
        state.with(|s| {
            matches!(
                s,
                ReviewSummaryState::Loaded(summary) if summary.average_rating.is_some()
            )
        })
    };

    let rating_count_text = move || {
        state.with(|s| match s {
            ReviewSummaryState::Loading => SharedString::from("…"),
            ReviewSummaryState::Error => SharedString::from("—"),
            ReviewSummaryState::Loaded(summary) => {
                format_rating_count(summary.average_rating.as_ref().map_or(0, |avg| avg.count))
            }
        })
    };

    let review_count_text = move || {
        state.with(|s| match s {
            ReviewSummaryState::Loading => SharedString::from("…"),
            ReviewSummaryState::Error => SharedString::from("—"),
            ReviewSummaryState::Loaded(summary) => format_review_count(summary.count),
        })
    };

    view()
        .flex_shrink_0()
        .flex_row()
        .items_baseline()
        .gap_4()
        .child(
            view().w(px(56.0)).flex_row().justify_end().child(
                text(rating_text)
                    .label(rating_a11y)
                    .tabular_nums()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if has_rating() {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            ),
        )
        .child(
            view().w(px(80.0)).flex_row().justify_end().child(
                text(rating_count_text)
                    .tabular_nums()
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            ),
        )
        .child(
            view().w(px(88.0)).flex_row().justify_end().child(
                text(review_count_text)
                    .tabular_nums()
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            ),
        )
}
