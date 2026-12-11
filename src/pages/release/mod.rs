use nsh_base::{nav_page, theme};
use nsh_core::prelude::*;

use crate::{
    features::{
        auth::{self, Service},
        catalog::{
            self,
            types::{
                AverageRating, Edition, ReleaseDetails, ReleaseGroupSummary, ReviewSort,
            },
        },
        playlists::SongInput,
        ratings,
    },
    nav::{self, Route},
    pages::PagedList,
    ui,
};

mod reviews;

use reviews::{
    REVIEWS_PAGE_SIZE, format_average_rating, format_average_rating_a11y, reviews_section,
};

pub fn release(tab_id: SharedString, id: String, group: bool) -> NavPage {
    let title = if group { "Release group" } else { "Release" };
    let route = if group {
        Route::ReleaseGroup(id.clone())
    } else {
        Route::Release(id.clone())
    };
    nav_page()
        .title(title)
        .child(ui::page_scroll(1152.0, release_view(tab_id, id, group, title, route)))
}

fn edition_from_details(release: &ReleaseDetails) -> Edition {
    Edition {
        id: release.id.clone(),
        title: release.title.clone(),
        date: release.date.clone(),
        country: release.country.clone(),
        format: release
            .discs
            .first()
            .and_then(|disc| disc.format.clone()),
    }
}

fn release_view(
    tab_id: SharedString,
    id: String,
    group: bool,
    title: &'static str,
    route: Route,
) -> impl IntoElement {
    let target = signal((id.clone(), group));
    let data = resource(
        move || Some(target.get()),
        |(fetch_id, is_group), _| catalog::release(fetch_id, is_group),
    );
    effect(move || {
        if let Some(release_title) = data.with(|value| value.map(|r| r.release.title.clone())) {
            nav::set_route_title(route.clone(), release_title);
        }
    });

    let release_group_id = computed(move || {
        data.with(|value| value.map(|response| response.release_group.id.clone()))
    });
    let current_release_id = computed(move || {
        data.with(|value| {
            value
                .map(|response| SharedString::from(response.release.id.clone()))
                .unwrap_or_default()
        })
    });
    let editions_list = PagedList::<Edition>::new();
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
                    seeded.insert(0, edition_from_details(&response.release));
                }
                editions_seeded_rg.replace(Some(response.release_group.id.clone()));
                editions_list.seed(seeded, response.editions_total, api_count);
            } else {
                let current_id = &response.release.id;
                let has_current = editions_list
                    .items
                    .with_untracked(|list| list.iter().any(|e| &e.id == current_id));
                if !has_current {
                    let pinned = edition_from_details(&response.release);
                    editions_list.items.update(|list| list.insert(0, pinned));
                }
            }
        });
    });

    let load_more_editions = move |force_retry: bool| {
        let Some(rg_id) = release_group_id.get_untracked() else {
            return;
        };
        editions_list.load_more(
            force_retry,
            usize::from(u16::MAX),
            |e| e.id.as_str(),
            move |offset| async move {
                let page = catalog::release_editions(rg_id, offset).await?;
                Ok((page.editions, page.total))
            },
        );
    };

    let sort = signal(ReviewSort::Popularity);
    let reviews_res = resource(
        move || release_group_id.get().map(|rg_id| (rg_id, sort.get())),
        |(rg_id, current_sort), _info| {
            catalog::release_reviews(rg_id, current_sort, REVIEWS_PAGE_SIZE, 0)
        },
    );
    effect(move || {
        let Some(rg_id) = release_group_id.get() else {
            return;
        };
        if auth::is_connected(Service::CritiqueBrainz) {
            ratings::ensure_loaded(rg_id);
        }
    });
    let last_community_rev = stored((None::<String>, 0_u64));
    effect(move || {
        let Some(rg_id) = release_group_id.get() else {
            return;
        };
        let rev = ratings::community_rev(&rg_id);
        let should_refetch = last_community_rev.with(|prev| {
            let changed = prev.0.as_deref() == Some(rg_id.as_str()) && rev > prev.1;
            *prev = (Some(rg_id.clone()), rev);
            changed
        });
        if should_refetch {
            reviews_res.refetch();
        }
    });
    let headline_rating = computed(move || {
        if reviews_res.error().is_some() {
            return None;
        }
        reviews_res.with(|res| res.map(|data| data.average_rating.clone()))
    });
    let is_refreshing = move || data.state() == ResourceState::Refreshing;
    let select_edition = move |next_id: String| {
        if target.with_untracked(|(current_id, is_group)| !*is_group && current_id == &next_id) {
            return;
        }
        target.set((next_id, false));
    };

    view()
        .gap_8()
        .child(when(
            move || data.loading() && release_group_id.with(Option::is_none),
            move || ui::body(format!("Loading {} {id}…", title.to_lowercase())),
        ))
        .child(when(
            move || {
                !data.loading()
                    && data.error().is_some()
                    && release_group_id.with(Option::is_none)
            },
            move || {
                ui::page_error(
                    tab_id.clone(),
                    move || data.error().unwrap_or_default(),
                    if group {
                        "Retry loading release group"
                    } else {
                        "Retry loading release"
                    },
                    move || data.refetch(),
                )
            },
        ))
        .child(when(
            move || {
                !data.loading()
                    && data.error().is_some()
                    && release_group_id.with(Option::is_some)
            },
            move || {
                ui::inline_error(
                    move || data.error().unwrap_or_default(),
                    "Retry loading edition",
                    move || data.refetch(),
                )
            },
        ))
        .child(when(
            move || release_group_id.with(Option::is_some),
            move || {
                view()
                    .gap_8()
                    .child(
                        view()
                            .style_when(is_refreshing, |style| {
                style.opacity(ui::motion::REFRESH_OPACITY)
            })
                            .transition_opacity()
                            .duration(ui::motion::FAST_MS)
                            .child(each(
                                move || {
                                    data.with(|value| {
                                        value
                                            .map(|r| (r.release.clone(), r.release_group.clone()))
                                            .into_iter()
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |(release, _)| release.id.clone(),
                                move |pair, _| {
                                    let (release, release_group) = pair.get_untracked();
                                    release_hero(release, release_group, headline_rating)
                                },
                            )),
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
                                    .style_when(is_refreshing, |style| {
                style.opacity(ui::motion::REFRESH_OPACITY)
            })
                                    .transition_opacity()
                                    .duration(ui::motion::FAST_MS)
                                    .child(each(
                                        move || {
                                            data.with(|value| {
                                                value
                                                    .map(|r| {
                                                        (
                                                            r.release.id.clone(),
                                                            r.release.clone(),
                                                            r.release_group.clone(),
                                                        )
                                                    })
                                                    .into_iter()
                                                    .collect::<Vec<_>>()
                                            })
                                        },
                                        |(id, _, _)| id.clone(),
                                        move |entry, _| {
                                            let (_, release, release_group) = entry.get_untracked();
                                            tracklist(release, release_group)
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .w(px(260.0))
                                    .flex_shrink_0()
                                    .gap_8()
                                    .child(each(
                                        move || {
                                            data.with(|value| {
                                                value
                                                    .map(|r| {
                                                        let format = join_optional(
                                                            r.release
                                                                .discs
                                                                .iter()
                                                                .map(|disc| disc.format.as_deref()),
                                                            ", ",
                                                        );
                                                        (
                                                            r.release.id.clone(),
                                                            r.release.barcode.clone(),
                                                            r.release.country.clone(),
                                                            format,
                                                        )
                                                    })
                                                    .into_iter()
                                                    .collect::<Vec<_>>()
                                            })
                                        },
                                        |(id, _, _, _)| id.clone(),
                                        move |entry, _| {
                                            let (_, barcode, country, format) = entry.get_untracked();
                                            release_details(barcode, country, format)
                                        },
                                    ))
                                    .child(editions(
                                        editions_list,
                                        current_release_id,
                                        is_refreshing,
                                        select_edition,
                                        load_more_editions,
                                    )),
                            ),
                    )
            },
        ))
        .child(when(
            move || release_group_id.with(Option::is_some),
            move || {
                let rg_id = release_group_id.get_untracked().unwrap();
                reviews_section(rg_id, sort, reviews_res)
            },
        ))
}

fn release_hero(
    release: ReleaseDetails,
    release_group: ReleaseGroupSummary,
    headline_rating: Memo<Option<Option<AverageRating>>>,
) -> impl IntoElement {
    let rg_id = SharedString::from(release_group.id.clone());
    let release_title = SharedString::from(release.title.clone());
    let release_songs = SongInput::from_release(&release, &release_group);
    let hero_title = release.title.clone();
    let hero_title_menu = hero_title.clone();
    let hero_songs_menu = release_songs.clone();
    let add_btn_ref = element_ref();
    let date = release
        .date
        .as_deref()
        .or(release_group.first_release_date.as_deref())
        .unwrap_or("Date unknown");
    let kind = release_group
        .primary_type
        .as_deref()
        .unwrap_or("Release");
    let labels = release.labels.join(", ");
    let metadata = join_optional(
        [
            release.country.as_deref(),
            release.status.as_deref(),
            (!labels.is_empty()).then_some(labels.as_str()),
        ],
        " · ",
    );
    let artists = release.artists;
    let credit = if artists.is_empty() {
        view().child(
            text(release.artist_credit)
                .select_text()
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
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_6()
        .border_b_1()
        .border_color(move || theme().border)
        .pb_7()
        .on_context_menu(move |event: &ContextMenuEvent| {
            ui::playlist_menu::open_album_menu(
                ui::playlist_menu::AlbumMenuTarget::LoadedRelease {
                    title: hero_title_menu.clone(),
                    songs: hero_songs_menu.clone(),
                },
                None,
                None,
                event.page_position,
            );
        })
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
                    text(release.title)
                        .select_text()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(credit)
                .child(
                    ui::body(format!(
                        "{kind}{} · {date}",
                        if release_group.secondary_types.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " · {}",
                                release_group.secondary_types.join(" · ")
                            )
                        }
                    ))
                    .select_text(),
                )
                .child(ui::body(metadata).select_text())
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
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
                        ))
                        .child(ui::rating::release_rating_button(
                            move || rg_id.clone(),
                            move || release_title.clone(),
                        ))
                        .child({
                            let a11y_label = format!("Add {hero_title} to playlist");
                            ui::outline_button("Add to playlist", move || {
                                let title = hero_title.clone();
                                let songs = release_songs.clone();
                                ui::playlist_menu::open_menu_below(add_btn_ref, move |pos| {
                                    ui::playlist_menu::open_album_menu(
                                        ui::playlist_menu::AlbumMenuTarget::LoadedRelease {
                                            title,
                                            songs,
                                        },
                                        None,
                                        None,
                                        pos,
                                    );
                                });
                            })
                            .element_ref(&add_btn_ref)
                            .accessibility_label(a11y_label)
                            .h_7()
                            .px_2p5()
                        }),
                ),
        )
}

fn tracklist(release: ReleaseDetails, release_group: ReleaseGroupSummary) -> impl IntoElement {
    let discs = release.discs.clone();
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
            let disc_position_opt = disc.position;
            let disc_position = disc_position_opt.unwrap_or(1);
            let disc_title = disc.title;
            let release = release.clone();
            let release_group = release_group.clone();
            view()
                .gap_1()
                .child(multi_disc.then(|| {
                    text(disc_title.unwrap_or_else(|| format!("Disc {disc_position}")))
                        .py_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground)
                }))
                .children(disc.tracks.into_iter().map(move |track| {
                    let song_input = SongInput::from_release_track(
                        &release,
                        &release_group,
                        disc_position_opt,
                        &track,
                    );
                    let track_title = track.title.clone();
                    let row = view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .px_2()
                        .py_2p5()
                        .rounded_md()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .group()
                        .hover(|style| style.bg(move || theme().accent))
                        .transition_colors()
                        .duration(ui::motion::FAST_MS)
                        .child(
                            text(track.number.unwrap_or_default())
                                .w(px(32.0))
                                .tabular_nums()
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(track.title)
                                .select_text()
                                .flex_1()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            text(track.length.map(format_duration).unwrap_or_default())
                                .tabular_nums()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        );

                    if let Some(song) = song_input {
                        let menu_key = SharedString::from(format!("release-track:{}", song.song_key));
                        let key_for_bg = menu_key.clone();
                        let key_for_more = menu_key.clone();
                        let key_for_open = menu_key.clone();
                        let song_for_row = song.clone();
                        let song_for_btn = song;
                        row.style_when(
                            move || ui::playlist_menu::is_menu_open(key_for_bg.as_ref()),
                            |s| s.bg(move || theme().accent),
                        )
                        .on_context_menu(move |event: &ContextMenuEvent| {
                            ui::playlist_menu::open_track_menu(
                                song_for_row.clone(),
                                None,
                                None,
                                None,
                                Some(menu_key.clone()),
                                event.page_position,
                            );
                        })
                        .child(ui::playlist_menu::row_more_button(
                            move || Some(key_for_more.clone()),
                            move || SharedString::from(format!("More actions for {track_title}")),
                            move |at| {
                                ui::playlist_menu::open_track_menu(
                                    song_for_btn.clone(),
                                    None,
                                    None,
                                    None,
                                    Some(key_for_open.clone()),
                                    at,
                                );
                            },
                        ))
                    } else {
                        row.child(view().size(px(28.0)).flex_shrink_0())
                    }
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
        .child(text(value).select_text().text_sm())
}

fn editions(
    list: PagedList<Edition>,
    current_id: Memo<SharedString>,
    is_refreshing: impl Fn() -> bool + Copy + 'static,
    select_edition: impl Fn(String) + Copy + 'static,
    load_more: impl Fn(bool) + Copy + 'static,
) -> impl IntoElement {
    let items = list.items;
    let total = list.total;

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
            scroll()
                .max_h(px(320.0))
                .label("Editions list")
                .child(
                    virtual_list(move || items.with(Vec::len), move |at| {
                        let edition =
                            computed(move || items.with(|list| list.get(at.index()).cloned()));
                        let is_current = computed(move || {
                            let cur = current_id.get();
                            edition.with(|item| item.as_ref().is_some_and(|e| e.id == cur.as_str()))
                        });
                        let title = computed(move || {
                            edition.with(|item| {
                                item.as_ref()
                                    .map(|e| SharedString::from(e.title.clone()))
                                    .unwrap_or_default()
                            })
                        });
                        let metadata = computed(move || {
                            edition.with(|item| {
                                item.as_ref()
                                    .map(|e| {
                                        SharedString::from(join_optional(
                                            [
                                                e.date.as_deref(),
                                                e.country.as_deref(),
                                                e.format.as_deref(),
                                            ],
                                            " · ",
                                        ))
                                    })
                                    .unwrap_or_default()
                            })
                        });

                        when(
                            move || is_current.get(),
                            move || {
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
                                    .label(move || {
                                        let t = title.get();
                                        let m = metadata.get();
                                        if m.is_empty() {
                                            SharedString::from(format!("Current edition: {t}"))
                                        } else {
                                            SharedString::from(format!(
                                                "Current edition: {t} ({m})"
                                            ))
                                        }
                                    })
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                text(move || title.get())
                                                    .select_text()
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
                                        text(move || {
                                            let m = metadata.get();
                                            if m.is_empty() {
                                                SharedString::from("Selected edition")
                                            } else {
                                                m
                                            }
                                        })
                                        .style_when(
                                            move || metadata.with(|m| !m.is_empty()),
                                            |style| style.select_text(),
                                        )
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    )
                            },
                        )
                        .otherwise(move || {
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
                                        text(move || title.get())
                                            .w_full()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(
                                        text(move || metadata.get())
                                            .w_full()
                                            .truncate()
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                                move || {
                                    let t = title.get();
                                    let m = metadata.get();
                                    if m.is_empty() {
                                        SharedString::from(format!("Open edition {t}"))
                                    } else {
                                        SharedString::from(format!("Open edition {t} ({m})"))
                                    }
                                },
                                move |in_new_tab| {
                                    let Some(edition_id) = edition
                                        .with_untracked(|item| item.as_ref().map(|e| e.id.clone()))
                                    else {
                                        return;
                                    };
                                    if in_new_tab {
                                        nav::open_in_new_tab(Route::Release(edition_id));
                                    } else {
                                        select_edition(edition_id);
                                    }
                                },
                            )
                        })
                    })
                    .viewport(ListViewport::Parent)
                    .keys(move || {
                        items.with(|list| list.iter().map(|e| e.id.clone()).collect::<Vec<_>>())
                    })
                    .estimated_item_size(px(54.0))
                    .row_gap(px(4.0))
                    .load_more_threshold(0.5)
                    .on_load_more(move || load_more(false))
                    .footer(ui::infinite_load_footer(
                        list.loading_more,
                        list.error,
                        "Loading more editions…",
                        "Retry loading more editions",
                        move || load_more(true),
                    )),
                ),
        )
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
