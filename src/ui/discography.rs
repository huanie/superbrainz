use std::collections::HashMap;

use nsh_base::theme;
use nsh_core::{element::ScrollEvent, prelude::*};

use super::{
    COVER_PREFETCH_MARGIN, ScrollViewport, focus_ring, lazy_cover, motion, new_tab_trigger,
    pluralize, surface,
};
use crate::features::catalog::types::{ReleaseGroupItem, ReleaseGroupReviewSummary};

pub const DISCOGRAPHY_ROW_HEIGHT: f32 = 72.0;
pub const DISCOGRAPHY_VISIBLE_ROWS: usize = 5;
pub const COVER_PREFETCH_ROWS: usize = 2;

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

pub fn section_heading(title: &str, count: usize, subheading: bool) -> impl IntoElement {
    let heading = text(format!("{title} ({count})"))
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
    releases: Vec<ReleaseGroupItem>,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    subheading: bool,
    outer_viewport: Option<ScrollViewport>,
    on_open: impl Fn(String, bool) + Clone + 'static,
    on_scroll_range: impl Fn(usize, usize) + Clone + 'static,
) -> impl IntoElement {
    let count = releases.len();
    let max_height = DISCOGRAPHY_VISIBLE_ROWS as f32 * DISCOGRAPHY_ROW_HEIGHT;
    let section_bounds = signal(None::<(f32, f32)>);
    let section_visible = computed(move || {
        outer_viewport.map_or(true, |vp| {
            vp.is_visible(section_bounds.get(), COVER_PREFETCH_MARGIN)
        })
    });
    let visible_range = signal((0_usize, DISCOGRAPHY_VISIBLE_ROWS.min(count)));

    view()
        .gap_3()
        .on_layout(move |bounds: &Bounds<Points>| {
            section_bounds.set(Some((bounds.origin.y.0, bounds.size.height.0)));
        })
        .child(section_heading(title, count, subheading))
        .child(
            surface().overflow_hidden().child(
                scroll()
                    .w_full()
                    .max_h(px(max_height))
                    .label(format!("{title} list"))
                    .on_scroll(move |event: &ScrollEvent| {
                        let offset_y = f32::from(event.offset.y).max(0.0);
                        let viewport_h = f32::from(event.size.height);
                        let visible_rows = if viewport_h > 0.0 {
                            (viewport_h / DISCOGRAPHY_ROW_HEIGHT).ceil() as usize
                        } else {
                            DISCOGRAPHY_VISIBLE_ROWS
                        };
                        let first = (offset_y / DISCOGRAPHY_ROW_HEIGHT).floor() as usize;
                        let last = (first + visible_rows).min(count);
                        visible_range.set((first, last));
                        on_scroll_range(first, last);
                    })
                    .child(view().w_full().children(releases.into_iter().enumerate().map(
                        move |(index, release)| {
                            let open_id = release.id.clone();
                            let on_open = on_open.clone();
                            let label = format!("Open {}", release.title);
                            new_tab_trigger(
                                discography_row(
                                    index,
                                    release,
                                    summaries,
                                    section_visible,
                                    visible_range,
                                ),
                                label,
                                move |in_new_tab| on_open(open_id.clone(), in_new_tab),
                            )
                        },
                    ))),
            ),
        )
}

fn discography_row(
    index: usize,
    release: ReleaseGroupItem,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    section_visible: Memo<bool>,
    visible_range: Signal<(usize, usize)>,
) -> View {
    let release_id = release.id;
    let state = computed(move || {
        summaries.with(|map| map.get(&release_id).cloned().unwrap_or_default())
    });

    view()
        .w_full()
        .h(px(DISCOGRAPHY_ROW_HEIGHT))
        .px_4()
        .py_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().muted))
        .transition_colors()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .when(index > 0, |row| {
            row.border_t_1().border_color(move || theme().border)
        })
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_3()
                .child(lazy_cover(
                    release.cover_art_url,
                    release.title.clone(),
                    48.0,
                    move || {
                        if !section_visible.get() {
                            return false;
                        }
                        let (first, last) = visible_range.get();
                        let start = first.saturating_sub(COVER_PREFETCH_ROWS);
                        let end = last.saturating_add(COVER_PREFETCH_ROWS);
                        index >= start && index < end
                    },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(
                            text(release.title)
                                .w_full()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            text(
                                release
                                    .first_release_date
                                    .map(SharedString::from)
                                    .unwrap_or_else(|| SharedString::from("Date unknown")),
                            )
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(review_stats_lanes(state))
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
            ReviewSummaryState::Loaded(summary) => summary
                .average_rating
                .as_ref()
                .map_or_else(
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
