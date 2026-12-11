use nsh_base::{nav_page, theme};
use nsh_core::prelude::*;

use crate::{
    features::{
        catalog::{self, countries, types::*},
        playlists::SongInput,
    },
    nav::{self, Route},
    pages::PagedList,
    ui,
};

const SEARCH_PREVIEW_LIMIT: usize = 5;
const SEARCH_PAGE_SIZE: usize = 25;
const SEARCH_ALIAS_LIMIT: usize = 4;

#[derive(Clone, PartialEq, Eq)]
enum SearchItem {
    Artist(ArtistHit),
    Release(ReleaseGroupHit),
    Recording(RecordingHit),
}

impl SearchItem {
    fn id(&self) -> &str {
        match self {
            Self::Artist(item) => &item.id,
            Self::Release(item) => &item.id,
            Self::Recording(item) => &item.id,
        }
    }
}

pub fn search(tab_id: SharedString, query: String, target: Target, filters: Filters) -> NavPage {
    match target {
        Target::All => search_overview(tab_id, query, filters),
        Target::Artist | Target::Release | Target::Recording => {
            search_target_infinite(tab_id, query, target, filters)
        }
    }
}

fn active_filter_chips(filters: &Filters) -> Option<View> {
    let mut chips: Vec<String> = Vec::new();
    if let Some(tag) = filters.tag.as_deref() {
        chips.push(format!("Genre: {tag}"));
    }
    if let Some(artist) = filters.artist.as_deref() {
        chips.push(format!("Artist: {artist}"));
    }
    if let Some(release) = filters.release.as_deref() {
        chips.push(format!("Release: {release}"));
    }
    if let Some(recording) = filters.recording.as_deref() {
        chips.push(format!("Track: {recording}"));
    }
    if let Some(kind) = filters.r#type.as_deref() {
        chips.push(format!("Type: {kind}"));
    }
    if let Some(status) = filters.status.as_deref() {
        chips.push(format!("Status: {status}"));
    }
    if let Some(country) = filters.country.as_deref() {
        chips.push(format!("Country: {}", countries::label(country)));
    }
    if let Some(isrc) = filters.isrc.as_deref() {
        chips.push(format!("ISRC: {isrc}"));
    }
    if let Some(date) = &filters.date {
        match (date.from.as_deref(), date.to.as_deref()) {
            (Some(from), Some(to)) => chips.push(format!("Released: {from} – {to}")),
            (Some(from), None) => chips.push(format!("Released: from {from}")),
            (None, Some(to)) => chips.push(format!("Released: until {to}")),
            (None, None) => {}
        }
    }
    if chips.is_empty() {
        return None;
    }
    Some(
        view()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .children(chips.into_iter().map(ui::badge)),
    )
}

fn search_overview(tab_id: SharedString, query: String, filters: Filters) -> NavPage {
    let filter_chips = active_filter_chips(&filters);
    let results = resource(
        {
            let query = query.clone();
            let filters = filters.clone();
            move || Some((query.clone(), filters.clone()))
        },
        |(query, filters), _| catalog::search_page(query, Target::All, filters, SEARCH_PREVIEW_LIMIT, 0),
    );
    let title = if query.trim().is_empty() {
        "Filtered results".to_owned()
    } else {
        format!("Search: {query}")
    };
    let heading_text = if query.trim().is_empty() {
        "Filtered results".to_owned()
    } else {
        format!("Results for “{query}”")
    };
    nav_page().title(title).child(ui::page_scroll(
        960.0,
        view()
            .gap_5()
            .child(ui::heading(heading_text))
            .child(filter_chips)
            .child(when(
                move || results.loading(),
                || ui::body("Searching MusicBrainz…"),
            ))
            .child(when(
                move || !results.loading() && results.error().is_some(),
                move || {
                    ui::page_error(
                        tab_id.clone(),
                        move || results.error().unwrap_or_default(),
                        "Retry search",
                        move || results.refetch(),
                    )
                },
            ))
            .child(when(
                move || results.with(|value| value.is_some()),
                move || {
                    search_overview_results(
                        untracked(|| results.get().unwrap_or_default()),
                        query.clone(),
                        filters.clone(),
                    )
                },
            )),
    ))
}

fn search_overview_results(
    data: SearchResponse,
    query: String,
    filters: Filters,
) -> impl IntoElement {
    let artists_total = data.artists_total.max(data.artists.len());
    let releases_total = data.releases_total.max(data.releases.len());
    let recordings_total = data.recordings_total.max(data.recordings.len());
    let total = artists_total + releases_total + recordings_total;
    let summary = if total == 0 {
        SharedString::from("No matches. Try another search.")
    } else {
        ui::pluralize(total, "result", "results")
    };

    view()
        .gap_6()
        .child(
            text(summary)
                .tabular_nums()
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child((!data.artists.is_empty()).then(|| {
            let show_all = (artists_total > data.artists.len()).then(|| {
                show_all_link(
                    "Show all artists",
                    Route::Search(query.clone(), Target::Artist, Box::new(filters.clone())),
                )
            });
            result_section(
                "Artists",
                artists_total,
                show_all,
                data.artists.into_iter().map(artist_row),
            )
        }))
        .child((!data.releases.is_empty()).then(|| {
            let show_all = (releases_total > data.releases.len()).then(|| {
                show_all_link(
                    "Show all releases",
                    Route::Search(query.clone(), Target::Release, Box::new(filters.clone())),
                )
            });
            result_section(
                "Releases",
                releases_total,
                show_all,
                data.releases.into_iter().map(release_row),
            )
        }))
        .child((!data.recordings.is_empty()).then(|| {
            let show_all = (recordings_total > data.recordings.len()).then(|| {
                show_all_link(
                    "Show all tracks",
                    Route::Search(query.clone(), Target::Recording, Box::new(filters.clone())),
                )
            });
            result_section(
                "Tracks",
                recordings_total,
                show_all,
                data.recordings.into_iter().map(recording_row),
            )
        }))
}

fn search_target_infinite(
    tab_id: SharedString,
    query: String,
    target: Target,
    filters: Filters,
) -> NavPage {
    let filter_chips = active_filter_chips(&filters);
    let (heading_plural, singular, plural) = target_labels(target);
    let title = if query.trim().is_empty() {
        heading_plural.to_owned()
    } else {
        format!("{heading_plural}: {query}")
    };
    let heading_text = if query.trim().is_empty() {
        format!("Filtered {plural}")
    } else {
        format!("{heading_plural} for “{query}”")
    };
    let show_back_to_all = can_search_all(&query, &filters);

    let initial = resource(
        {
            let query = query.clone();
            let filters = filters.clone();
            move || Some((query.clone(), filters.clone()))
        },
        move |(query, filters), _| catalog::search_page(query, target, filters, SEARCH_PAGE_SIZE, 0),
    );

    let list = PagedList::<SearchItem>::new();
    let seeded = stored(false);

    effect(move || {
        initial.with(|value| {
            let Some(response) = value else {
                return;
            };
            if seeded.with(|done| *done) {
                return;
            }
            let (first_page, total_count) = extract_target_page(response.clone(), target);
            let api_count = first_page.len();
            seeded.replace(true);
            list.seed(first_page, total_count, api_count);
        });
    });

    let load_more = {
        let query = query.clone();
        let filters = filters.clone();
        move |force_retry: bool| {
            let query = query.clone();
            let filters = filters.clone();
            list.load_more(
                force_retry,
                usize::from(u16::MAX),
                SearchItem::id,
                move |offset| async move {
                    let response =
                        catalog::search_page(query, target, filters, SEARCH_PAGE_SIZE, offset)
                            .await?;
                    Ok(extract_target_page(response, target))
                },
            );
        }
    };

    let back_query = query;
    let back_filters = filters;

    nav_page().title(title).child(ui::page_scroll(
        960.0,
        view()
            .gap_5()
            .child(show_back_to_all.then(move || {
                let back_query = back_query.clone();
                let back_filters = back_filters.clone();
                ui::ghost_button("← All results", move || {
                    nav::open_or_pop_to(Route::Search(
                        back_query.clone(),
                        Target::All,
                        Box::new(back_filters.clone()),
                    ));
                })
                .self_start()
                .accessibility_label("Back to all search results")
            }))
            .child(ui::heading(heading_text))
            .child(filter_chips)
            .child(when(
                move || initial.loading(),
                || ui::body("Searching MusicBrainz…"),
            ))
            .child(when(
                move || !initial.loading() && initial.error().is_some(),
                move || {
                    ui::page_error(
                        tab_id.clone(),
                        move || initial.error().unwrap_or_default(),
                        "Retry search",
                        move || initial.refetch(),
                    )
                },
            ))
            .child(when(
                move || initial.with(|value| value.is_some()),
                move || {
                    let load_more = load_more.clone();
                    view()
                        .gap_4()
                        .child(
                            text(move || {
                                let count = list.total.get();
                                if count == 0 {
                                    SharedString::from("No matches. Try another search.")
                                } else {
                                    ui::pluralize(count, singular, plural)
                                }
                            })
                            .tabular_nums()
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                        )
                        .child(when(
                            move || list.items.with(|items| !items.is_empty()),
                            move || {
                                let load_more_on_scroll = load_more.clone();
                                let load_more_for_retry = load_more.clone();
                                view()
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .pt_2()
                                    .child(
                                        virtual_list(
                                            move || list.items.with(Vec::len),
                                            move |at| {
                                                let item = computed(move || {
                                                    list.items
                                                        .with(|items| items.get(at.index()).cloned())
                                                });
                                                match target {
                                                    Target::Artist => {
                                                        artist_cell(item).into_element()
                                                    }
                                                    Target::Release => {
                                                        release_cell(item).into_element()
                                                    }
                                                    Target::Recording => {
                                                        recording_cell(item).into_element()
                                                    }
                                                    Target::All => view().into_element(),
                                                }
                                            },
                                        )
                                        .viewport(ListViewport::Parent)
                                        .keys(move || {
                                            list.items.with(|items| {
                                                items
                                                    .iter()
                                                    .map(|item| item.id().to_owned())
                                                    .collect::<Vec<_>>()
                                            })
                                        })
                                        .estimated_item_size(px(estimated_row_height(target)))
                                        .load_more_threshold(0.5)
                                        .on_load_more(move || load_more_on_scroll(false))
                                        .footer(ui::infinite_load_footer(
                                            list.loading_more,
                                            list.error,
                                            "Loading more results…",
                                            "Retry loading more results",
                                            move || load_more_for_retry(true),
                                        )),
                                    )
                            },
                        ))
                },
            )),
    ))
}

fn target_labels(target: Target) -> (&'static str, &'static str, &'static str) {
    match target {
        Target::Artist => ("Artists", "artist", "artists"),
        Target::Release => ("Releases", "release", "releases"),
        Target::Recording => ("Tracks", "track", "tracks"),
        Target::All => ("Results", "result", "results"),
    }
}

fn estimated_row_height(target: Target) -> f32 {
    match target {
        Target::Artist => 68.0,
        Target::Release => 74.0,
        Target::Recording => 60.0,
        Target::All => 68.0,
    }
}

fn can_search_all(query: &str, filters: &Filters) -> bool {
    !query.trim().is_empty() || !filters.is_empty()
}

fn extract_target_page(response: SearchResponse, target: Target) -> (Vec<SearchItem>, usize) {
    match target {
        Target::Artist => {
            let total = response.artists_total.max(response.artists.len());
            (
                response
                    .artists
                    .into_iter()
                    .map(SearchItem::Artist)
                    .collect(),
                total,
            )
        }
        Target::Release => {
            let total = response.releases_total.max(response.releases.len());
            (
                response
                    .releases
                    .into_iter()
                    .map(SearchItem::Release)
                    .collect(),
                total,
            )
        }
        Target::Recording => {
            let total = response.recordings_total.max(response.recordings.len());
            (
                response
                    .recordings
                    .into_iter()
                    .map(SearchItem::Recording)
                    .collect(),
                total,
            )
        }
        Target::All => (Vec::new(), 0),
    }
}

fn show_all_link(label: &'static str, route: Route) -> impl IntoElement {
    ui::route_link(
        route,
        label,
        view()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .hover(|style| style.bg(move || theme().accent))
            .active(|style| style.bg(move || theme().accent).opacity(ui::motion::PRESS_OPACITY))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .child(
                text(format!("{label} ›"))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().muted_foreground),
            ),
    )
}

fn result_section<E: IntoElement, A: IntoElement>(
    title: &'static str,
    count: usize,
    action: Option<A>,
    rows: impl IntoIterator<Item = E>,
) -> View {
    view()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .pt_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(format!("{title} ({count})"))
                        .role(AccessibilityRole::Header)
                        .tabular_nums()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(action),
        )
        .children(rows)
}

fn interactive_row() -> View {
    view()
        .flex_row()
        .items_center()
        .w_full()
        .px_3()
        .py_3()
        .rounded_md()
        .border_b_1()
        .border_color(move || theme().border)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().muted))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .focus_visible(ui::focus_ring)
}

fn format_artist_aliases(name: &str, aliases: &[String]) -> Option<String> {
    let cleaned = catalog::normalize_aliases(name, aliases);
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.len() <= SEARCH_ALIAS_LIMIT {
        Some(format!("Also known as: {}", cleaned.join(", ")))
    } else {
        let shown = cleaned[..SEARCH_ALIAS_LIMIT].join(", ");
        let extra = cleaned.len() - SEARCH_ALIAS_LIMIT;
        Some(format!("Also known as: {shown} (+{extra} more)"))
    }
}

fn artist_row_view(
    name: impl Fn() -> SharedString + Clone + 'static,
    aliases: impl Fn() -> Option<SharedString> + Clone + 'static,
    subtitle: impl Fn() -> Option<SharedString> + Clone + 'static,
    on_open: impl Fn(bool) + Clone + 'static,
) -> impl IntoElement {
    let aliases_show = aliases.clone();
    let subtitle_show = subtitle.clone();
    let label = name.clone();
    ui::new_tab_trigger(
        interactive_row()
            .justify_between()
            .gap_4()
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1()
                    .child(text(name).text_sm().font_weight(FontWeight::MEDIUM))
                    .child(when(
                        move || aliases_show().is_some(),
                        move || {
                            let aliases = aliases.clone();
                            text(move || aliases().unwrap_or_default())
                                .text_xs()
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(when(
                        move || subtitle_show().is_some(),
                        move || {
                            let subtitle = subtitle.clone();
                            text(move || subtitle().unwrap_or_default())
                                .text_xs()
                                .text_color(move || theme().muted_foreground)
                        },
                    )),
            )
            .child(text("›").text_color(move || theme().muted_foreground)),
        label,
        on_open,
    )
}

fn artist_row(artist: ArtistHit) -> impl IntoElement {
    let id = artist.id;
    let name = SharedString::from(artist.name.clone());
    let aliases = format_artist_aliases(&artist.name, &artist.aliases).map(SharedString::from);
    let subtitle = artist
        .disambiguation
        .or(artist.country)
        .filter(|value| !value.is_empty())
        .map(SharedString::from);
    artist_row_view(
        move || name.clone(),
        move || aliases.clone(),
        move || subtitle.clone(),
        move |in_new_tab| nav::open_route(Route::Artist(id.clone()), in_new_tab),
    )
}

fn artist_cell(item: Memo<Option<SearchItem>>) -> impl IntoElement {
    let name = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Artist(artist)) => SharedString::from(artist.name.clone()),
            _ => SharedString::default(),
        })
    });
    let aliases = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Artist(artist)) => {
                format_artist_aliases(&artist.name, &artist.aliases).map(SharedString::from)
            }
            _ => None,
        })
    });
    let subtitle = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Artist(artist)) => artist
                .disambiguation
                .clone()
                .or_else(|| artist.country.clone())
                .filter(|value| !value.is_empty())
                .map(SharedString::from),
            _ => None,
        })
    });
    artist_row_view(
        move || name.get(),
        move || aliases.get(),
        move || subtitle.get(),
        move |in_new_tab| {
            let id = item.with_untracked(|entry| match entry {
                Some(SearchItem::Artist(artist)) => Some(artist.id.clone()),
                _ => None,
            });
            if let Some(id) = id {
                nav::open_route(Route::Artist(id), in_new_tab);
            }
        },
    )
}

fn release_row_view(
    cover_url: impl Fn() -> SharedString + Clone + 'static,
    title: impl Fn() -> SharedString + Clone + 'static,
    artist_credit: impl Fn() -> SharedString + Clone + 'static,
    date: impl Fn() -> SharedString + Clone + 'static,
    menu_key: impl Fn() -> Option<SharedString> + Clone + 'static,
    on_open: impl Fn(bool) + Clone + 'static,
    on_menu: impl Fn(Point<Points>) + Clone + 'static,
) -> impl IntoElement {
    let cover_title = title.clone();
    let label = title.clone();
    let a11y_title = title.clone();
    let key_for_bg = menu_key.clone();
    let on_menu_for_row = on_menu.clone();
    let is_menu_open = move || {
        key_for_bg()
            .is_some_and(|k| ui::playlist_menu::is_menu_open(k.as_ref()))
    };

    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_3()
        .rounded_md()
        .border_b_1()
        .border_color(move || theme().border)
        .group()
        .style_when(is_menu_open, |s| s.bg(move || theme().accent))
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().muted))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .on_context_menu(move |event: &ContextMenuEvent| {
            on_menu_for_row(event.page_position);
        })
        .child(
            view().flex_1().min_w(px(0.0)).child(
                ui::new_tab_trigger_without_context_menu(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .rounded_md()
                        .focus_visible(ui::focus_ring)
                        .child(ui::reactive_cover(cover_url, cover_title, 48.0))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(
                                    text(title)
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    text(artist_credit)
                                        .truncate()
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text(date)
                                        .truncate()
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                    label,
                    on_open,
                ),
            ),
        )
        .child(ui::playlist_menu::row_more_button(
            menu_key,
            move || SharedString::from(format!("More actions for {}", a11y_title())),
            on_menu,
        ))
}

fn release_row(release: ReleaseGroupHit) -> impl IntoElement {
    let id = release.id;
    let cover_url = SharedString::from(release.cover_art_url);
    let title = SharedString::from(release.title.clone());
    let title_for_menu = release.title;
    let artist_credit = SharedString::from(release.artist_credit);
    let date = release
        .first_release_date
        .map(SharedString::from)
        .unwrap_or_else(|| SharedString::from("Date unknown"));
    let id_for_key = id.clone();
    let id_for_open = id.clone();
    let menu_key = SharedString::from(format!("search-release:{id_for_key}"));
    let key_for_fn = menu_key.clone();
    release_row_view(
        move || cover_url.clone(),
        move || title.clone(),
        move || artist_credit.clone(),
        move || date.clone(),
        move || Some(key_for_fn.clone()),
        move |in_new_tab| nav::open_route(Route::ReleaseGroup(id_for_open.clone()), in_new_tab),
        move |at| {
            ui::playlist_menu::open_album_menu(
                ui::playlist_menu::AlbumMenuTarget::ReleaseGroup {
                    rg_id: id.clone(),
                    title: title_for_menu.clone(),
                },
                Some(Route::ReleaseGroup(id.clone())),
                Some(menu_key.clone()),
                at,
            );
        },
    )
}

fn release_cell(item: Memo<Option<SearchItem>>) -> impl IntoElement {
    let title = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Release(release)) => SharedString::from(release.title.clone()),
            _ => SharedString::default(),
        })
    });
    let cover_url = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Release(release)) => SharedString::from(release.cover_art_url.clone()),
            _ => SharedString::default(),
        })
    });
    let artist_credit = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Release(release)) => SharedString::from(release.artist_credit.clone()),
            _ => SharedString::default(),
        })
    });
    let date = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Release(release)) => release
                .first_release_date
                .clone()
                .map(SharedString::from)
                .unwrap_or_else(|| SharedString::from("Date unknown")),
            _ => SharedString::default(),
        })
    });
    let menu_key = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Release(release)) => {
                Some(SharedString::from(format!("search-release:{}", release.id)))
            }
            _ => None,
        })
    });
    release_row_view(
        move || cover_url.get(),
        move || title.get(),
        move || artist_credit.get(),
        move || date.get(),
        move || menu_key.get(),
        move |in_new_tab| {
            let id = item.with_untracked(|entry| match entry {
                Some(SearchItem::Release(release)) => Some(release.id.clone()),
                _ => None,
            });
            if let Some(id) = id {
                nav::open_route(Route::ReleaseGroup(id), in_new_tab);
            }
        },
        move |at| {
            let info = item.with_untracked(|entry| match entry {
                Some(SearchItem::Release(release)) => {
                    Some((release.id.clone(), release.title.clone()))
                }
                _ => None,
            });
            if let Some((rg_id, album_title)) = info {
                let key = SharedString::from(format!("search-release:{rg_id}"));
                ui::playlist_menu::open_album_menu(
                    ui::playlist_menu::AlbumMenuTarget::ReleaseGroup {
                        rg_id: rg_id.clone(),
                        title: album_title,
                    },
                    Some(Route::ReleaseGroup(rg_id)),
                    Some(key),
                    at,
                );
            }
        },
    )
}

fn format_track_length(milliseconds: u64) -> SharedString {
    let seconds = milliseconds / 1000;
    SharedString::from(format!("{}:{:02}", seconds / 60, seconds % 60))
}

fn recording_route(rec: &RecordingHit) -> Option<Route> {
    rec.release_group_id
        .as_ref()
        .map(|id| Route::ReleaseGroup(id.clone()))
        .or_else(|| rec.release_id.as_ref().map(|id| Route::Release(id.clone())))
}

fn recording_row_view(
    title: impl Fn() -> SharedString + Clone + 'static,
    subtitle: impl Fn() -> SharedString + Clone + 'static,
    duration: impl Fn() -> Option<SharedString> + Clone + 'static,
    menu_key: impl Fn() -> Option<SharedString> + Clone + 'static,
    on_open: impl Fn(bool) + Clone + 'static,
    on_menu: impl Fn(Point<Points>) + Clone + 'static,
) -> impl IntoElement {
    let label = title.clone();
    let a11y_title = title.clone();
    let has_duration = duration.clone();
    let key_for_bg = menu_key.clone();
    let on_menu_for_row = on_menu.clone();
    let is_menu_open = move || {
        key_for_bg()
            .is_some_and(|k| ui::playlist_menu::is_menu_open(k.as_ref()))
    };

    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_3()
        .rounded_md()
        .border_b_1()
        .border_color(move || theme().border)
        .group()
        .style_when(is_menu_open, |s| s.bg(move || theme().accent))
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().muted))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .on_context_menu(move |event: &ContextMenuEvent| {
            on_menu_for_row(event.page_position);
        })
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::new_tab_trigger_without_context_menu(
                    view()
                        .flex_row()
                        .items_center()
                        .w_full()
                        .rounded_md()
                        .justify_between()
                        .gap_4()
                        .focus_visible(ui::focus_ring)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(
                                    text(title)
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    text(subtitle)
                                        .truncate()
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(when(
                            move || has_duration().is_some(),
                            move || {
                                let duration = duration.clone();
                                text(move || duration().unwrap_or_default())
                                    .tabular_nums()
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                            },
                        )),
                    label,
                    on_open,
                )),
        )
        .child(ui::playlist_menu::row_more_button(
            menu_key,
            move || SharedString::from(format!("More actions for {}", a11y_title())),
            on_menu,
        ))
}

fn format_recording_subtitle(artist_credit: &str, release_title: Option<&str>) -> SharedString {
    match release_title.filter(|t| !t.trim().is_empty()) {
        Some(rel) if !artist_credit.trim().is_empty() => {
            SharedString::from(format!("{artist_credit} · {rel}"))
        }
        Some(rel) => SharedString::from(rel.to_owned()),
        None => SharedString::from(artist_credit.to_owned()),
    }
}

fn recording_row(recording: RecordingHit) -> impl IntoElement {
    let song = SongInput::from_recording_hit(&recording);
    let menu_key = SharedString::from(format!("search-rec:{}", recording.id));
    let key_for_fn = menu_key.clone();
    let title = SharedString::from(recording.title.clone());
    let subtitle = format_recording_subtitle(
        &recording.artist_credit,
        recording.release_title.as_deref(),
    );
    let duration = recording.length.map(format_track_length);
    let route = recording_route(&recording);
    let route_for_open = route.clone();
    recording_row_view(
        move || title.clone(),
        move || subtitle.clone(),
        move || duration.clone(),
        move || Some(key_for_fn.clone()),
        move |in_new_tab| {
            if let Some(route) = route_for_open.clone() {
                nav::open_route(route, in_new_tab);
            }
        },
        move |at| {
            ui::playlist_menu::open_track_menu(
                song.clone(),
                None,
                route.clone(),
                None,
                Some(menu_key.clone()),
                at,
            );
        },
    )
}

fn recording_cell(item: Memo<Option<SearchItem>>) -> impl IntoElement {
    let title = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Recording(rec)) => SharedString::from(rec.title.clone()),
            _ => SharedString::default(),
        })
    });
    let subtitle = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Recording(rec)) => {
                format_recording_subtitle(&rec.artist_credit, rec.release_title.as_deref())
            }
            _ => SharedString::default(),
        })
    });
    let duration = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Recording(rec)) => rec.length.map(format_track_length),
            _ => None,
        })
    });
    let menu_key = computed(move || {
        item.with(|entry| match entry {
            Some(SearchItem::Recording(rec)) => {
                Some(SharedString::from(format!("search-rec:{}", rec.id)))
            }
            _ => None,
        })
    });
    recording_row_view(
        move || title.get(),
        move || subtitle.get(),
        move || duration.get(),
        move || menu_key.get(),
        move |in_new_tab| {
            let route = item.with_untracked(|entry| match entry {
                Some(SearchItem::Recording(rec)) => recording_route(rec),
                _ => None,
            });
            if let Some(route) = route {
                nav::open_route(route, in_new_tab);
            }
        },
        move |at| {
            let info = item.with_untracked(|entry| match entry {
                Some(SearchItem::Recording(rec)) => Some((
                    SongInput::from_recording_hit(rec),
                    recording_route(rec),
                    SharedString::from(format!("search-rec:{}", rec.id)),
                )),
                _ => None,
            });
            if let Some((song, route, key)) = info {
                ui::playlist_menu::open_track_menu(song, None, route, None, Some(key), at);
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(id: &str, name: &str) -> ArtistHit {
        ArtistHit {
            id: id.into(),
            name: name.into(),
            aliases: Vec::new(),
            disambiguation: None,
            country: None,
        }
    }

    #[test]
    fn extract_target_page_uses_api_total_and_floors_at_page_len() {
        let response = SearchResponse {
            artists: vec![artist("a1", "One"), artist("a2", "Two")],
            artists_total: 42,
            ..Default::default()
        };
        let (items, total) = extract_target_page(response, Target::Artist);
        assert_eq!(items.len(), 2);
        assert_eq!(total, 42);

        let fallback = SearchResponse {
            artists: vec![artist("a1", "One")],
            artists_total: 0,
            ..Default::default()
        };
        let (items, total) = extract_target_page(fallback, Target::Artist);
        assert_eq!(items.len(), 1);
        assert_eq!(total, 1);
    }

    #[test]
    fn can_search_all_requires_query_or_any_filter() {
        assert!(!can_search_all("", &Filters::default()));
        assert!(can_search_all("radiohead", &Filters::default()));
        assert!(can_search_all(
            "",
            &Filters {
                isrc: Some("GBAYE0000351".into()),
                ..Default::default()
            }
        ));
        assert!(can_search_all(
            "",
            &Filters {
                country: Some("GB".into()),
                ..Default::default()
            }
        ));
    }
}
