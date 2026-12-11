use nsh_base::{PopoverEvent, button, nav_page, theme};
use nsh_core::prelude::*;

use crate::{
    features::playlists::{self, PlaylistSummary, PlaylistTrack, SongInput, SortDir, SortField},
    nav::{self, Route},
    ui::{self, playlist_menu::TrackRemoval},
};

pub fn playlist_detail(tab_id: SharedString, playlist_id: String) -> NavPage {
    nav_page()
        .title("Playlist")
        .child(ui::page_scroll(1152.0, detail_view(tab_id, Some(playlist_id))))
}

pub fn all_songs(tab_id: SharedString) -> NavPage {
    nav_page()
        .title("All songs")
        .child(ui::page_scroll(1152.0, detail_view(tab_id, None)))
}

pub fn imported() -> NavPage {
    nav_page().title("Imported").child(ui::page_scroll(
        1152.0,
        view()
            .gap_5()
            .child(
                view()
                    .gap_1()
                    .child(ui::heading("Imported"))
                    .child(
                        text("0 songs")
                            .tabular_nums()
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                ui::surface()
                    .p_6()
                    .gap_2()
                    .child(
                        text("No imported songs yet")
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    )
                    .child(ui::body(
                        "Local audio file import is not available yet.",
                    )),
            ),
    ))
}

#[derive(Clone, PartialEq, Eq)]
enum DetailPayload {
    AllSongs(Vec<PlaylistTrack>),
    Playlist(Option<(PlaylistSummary, Vec<PlaylistTrack>)>),
}

impl DetailPayload {
    fn tracks(&self) -> &[PlaylistTrack] {
        match self {
            Self::AllSongs(tracks) => tracks,
            Self::Playlist(Some((_, tracks))) => tracks,
            Self::Playlist(None) => &[],
        }
    }

    fn summary(&self) -> Option<&PlaylistSummary> {
        match self {
            Self::AllSongs(_) => None,
            Self::Playlist(Some((summary, _))) => Some(summary),
            Self::Playlist(None) => None,
        }
    }

    fn is_missing_playlist(&self) -> bool {
        matches!(self, Self::Playlist(None))
    }
}

fn detail_view(tab_id: SharedString, playlist_id: Option<String>) -> impl IntoElement {
    let is_all_songs = playlist_id.is_none();
    let sort_field = signal(SortField::Added);
    let sort_dir = signal(SortDir::Asc);
    let selected_song_id = signal(None::<String>);
    let action_error = signal(None::<String>);

    let id_for_res = playlist_id.clone();
    let data = resource(
        move || Some((id_for_res.clone(), playlists::revision(), sort_field.get(), sort_dir.get())),
        |(id, _, field, dir), _| async move {
            match id {
                Some(pid) => playlists::load_playlist_tracks(pid, field, dir)
                    .await
                    .map(DetailPayload::Playlist),
                None => playlists::load_all_songs(field, dir)
                    .await
                    .map(DetailPayload::AllSongs),
            }
        },
    );

    let id_for_title = playlist_id.clone();
    effect(move || {
        let Some(pid) = id_for_title.clone() else {
            return;
        };
        data.with(|payload| {
            if let Some(DetailPayload::Playlist(Some((summary, _)))) = payload {
                nav::set_route_title(Route::Playlist(pid), summary.name.clone());
            }
        });
    });

    let toggle_sort = move |field: SortField| {
        if sort_field.get_untracked() == field {
            sort_dir.update(|d| *d = d.flipped());
        } else {
            batch(|| {
                sort_field.set(field);
                sort_dir.set(field.default_dir());
            });
        }
    };

    let is_refreshing = move || data.loading() && data.with(|v| v.is_some());
    let id_for_header = playlist_id.clone();
    let id_for_rows = playlist_id;

    view()
        .gap_5()
        .child(when(
            move || data.loading() && data.with(|v| v.is_none()),
            || ui::body("Loading songs…"),
        ))
        .child(when(
            move || !data.loading() && data.error().is_some(),
            move || {
                ui::page_error(
                    tab_id.clone(),
                    move || data.error().unwrap_or_default(),
                    "Retry",
                    move || data.refetch(),
                )
            },
        ))
        .child(when(
            move || data.with(|v| v.is_some_and(|p| p.is_missing_playlist())),
            || {
                ui::surface()
                    .p_6()
                    .gap_3()
                    .child(
                        text("Playlist not found")
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    )
                    .child(ui::body("This playlist may have been deleted."))
                    .child(
                        ui::outline_button("Go to All songs", || nav::open(Route::AllSongs))
                            .h_8()
                            .px_3()
                            .self_start(),
                    )
            },
        ))
        .child(when(
            move || data.with(|v| v.is_some_and(|p| !p.is_missing_playlist())),
            move || {
                let id_for_header = id_for_header.clone();
                let id_for_rows = id_for_rows.clone();
                view()
                    .gap_5()
                    .child(detail_header(data, is_all_songs, id_for_header))
                    .child(when(
                        move || action_error.with(Option::is_some),
                        move || {
                            ui::error_text(move || {
                                SharedString::from(action_error.get().unwrap_or_default())
                            })
                        },
                    ))
                    .child(when(
                        move || data.with(|v| v.is_some_and(|p| p.tracks().is_empty())),
                        move || {
                            ui::surface()
                                .p_6()
                                .gap_2()
                                .child(
                                    text("No songs yet")
                                        .text_base()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(ui::body(if is_all_songs {
                                    "Save tracks or albums from Search or any release, or add them to a playlist to see them here."
                                } else {
                                    "Add tracks from Search or any release tracklist."
                                }))
                        },
                    ))
                    .child(when(
                        move || data.with(|v| v.is_some_and(|p| !p.tracks().is_empty())),
                        move || {
                            let id_for_rows = id_for_rows.clone();
                            view()
                                .gap_1()
                                .child(sort_header_row(
                                    sort_field,
                                    sort_dir,
                                    toggle_sort,
                                ))
                                .child(
                                    view()
                                        .style_when(is_refreshing, |s| {
                                            s.opacity(ui::motion::REFRESH_DIM_OPACITY)
                                        })
                                        .transition_opacity()
                                        .duration(ui::motion::FAST_MS)
                                        .child(
                                            virtual_list(
                                                move || {
                                                    data.with(|v| v.map_or(0, |p| p.tracks().len()))
                                                },
                                                move |at| {
                                                    let track = computed(move || {
                                                        data.with(|v| {
                                                            v.and_then(|p| {
                                                                p.tracks().get(at.index()).cloned()
                                                            })
                                                        })
                                                    });
                                                    track_row_cell(
                                                        track,
                                                        id_for_rows.clone(),
                                                        selected_song_id,
                                                        action_error,
                                                    )
                                                },
                                            )
                                            .viewport(ListViewport::Parent)
                                            .keys(move || {
                                                data.with(|v| {
                                                    v.map(|p| {
                                                        p.tracks()
                                                            .iter()
                                                            .map(|t| t.song_id.clone())
                                                            .collect::<Vec<_>>()
                                                    })
                                                    .unwrap_or_default()
                                                })
                                            })
                                            .estimated_item_size(px(56.0)),
                                        ),
                                )
                        },
                    ))
            },
        ))
}

fn detail_header(
    data: Resource<DetailPayload, String>,
    is_all_songs: bool,
    playlist_id: Option<String>,
) -> impl IntoElement {
    let title = computed(move || {
        if is_all_songs {
            SharedString::from("All songs")
        } else {
            data.with(|v| {
                v.and_then(|p| p.summary())
                    .map(|s| SharedString::from(s.name.clone()))
                    .unwrap_or_else(|| SharedString::from("Playlist"))
            })
        }
    });
    let subtitle = computed(move || {
        data.with(|v| {
            let count = v.map_or(0, |p| p.tracks().len());
            let count_text = ui::pluralize(count, "song", "songs");
            match v.and_then(|p| p.summary()) {
                Some(summary) => SharedString::from(format!(
                    "{count_text} · Updated {}",
                    playlists::format_unix_date(summary.updated_at)
                )),
                None => count_text,
            }
        })
    });

    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(ui::heading(move || title.get()))
                .child(
                    text(move || subtitle.get())
                        .tabular_nums()
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(playlist_id.map(|pid| detail_actions(pid, title)))
}

fn detail_actions(playlist_id: String, title: Memo<SharedString>) -> impl IntoElement {
    let rename_open = signal(false);
    let rename_draft = signal(String::new());
    let rename_busy = signal(false);
    let rename_error = signal(None::<String>);
    let trigger_ref = element_ref();
    let input_ref = element_ref();

    let pid_for_rename = playlist_id.clone();
    let submit_rename = move || {
        if rename_busy.get_untracked() {
            return;
        }
        let next_name = rename_draft.get_untracked();
        if next_name.trim().is_empty() {
            return;
        }
        rename_busy.set(true);
        rename_error.set(None);
        playlists::rename_playlist(pid_for_rename.clone(), next_name, move |res| {
            rename_busy.set(false);
            match res {
                Ok(()) => {
                    rename_open.set(false);
                    trigger_ref.focus();
                }
                Err(err) => rename_error.set(Some(err)),
            }
        });
    };
    let submit_enter = submit_rename.clone();

    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            ui::styled_popover()
                .open(move || Some(rename_open.get()))
                .on_open_change(move |event: &PopoverEvent| {
                    if let PopoverEvent::OpenChange(next, _) = *event {
                        if next {
                            batch(|| {
                                rename_error.set(None);
                                rename_draft.set(title.get_untracked().to_string());
                            });
                        }
                        rename_open.set(next);
                    }
                })
                .on_open(move || input_ref.focus())
                .align(Align::End)
                .trigger(
                    ui::outline_button("Rename", || {})
                        .element_ref(&trigger_ref)
                        .accessibility_label("Rename playlist")
                        .h_8()
                        .px_3(),
                )
                .child(
                    view()
                        .w(px(260.0))
                        .p_3()
                        .gap_2()
                        .child(
                            text("Rename playlist")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            ui::text_input(rename_draft, "Playlist name")
                                .element_ref(&input_ref)
                                .on_submit(move |_: &str| submit_enter())
                                .h_8()
                                .w_full()
                                .px_2()
                                .text_xs()
                                .rounded(move || theme().radius)
                                .border_1()
                                .border_color(move || theme().input),
                        )
                        .child(when(
                            move || rename_error.with(Option::is_some),
                            move || {
                                ui::error_text(move || {
                                    SharedString::from(rename_error.get().unwrap_or_default())
                                })
                            },
                        ))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .pt_1()
                                .child(ui::ghost_button("Cancel", move || {
                                    rename_open.set(false);
                                    trigger_ref.focus();
                                }))
                                .child(
                                    ui::primary_button("Save", submit_rename)
                                        .h_8()
                                        .px_3()
                                        .disabled(move || {
                                            rename_busy.get()
                                                || rename_draft.with(|s| s.trim().is_empty())
                                        }),
                                ),
                        ),
                ),
        )
        .child(ui::destructive_button("Delete", move || {
            let pid = playlist_id.clone();
            let cur_title = title.get_untracked();
            Owner::detached().run(|| {
                spawn(async move {
                    let confirmed = ui::confirm_dialog(
                        format!("Delete “{cur_title}”?"),
                        "Songs saved to All songs or other playlists are unaffected.",
                        "Cancel",
                        "Delete",
                    )
                    .await;
                    if confirmed {
                        playlists::delete_playlist(pid, |res| {
                            if res.is_ok() {
                                nav::open(Route::AllSongs);
                            }
                        });
                    }
                });
            });
        }))
}

fn sort_header_row(
    sort_field: Signal<SortField>,
    sort_dir: Signal<SortDir>,
    on_sort: impl Fn(SortField) + Clone + 'static,
) -> impl IntoElement {
    let header_btn = |field: SortField, width: Option<f32>, align_right: bool| {
        let on_sort = on_sort.clone();
        let mut btn = button()
            .on_press(move || on_sort(field))
            .h_8()
            .px_2()
            .rounded_md()
            .items_center()
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.opacity(ui::motion::PRESS_OPACITY))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .accessibility_label(move || {
                if sort_field.get() == field {
                    let dir_word = match sort_dir.get() {
                        SortDir::Asc => "ascending",
                        SortDir::Desc => "descending",
                    };
                    SharedString::from(format!("Sort by {}, currently {dir_word}", field.label()))
                } else {
                    SharedString::from(format!("Sort by {}", field.label()))
                }
            })
            .child(
                text(move || {
                    if sort_field.get() == field {
                        SharedString::from(format!(
                            "{} {}",
                            field.label(),
                            sort_dir.get().indicator()
                        ))
                    } else {
                        SharedString::from(field.label())
                    }
                })
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if sort_field.get() == field {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
            );
        if align_right {
            btn = btn.justify_end();
        } else {
            btn = btn.justify_start();
        }
        if let Some(w) = width {
            btn.w(px(w)).flex_shrink_0()
        } else {
            btn.flex_1().min_w(px(160.0))
        }
    };

    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .px_2()
        .pb_1()
        .border_b_1()
        .border_color(move || theme().border)
        .child(view().w(px(36.0)).flex_shrink_0())
        .child(header_btn(SortField::Title, None, false))
        .child(header_btn(SortField::Artist, Some(180.0), false))
        .child(header_btn(SortField::Album, Some(180.0), false))
        .child(header_btn(SortField::Track, Some(64.0), true))
        .child(header_btn(SortField::Date, Some(96.0), true))
        .child(header_btn(SortField::Added, Some(96.0), true))
        .child(view().w(px(104.0)).flex_shrink_0())
}

fn track_route(track: &PlaylistTrack) -> Option<Route> {
    track
        .release_group_id
        .as_ref()
        .map(|id| Route::ReleaseGroup(id.clone()))
        .or_else(|| track.release_id.as_ref().map(|id| Route::Release(id.clone())))
}

fn format_track_pos(track: &PlaylistTrack) -> SharedString {
    match (track.disc_number, track.track_number) {
        (Some(d), Some(t)) if d > 1 => SharedString::from(format!("{d}.{t:02}")),
        (_, Some(t)) => SharedString::from(format!("{t}")),
        _ => SharedString::from("—"),
    }
}

fn track_row_cell(
    track: Memo<Option<PlaylistTrack>>,
    playlist_id: Option<String>,
    selected_song_id: Signal<Option<String>>,
    action_error: Signal<Option<String>>,
) -> impl IntoElement {
    let cover_url = computed(move || {
        track.with(|t| {
            t.as_ref()
                .and_then(|t| t.cover_art_url.clone())
                .map(SharedString::from)
                .unwrap_or_default()
        })
    });
    let title = computed(move || {
        track.with(|t| {
            t.as_ref()
                .map(|t| SharedString::from(t.title.clone()))
                .unwrap_or_default()
        })
    });
    let artist = computed(move || {
        track.with(|t| {
            t.as_ref()
                .map(|t| SharedString::from(t.artist.clone()))
                .unwrap_or_default()
        })
    });
    let album = computed(move || {
        track.with(|t| {
            t.as_ref()
                .and_then(|t| t.album.clone())
                .filter(|s| !s.trim().is_empty())
                .map(SharedString::from)
                .unwrap_or_else(|| SharedString::from("—"))
        })
    });
    let track_pos = computed(move || {
        track.with(|t| {
            t.as_ref()
                .map(format_track_pos)
                .unwrap_or_else(|| SharedString::from("—"))
        })
    });
    let release_date = computed(move || {
        track.with(|t| {
            t.as_ref()
                .and_then(|t| t.release_date.clone())
                .filter(|s| !s.trim().is_empty())
                .map(SharedString::from)
                .unwrap_or_else(|| SharedString::from("—"))
        })
    });
    let added = computed(move || {
        track.with(|t| {
            t.as_ref()
                .map(|t| SharedString::from(playlists::format_unix_date(t.added_at)))
                .unwrap_or_else(|| SharedString::from("—"))
        })
    });

    let menu_key = computed(move || {
        track.with(|t| {
            t.as_ref()
                .map(|t| SharedString::from(format!("detail-track:{}", t.song_id)))
        })
    });
    let is_selected = move || {
        track.with(|t| match t {
            Some(t) => selected_song_id.with(|sel| sel.as_deref() == Some(t.song_id.as_str())),
            None => false,
        })
    };
    let is_menu_open = move || {
        menu_key
            .get()
            .is_some_and(|k| ui::playlist_menu::is_menu_open(k.as_ref()))
    };

    let pid_for_menu = playlist_id.clone();
    let open_row_menu = move |at: Point<Points>| {
        let info = track.with_untracked(|t| {
            t.as_ref().map(|t| {
                (
                    SongInput::from_playlist_track(t),
                    t.song_id.clone(),
                    track_route(t),
                )
            })
        });
        let Some((song, song_id, route)) = info else {
            return;
        };
        let key = SharedString::from(format!("detail-track:{song_id}"));
        let removal = Some(match &pid_for_menu {
            Some(pid) => TrackRemoval::FromPlaylist {
                playlist_id: pid.clone(),
            },
            None => TrackRemoval::FromAllSongs,
        });
        ui::playlist_menu::open_track_menu(song, Some(song_id), route, removal, Some(key), at);
    };
    let open_row_menu_btn = open_row_menu.clone();

    view()
        .w_full()
        .h(px(56.0))
        .flex_row()
        .items_center()
        .gap_3()
        .px_2()
        .rounded_md()
        .border_b_1()
        .border_color(move || theme().border)
        .group()
        .style_when(move || is_selected() || is_menu_open(), |s| {
            s.bg(move || theme().accent)
        })
        .hover(|s| s.bg(move || theme().accent))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .on_context_menu(move |event: &ContextMenuEvent| {
            open_row_menu(event.page_position);
        })
        .child(
            view().flex_1().min_w(px(0.0)).child(
                ui::new_tab_trigger_without_context_menu(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .py_2()
                        .rounded_md()
                        .focus_visible(ui::focus_ring)
                        .child(ui::reactive_cover(
                            move || cover_url.get(),
                            move || title.get(),
                            36.0,
                        ))
                        .child(
                            text(move || title.get())
                                .flex_1()
                                .min_w(px(160.0))
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || artist.get())
                                .w(px(180.0))
                                .flex_shrink_0()
                                .truncate()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || album.get())
                                .w(px(180.0))
                                .flex_shrink_0()
                                .truncate()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || track_pos.get())
                                .w(px(64.0))
                                .flex_shrink_0()
                                .text_right()
                                .tabular_nums()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || release_date.get())
                                .w(px(96.0))
                                .flex_shrink_0()
                                .text_right()
                                .tabular_nums()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || added.get())
                                .w(px(96.0))
                                .flex_shrink_0()
                                .text_right()
                                .tabular_nums()
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                    move || title.get(),
                    move |in_new_tab| {
                        let info = track.with_untracked(|t| {
                            t.as_ref().map(|t| (t.song_id.clone(), track_route(t)))
                        });
                        if let Some((song_id, route)) = info {
                            selected_song_id.set(Some(song_id));
                            if let Some(route) = route {
                                nav::open_route(route, in_new_tab);
                            }
                        }
                    },
                ),
            ),
        )
        .child(
            view()
                .w(px(104.0))
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_1()
                .child(
                    ui::ghost_button("Remove", move || {
                        let info = track.with_untracked(|t| {
                            t.as_ref().map(|t| {
                                (t.song_id.clone(), t.title.clone(), t.song_key.clone())
                            })
                        });
                        let Some((song_id, song_title, song_key)) = info else {
                            return;
                        };
                        action_error.set(None);
                        if let Some(pid) = playlist_id.clone() {
                            playlists::remove_song(pid, song_id, move |res| {
                                if let Err(err) = res {
                                    action_error.set(Some(err));
                                }
                            });
                        } else {
                            ui::playlist_menu::remove_from_all_songs_with_prompt(
                                song_id, song_title, song_key,
                            );
                        }
                    })
                    .accessibility_label(move || {
                        SharedString::from(format!("Remove {}", title.get()))
                    }),
                )
                .child(ui::playlist_menu::row_more_button(
                    move || menu_key.get(),
                    move || SharedString::from(format!("More actions for {}", title.get())),
                    open_row_menu_btn,
                )),
        )
}
