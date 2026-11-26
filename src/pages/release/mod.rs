use std::{future::Future, pin::Pin, sync::Arc};

use nsh_base::{nav_page, theme};
use nsh_core::{element::Screen, prelude::*};

use crate::{
    features::catalog::{
        self,
        types::{
            AverageRating, Disc, Edition, EditionsPage, ReleaseDetails, ReleaseResponse,
            ReviewSort, ReviewsResponse,
        },
    },
    nav::{self, Route},
    ui,
};

mod reviews;

use reviews::{
    REVIEWS_PAGE_SIZE, ReviewLoader, format_average_rating, format_average_rating_a11y,
    reviews_section,
};

type ReleaseFuture = Pin<Box<dyn Future<Output = Result<ReleaseResponse, String>> + 'static>>;
type ReleaseLoader = Arc<dyn Fn(String, bool) -> ReleaseFuture + Send + Sync>;
type EditionsFuture = Pin<Box<dyn Future<Output = Result<EditionsPage, String>> + 'static>>;
type EditionsLoader = Arc<dyn Fn(String, String, usize) -> EditionsFuture + Send + Sync>;
type GroupReviewFuture = Pin<Box<dyn Future<Output = Result<ReviewsResponse, String>> + 'static>>;
type GroupReviewLoader =
    Arc<dyn Fn(String, ReviewSort, usize, usize) -> GroupReviewFuture + Send + Sync>;

#[derive(Clone)]
struct EditionsState {
    items: Signal<Vec<Edition>>,
    total: Signal<usize>,
    offset: Signal<usize>,
    loading_more: Signal<bool>,
    exhausted: Signal<bool>,
    error: Signal<Option<String>>,
    load_more: Arc<dyn Fn() + Send + Sync>,
}

pub fn release(id: String, group: bool) -> Screen {
    let title = if group { "Release group" } else { "Release" };
    let route = if group {
        Route::ReleaseGroup(id.clone())
    } else {
        Route::Release(id.clone())
    };
    let release_loader: ReleaseLoader = Arc::new(|fetch_id, is_group| {
        Box::pin(catalog::release(fetch_id, is_group))
    });
    let editions_loader: EditionsLoader =
        Arc::new(|release_group_id, master_release_id, offset| {
            Box::pin(catalog::release_editions(
                release_group_id,
                master_release_id,
                offset,
            ))
        });
    let review_loader: GroupReviewLoader = Arc::new(|release_group_id, sort, limit, offset| {
        Box::pin(catalog::release_reviews(
            release_group_id,
            sort,
            limit,
            offset,
        ))
    });
    nav_page().title(title).child(ui::page_scroll(
        1152.0,
        release_view_with_loaders(
            id,
            group,
            title,
            Some(route),
            release_loader,
            editions_loader,
            review_loader,
        ),
    ))
}

fn edition_from_details(release: &ReleaseDetails, master_release_id: &str) -> Edition {
    Edition {
        id: release.id.clone(),
        title: release.title.clone(),
        status: release.status.clone(),
        date: release.date.clone(),
        country: release.country.clone(),
        format: release
            .discs
            .first()
            .and_then(|disc| disc.format.clone()),
        is_master: release.id == master_release_id,
    }
}

fn release_view_with_loaders(
    id: String,
    group: bool,
    title: &'static str,
    route: Option<Route>,
    release_loader: ReleaseLoader,
    editions_loader: EditionsLoader,
    review_loader: GroupReviewLoader,
) -> impl IntoElement {
    let target = signal((id.clone(), group));
    let data = resource(move || Some(target.get()), {
        let release_loader = Arc::clone(&release_loader);
        move |(fetch_id, is_group), _| release_loader(fetch_id, is_group)
    });
    if let Some(route) = route {
        effect(move || {
            if let Some(release_title) = data.with(|value| value.map(|r| r.release.title.clone())) {
                nav::set_route_title(route.clone(), release_title);
            }
        });
    }

    let release_group_id = computed(move || {
        data.with(|value| value.map(|response| response.release_group.id.clone()))
    });
    let master_release_id = signal(String::new());
    let editions_items = signal(Vec::<Edition>::new());
    let editions_total = signal(0_usize);
    let editions_offset = signal(0_usize);
    let editions_loading_more = signal(false);
    let editions_exhausted = signal(false);
    let editions_error = signal(None::<String>);
    let editions_task = stored(None::<Spawned<()>>);
    let editions_seeded_rg = stored(None::<String>);

    effect(move || {
        data.with(|value| {
            let Some(response) = value else {
                return;
            };
            let already_seeded = editions_seeded_rg
                .with(|rg| rg.as_deref() == Some(response.release_group.id.as_str()));
            if !already_seeded {
                let api_count = response.editions.len();
                let mut seeded = response.editions.clone();
                if !seeded.iter().any(|e| e.id == response.release.id) {
                    seeded.insert(
                        0,
                        edition_from_details(&response.release, &response.master_release_id),
                    );
                }
                let total = response.editions_total.max(api_count).max(seeded.len());
                editions_seeded_rg.replace(Some(response.release_group.id.clone()));
                batch(|| {
                    master_release_id.set(response.master_release_id.clone());
                    editions_items.set(seeded);
                    editions_total.set(total);
                    editions_offset.set(api_count);
                    editions_exhausted.set(api_count >= total);
                    editions_error.set(None);
                });
            } else {
                let current_id = &response.release.id;
                let has_current = editions_items
                    .with_untracked(|list| list.iter().any(|e| &e.id == current_id));
                if !has_current {
                    let pinned =
                        edition_from_details(&response.release, &response.master_release_id);
                    editions_items.update(|list| list.insert(0, pinned));
                }
            }
        });
    });

    let load_more_editions: Arc<dyn Fn() + Send + Sync> = {
        let editions_loader = Arc::clone(&editions_loader);
        Arc::new(move || {
            if editions_loading_more.get_untracked() || editions_exhausted.get_untracked() {
                return;
            }
            let offset = editions_offset.get_untracked();
            let total = editions_total.get_untracked();
            if offset >= total {
                editions_exhausted.set(true);
                return;
            }
            let Some(rg_id) = release_group_id.get_untracked() else {
                return;
            };
            let master_id = master_release_id.get_untracked();
            if let Some(task) = editions_task.replace(None) {
                task.cancel();
            }
            batch(|| {
                editions_loading_more.set(true);
                editions_error.set(None);
            });
            let future = editions_loader(rg_id, master_id, offset);
            let task = spawn(async move {
                match future.await {
                    Ok(page) => {
                        let page_len = page.editions.len();
                        let next_offset = offset + page_len;
                        let next_total = page.total.max(next_offset);
                        batch(|| {
                            editions_items.update(|list| {
                                for edition in page.editions {
                                    if !list.iter().any(|existing| existing.id == edition.id) {
                                        list.push(edition);
                                    }
                                }
                            });
                            editions_offset.set(next_offset);
                            editions_total.set(next_total);
                            if page_len == 0 || next_offset >= next_total {
                                editions_exhausted.set(true);
                            }
                            editions_loading_more.set(false);
                            editions_error.set(None);
                        });
                    }
                    Err(message) => {
                        batch(|| {
                            editions_error.set(Some(message));
                            editions_loading_more.set(false);
                        });
                    }
                }
            });
            editions_task.replace(Some(task));
        })
    };

    let editions_state = EditionsState {
        items: editions_items,
        total: editions_total,
        offset: editions_offset,
        loading_more: editions_loading_more,
        exhausted: editions_exhausted,
        error: editions_error,
        load_more: load_more_editions,
    };

    let sort = signal(ReviewSort::Popularity);
    let reviews_res = resource(
        move || release_group_id.get().map(|rg_id| (rg_id, sort.get())),
        {
            let review_loader = Arc::clone(&review_loader);
            move |(rg_id, current_sort), _info| {
                review_loader(rg_id, current_sort, REVIEWS_PAGE_SIZE, 0)
            }
        },
    );
    let headline_rating = computed(move || {
        if reviews_res.error().is_some() {
            return None;
        }
        reviews_res.with(|res| res.map(|data| data.average_rating.clone()))
    });
    let is_refreshing = move || data.state() == ResourceState::Refreshing;
    let select_edition: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |next_id: String| {
        if target.with_untracked(|(current_id, is_group)| !*is_group && current_id == &next_id) {
            return;
        }
        target.set((next_id, false));
    });

    view()
        .gap_8()
        .child(when(
            move || data.state() == ResourceState::Pending,
            move || ui::body(format!("Loading {} {id}…", title.to_lowercase())),
        ))
        .child(when(
            move || !data.loading() && data.error().is_some(),
            move || ui::error_text(move || data.error().unwrap_or_default()),
        ))
        .child(each(
            move || data.with(|value| value.cloned().into_iter().collect::<Vec<_>>()),
            |response| response.release.id.clone(),
            move |response, _| {
                release_body(
                    response.get_untracked(),
                    editions_state.clone(),
                    headline_rating,
                    is_refreshing,
                    Arc::clone(&select_edition),
                )
            },
        ))
        .child(when(
            move || release_group_id.with(Option::is_some),
            move || {
                let rg_id = release_group_id.get_untracked().unwrap();
                let rg_loader: ReviewLoader = {
                    let review_loader = Arc::clone(&review_loader);
                    Arc::new(move |sort, limit, offset| {
                        review_loader(rg_id.clone(), sort, limit, offset)
                    })
                };
                reviews_section(rg_loader, sort, reviews_res)
            },
        ))
}

#[cfg(test)]
fn release_content_with_loader(response: ReleaseResponse, loader: ReviewLoader) -> impl IntoElement {
    let sort = signal(ReviewSort::Popularity);
    let reviews_res = resource(move || Some(sort.get()), {
        let loader = Arc::clone(&loader);
        move |current_sort, _info| loader(current_sort, REVIEWS_PAGE_SIZE, 0)
    });
    let headline_rating = computed(move || {
        if reviews_res.error().is_some() {
            return None;
        }
        reviews_res.with(|res| res.map(|data| data.average_rating.clone()))
    });
    let select_edition: Arc<dyn Fn(String) + Send + Sync> = Arc::new(|_| {});
    let total = response.editions_total.max(response.editions.len());
    let editions_state = EditionsState {
        items: signal(response.editions.clone()),
        total: signal(total),
        offset: signal(response.editions.len()),
        loading_more: signal(false),
        exhausted: signal(response.editions.len() >= total),
        error: signal(None),
        load_more: Arc::new(|| {}),
    };

    view()
        .gap_8()
        .child(release_body(
            response,
            editions_state,
            headline_rating,
            || false,
            select_edition,
        ))
        .child(reviews_section(loader, sort, reviews_res))
}

fn release_body(
    response: ReleaseResponse,
    editions_state: EditionsState,
    headline_rating: Memo<Option<Option<AverageRating>>>,
    is_refreshing: impl Fn() -> bool + Copy + 'static,
    select_edition: Arc<dyn Fn(String) + Send + Sync>,
) -> impl IntoElement {
    let release = response.release;
    let date = release
        .date
        .as_deref()
        .or(response.release_group.first_release_date.as_deref())
        .unwrap_or("Date unknown");
    let kind = response
        .release_group
        .primary_type
        .as_deref()
        .unwrap_or("Release");
    let format = join_optional(
        release.discs.iter().map(|disc| disc.format.as_deref()),
        ", ",
    );
    let labels = release.labels.join(", ");
    let metadata = join_optional(
        [
            release.country.as_deref(),
            release.status.as_deref(),
            (!labels.is_empty()).then_some(labels.as_str()),
        ],
        " · ",
    );
    let barcode = release.barcode;
    let country = release.country;
    let discs = release.discs;
    let artists = release.artists;
    let credit = if artists.is_empty() {
        view().child(
            text(release.artist_credit)
                .text_lg()
                .text_color(move || theme().muted_foreground),
        )
    } else {
        view().flex_row().flex_wrap().children(artists.into_iter().map(|artist| {
            view()
                .flex_row()
                .child(ui::route_link(
                    Route::Artist(artist.id),
                    artist.name.clone(),
                    view().px_1().child(
                        text(artist.name)
                            .text_lg()
                            .text_color(move || theme().muted_foreground)
                            .hover(|style| style.text_color(move || theme().foreground)),
                    ),
                ))
                .child(
                    text(artist.joinphrase)
                        .text_lg()
                        .text_color(move || theme().muted_foreground),
                )
        }))
    };

    view()
        .gap_8()
        .style_when(is_refreshing, |style| style.opacity(0.7))
        .transition_opacity()
        .duration(ui::motion::FAST_MS)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_6()
                .border_b_1()
                .border_color(move || theme().border)
                .pb_7()
                .child(ui::cover(
                    release.cover_art_url.clone(),
                    release.title.clone(),
                    180.0,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(320.0))
                        .gap_2()
                        .child(
                            text(release.title.clone())
                                .text_3xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(credit)
                        .child(ui::body(format!(
                            "{kind}{} · {date}",
                            if response.release_group.secondary_types.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    " · {}",
                                    response.release_group.secondary_types.join(" · ")
                                )
                            }
                        )))
                        .child(ui::body(metadata))
                        .child(when(
                            move || headline_rating.with(Option::is_some),
                            move || {
                                text(move || {
                                    headline_rating.with(|state| {
                                        state
                                            .as_ref()
                                            .map(|avg| format_average_rating(avg.as_ref()))
                                            .unwrap_or_default()
                                    })
                                })
                                .label(move || {
                                    headline_rating.with(|state| {
                                        state
                                            .as_ref()
                                            .map(|avg| format_average_rating_a11y(avg.as_ref()))
                                            .unwrap_or_default()
                                    })
                                })
                                .tabular_nums()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground)
                            },
                        )),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_start()
                .gap_10()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(360.0))
                        .gap_3()
                        .child(tracklist(discs)),
                )
                .child(
                    view()
                        .w(px(260.0))
                        .flex_shrink_0()
                        .gap_8()
                        .child(release_details(barcode, country, format))
                        .child(editions(
                            editions_state,
                            release.id,
                            is_refreshing,
                            select_edition,
                        )),
                ),
        )
}

fn tracklist(discs: Vec<Disc>) -> impl IntoElement {
    let track_count = discs.iter().map(|disc| disc.tracks.len()).sum::<usize>();
    let multi_disc = discs.len() > 1;
    let duration = discs
        .iter()
        .flat_map(|disc| &disc.tracks)
        .filter_map(|track| track.length)
        .sum::<u64>();
    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_baseline()
                .justify_between()
                .gap_2()
                .child(text("Tracklist").text_xl().font_weight(FontWeight::SEMIBOLD))
                .child(ui::body(format!(
                    "{track_count} tracks · {}",
                    format_duration(duration)
                ))),
        )
        .children(discs.into_iter().map(move |disc| {
            let disc_position = disc.position.unwrap_or(1);
            let disc_title = disc.title;
            view()
                .gap_1()
                .child(multi_disc.then(|| {
                    text(disc_title.unwrap_or_else(|| format!("Disc {disc_position}")))
                        .py_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground)
                }))
                .children(disc.tracks.into_iter().map(|track| {
                    view()
                        .flex_row()
                        .items_baseline()
                        .gap_3()
                        .px_2()
                        .py_3()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .hover(|style| style.bg(move || theme().muted))
                        .child(
                            text(track.number.unwrap_or_default())
                                .w(px(32.0))
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(track.title)
                                .flex_1()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            text(track.length.map(format_duration).unwrap_or_default())
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                }))
        }))
        .child((track_count == 0).then(|| ui::body("No tracklist is available for this release.")))
}

fn release_details(
    barcode: Option<String>,
    country: Option<String>,
    format: String,
) -> impl IntoElement {
    view()
        .gap_3()
        .child(text("Release details").text_lg().font_weight(FontWeight::SEMIBOLD))
        .child(detail_row("Format", format))
        .child(barcode.map(|value| detail_row("Barcode", value)))
        .child(country.map(|value| detail_row("Country", value)))
}

fn detail_row(label: &'static str, value: String) -> impl IntoElement {
    view()
        .flex_row()
        .justify_between()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::body(label))
        .child(text(value).text_sm())
}

fn editions(
    state: EditionsState,
    current_id: String,
    is_refreshing: impl Fn() -> bool + Copy + 'static,
    select_edition: Arc<dyn Fn(String) + Send + Sync>,
) -> impl IntoElement {
    let items = state.items;
    let total = state.total;
    let offset = state.offset;
    let loading_more = state.loading_more;
    let exhausted = state.exhausted;
    let error = state.error;
    let load_more_for_btn = Arc::clone(&state.load_more);
    let load_more_for_retry = Arc::clone(&state.load_more);

    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_baseline()
                .justify_between()
                .gap_2()
                .child(
                    text(move || SharedString::from(format!("Editions ({})", total.get())))
                        .tabular_nums()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(when(is_refreshing, || {
                    text("Loading…")
                        .label("Loading selected edition")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                })),
        )
        .child(when(
            move || items.with(Vec::is_empty),
            || ui::body("No other editions found."),
        ))
        .child(
            scroll().max_h(px(320.0)).child(
                view().gap_1().child(each(
                    move || items.get(),
                    |edition| edition.id.clone(),
                    move |edition, _| {
                        let edition = edition.get_untracked();
                        let current = edition.id == current_id;
                        let metadata = join_optional(
                            [
                                edition.date.as_deref(),
                                edition.country.as_deref(),
                                edition.format.as_deref(),
                            ],
                            " · ",
                        );
                        if current {
                            let a11y_label = if metadata.is_empty() {
                                format!("Current edition: {}", edition.title)
                            } else {
                                format!("Current edition: {} ({metadata})", edition.title)
                            };
                            view()
                                .w_full()
                                .min_w(px(0.0))
                                .gap_1()
                                .px_2p5()
                                .py_2p5()
                                .rounded_md()
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().accent)
                                .label(a11y_label)
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            text(edition.title)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(ui::badge("Current")),
                                )
                                .child(
                                    text(if metadata.is_empty() {
                                        SharedString::from("Selected edition")
                                    } else {
                                        SharedString::from(metadata)
                                    })
                                    .w_full()
                                    .truncate()
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            let label = if metadata.is_empty() {
                                format!("Open edition {}", edition.title)
                            } else {
                                format!("Open edition {} ({metadata})", edition.title)
                            };
                            let edition_id = edition.id;
                            let select_edition = Arc::clone(&select_edition);
                            ui::new_tab_trigger(
                                view()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .items_start()
                                    .gap_1()
                                    .px_2p5()
                                    .py_2p5()
                                    .rounded_md()
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .hover(|style| style.bg(move || theme().muted))
                                    .transition_colors()
                                    .duration(ui::motion::FAST_MS)
                                    .focus_visible(ui::focus_ring)
                                    .child(
                                        text(edition.title)
                                            .w_full()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(
                                        text(metadata)
                                            .w_full()
                                            .truncate()
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                                label,
                                move |in_new_tab| {
                                    if in_new_tab {
                                        nav::open_in_new_tab(Route::Release(edition_id.clone()));
                                    } else {
                                        select_edition(edition_id.clone());
                                    }
                                },
                            )
                            .into_element()
                        }
                    },
                )),
            ),
        )
        .child(when(
            move || error.with(Option::is_some),
            move || {
                let on_retry = Arc::clone(&load_more_for_retry);
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(ui::error_text(move || error.get().unwrap_or_default()))
                    .child(
                        ui::ghost_button("Retry", move || on_retry())
                            .accessibility_label("Retry loading more editions"),
                    )
            },
        ))
        .child(when(
            move || !exhausted.get() && offset.get() < total.get(),
            move || {
                let on_load_more = Arc::clone(&load_more_for_btn);
                ui::secondary_button(
                    move || {
                        if loading_more.get() {
                            SharedString::from("Loading more…")
                        } else {
                            let shown = items.with(Vec::len);
                            let total_count = total.get();
                            SharedString::from(format!(
                                "Load more editions ({shown} of {total_count})"
                            ))
                        }
                    },
                    move || on_load_more(),
                )
                .w_full()
                .disabled(move || loading_more.get())
                .accessibility_label("Load more editions")
            },
        ))
}

fn format_duration(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn join_optional<'a>(parts: impl IntoIterator<Item = Option<&'a str>>, separator: &str) -> String {
    let mut result = String::new();
    let mut first = true;
    for part in parts.into_iter().flatten() {
        if !first {
            result.push_str(separator);
        }
        first = false;
        result.push_str(part);
    }
    result
}


#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use nsh_core::platform::Os;
    use nsh_engine::{Clock, EngineConfig, Environment, Root};
    use nsh_testing::Headless;

    use super::*;
    use crate::features::catalog::types::{AverageRating, ReviewsResponse};

    fn macos_environment() -> Environment {
        Environment {
            os: Os::MacOs,
            ..Environment::default()
        }
    }

    fn sample_release_response() -> ReleaseResponse {
        use crate::features::catalog::types::{ReleaseDetails, ReleaseGroupSummary};

        ReleaseResponse {
            release: ReleaseDetails {
                id: "rel-1".into(),
                title: "Test Album".into(),
                status: Some("Official".into()),
                date: Some("2020-01-01".into()),
                country: Some("US".into()),
                barcode: None,
                labels: vec!["Test Label".into()],
                artist_credit: "Test Artist".into(),
                artists: Vec::new(),
                discs: Vec::new(),
                cover_art_url: String::new(),
            },
            release_group: ReleaseGroupSummary {
                id: "rg-1".into(),
                title: "Test Album".into(),
                primary_type: Some("Album".into()),
                secondary_types: Vec::new(),
                first_release_date: Some("2020-01-01".into()),
                cover_art_url: String::new(),
            },
            editions: Vec::new(),
            editions_total: 0,
            master_release_id: "rel-1".into(),
        }
    }

    #[derive(Clone, Copy)]
    enum HeadlineScenario {
        WithRatings,
        ZeroRatings,
        Error,
    }

    static HEADLINE_SCENARIO: std::sync::Mutex<HeadlineScenario> =
        std::sync::Mutex::new(HeadlineScenario::WithRatings);

    #[component]
    fn ReleaseHeadlinePreview() -> impl IntoElement {
        let scenario = *HEADLINE_SCENARIO.lock().unwrap();
        let loader: ReviewLoader = Arc::new(move |_sort, _limit, _offset| {
            Box::pin(async move {
                timer(Duration::from_millis(20)).await;
                match scenario {
                    HeadlineScenario::WithRatings => Ok(ReviewsResponse {
                        count: 12,
                        limit: REVIEWS_PAGE_SIZE,
                        offset: 0,
                        average_rating: Some(AverageRating {
                            rating: 4.5,
                            count: 10,
                        }),
                        reviews: Vec::new(),
                    }),
                    HeadlineScenario::ZeroRatings => Ok(ReviewsResponse {
                        count: 0,
                        limit: REVIEWS_PAGE_SIZE,
                        offset: 0,
                        average_rating: None,
                        reviews: Vec::new(),
                    }),
                    HeadlineScenario::Error => Err("Reviews could not be loaded.".into()),
                }
            })
        });
        release_content_with_loader(sample_release_response(), loader)
    }

    #[test]
    fn release_headline_shows_rating_and_review_count_states() {
        *HEADLINE_SCENARIO.lock().unwrap() = HeadlineScenario::WithRatings;
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<ReleaseHeadlinePreview>())
        })
        .unwrap();

        // While loading: plain "Reviews" heading and no headline rating line.
        app.wait_for("Reviews").unwrap();
        assert!(!app.screen().shows("0/5 from 0 ratings"));

        app.run_for(Duration::from_millis(30)).unwrap();
        app.wait_for("4.5/5 from 10 ratings").unwrap();
        app.wait_for("12 Reviews").unwrap();

        // Zero ratings + zero written reviews.
        *HEADLINE_SCENARIO.lock().unwrap() = HeadlineScenario::ZeroRatings;
        let mut app_zero = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<ReleaseHeadlinePreview>())
        })
        .unwrap();
        app_zero.run_for(Duration::from_millis(30)).unwrap();
        app_zero.wait_for("0/5 from 0 ratings").unwrap();
        app_zero.wait_for("0 Reviews").unwrap();
        app_zero
            .wait_for("No written reviews for this release yet.")
            .unwrap();

        // Error state: plain "Reviews" heading and omitted headline rating.
        *HEADLINE_SCENARIO.lock().unwrap() = HeadlineScenario::Error;
        let mut app_err = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<ReleaseHeadlinePreview>())
        })
        .unwrap();
        app_err.run_for(Duration::from_millis(30)).unwrap();
        app_err.wait_for("Reviews could not be loaded.").unwrap();
        assert!(app_err.screen().shows("Reviews"));
        assert!(!app_err.screen().shows("0/5 from 0 ratings"));
    }

    static REVIEW_LOAD_COUNT: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    fn edition_response(id: &str) -> ReleaseResponse {
        use crate::features::catalog::types::{
            ReleaseDetails, ReleaseGroupSummary, Track,
        };

        let editions = vec![
            Edition {
                id: "rel-1".into(),
                title: "Test Album".into(),
                status: Some("Official".into()),
                date: Some("2020-01-01".into()),
                country: Some("US".into()),
                format: Some("CD".into()),
                is_master: true,
            },
            Edition {
                id: "rel-2".into(),
                title: "Test Album (Japan)".into(),
                status: Some("Official".into()),
                date: Some("2021-05-10".into()),
                country: Some("JP".into()),
                format: Some("Vinyl".into()),
                is_master: false,
            },
        ];

        let release = if id == "rel-2" {
            ReleaseDetails {
                id: "rel-2".into(),
                title: "Test Album (Japan)".into(),
                status: Some("Official".into()),
                date: Some("2021-05-10".into()),
                country: Some("JP".into()),
                barcode: Some("4988001234567".into()),
                labels: vec!["Japan Label".into()],
                artist_credit: "Test Artist".into(),
                artists: Vec::new(),
                discs: vec![Disc {
                    position: Some(1),
                    title: None,
                    format: Some("Vinyl".into()),
                    tracks: vec![Track {
                        id: "t-jp".into(),
                        recording_id: "rec-jp".into(),
                        position: Some(1),
                        number: Some("1".into()),
                        title: "Bonus Track".into(),
                        length: Some(210_000),
                    }],
                }],
                cover_art_url: String::new(),
            }
        } else {
            ReleaseDetails {
                id: "rel-1".into(),
                title: "Test Album".into(),
                status: Some("Official".into()),
                date: Some("2020-01-01".into()),
                country: Some("US".into()),
                barcode: Some("0123456789012".into()),
                labels: vec!["US Label".into()],
                artist_credit: "Test Artist".into(),
                artists: Vec::new(),
                discs: vec![Disc {
                    position: Some(1),
                    title: None,
                    format: Some("CD".into()),
                    tracks: vec![Track {
                        id: "t-us".into(),
                        recording_id: "rec-us".into(),
                        position: Some(1),
                        number: Some("1".into()),
                        title: "Opening Track".into(),
                        length: Some(180_000),
                    }],
                }],
                cover_art_url: String::new(),
            }
        };

        ReleaseResponse {
            release,
            release_group: ReleaseGroupSummary {
                id: "rg-1".into(),
                title: "Test Album".into(),
                primary_type: Some("Album".into()),
                secondary_types: Vec::new(),
                first_release_date: Some("2020-01-01".into()),
                cover_art_url: String::new(),
            },
            editions,
            editions_total: 3,
            master_release_id: "rel-1".into(),
        }
    }

    #[component]
    fn EditionSwitchPreview() -> impl IntoElement {
        use crate::features::catalog::types::ReviewItem;

        let release_loader: ReleaseLoader = Arc::new(|fetch_id, _is_group| {
            Box::pin(async move { Ok(edition_response(&fetch_id)) })
        });
        let editions_loader: EditionsLoader = Arc::new(|_rg_id, _master_id, offset| {
            Box::pin(async move {
                Ok(EditionsPage {
                    editions: vec![Edition {
                        id: "rel-3".into(),
                        title: "Test Album (Deluxe)".into(),
                        status: Some("Official".into()),
                        date: Some("2022-03-01".into()),
                        country: Some("GB".into()),
                        format: Some("2×CD".into()),
                        is_master: false,
                    }],
                    total: 3,
                    offset,
                })
            })
        });
        let review_loader: GroupReviewLoader = Arc::new(|_rg_id, sort, _limit, offset| {
            REVIEW_LOAD_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                let author = match sort {
                    ReviewSort::Popularity => "Popular Critic",
                    ReviewSort::PublishedOn => "Newest Critic",
                };
                Ok(ReviewsResponse {
                    count: 1,
                    limit: REVIEWS_PAGE_SIZE,
                    offset,
                    average_rating: Some(AverageRating {
                        rating: 4.5,
                        count: 10,
                    }),
                    reviews: vec![ReviewItem {
                        id: format!("rev-{author}"),
                        author: author.into(),
                        rating: Some(5),
                        published_on: Some("2024-01-01".into()),
                        text: "Shared release group review.".into(),
                        source: None,
                        source_url: None,
                        positive_votes: 2,
                        negative_votes: 0,
                    }],
                })
            })
        });

        release_view_with_loaders(
            "rel-1".into(),
            false,
            "Release",
            None,
            release_loader,
            editions_loader,
            review_loader,
        )
    }

    #[test]
    fn switching_edition_updates_current_edition_without_refetching_reviews() {
        use std::sync::atomic::Ordering;

        REVIEW_LOAD_COUNT.store(0, Ordering::SeqCst);
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(900.0)),
            environment: macos_environment(),
            ..EngineConfig::new(Root::of::<EditionSwitchPreview>())
        })
        .unwrap();

        // Initial edition + reviews loaded; total shows 3 with Load more button.
        app.wait_for("Opening Track").unwrap();
        app.wait_for("0123456789012").unwrap();
        app.wait_for("Editions (3)").unwrap();
        app.wait_for("Current").unwrap();
        app.wait_for("Load more editions (2 of 3)").unwrap();
        app.wait_for("Popular Critic").unwrap();
        assert_eq!(REVIEW_LOAD_COUNT.load(Ordering::SeqCst), 1);

        // Load second page of editions on demand.
        app.press("Load more editions").unwrap();
        app.wait_for("Test Album (Deluxe)").unwrap();
        app.wait_for_gone("Load more editions", Duration::from_millis(100))
            .unwrap();

        // Switch review sort to Newest.
        app.press("role:tab[Newest]").unwrap();
        app.wait_for("Newest Critic").unwrap();
        assert!(app.screen().selected("role:tab[Newest]").unwrap());
        assert_eq!(REVIEW_LOAD_COUNT.load(Ordering::SeqCst), 2);

        // Switch to second edition in place.
        app.press("Open edition Test Album (Japan) (2021-05-10 · JP · Vinyl)")
            .unwrap();
        app.wait_for("Bonus Track").unwrap();
        app.wait_for("4988001234567").unwrap();
        app.wait_for("Current").unwrap();

        // Loaded page-2 edition stays in the list and reviews did not refetch.
        assert!(app.screen().shows("Test Album (Deluxe)"));
        assert_eq!(REVIEW_LOAD_COUNT.load(Ordering::SeqCst), 2);
        assert!(app.screen().selected("role:tab[Newest]").unwrap());
        assert!(app.screen().shows("Newest Critic"));
    }
}
