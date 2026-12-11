//! Shared native desktop context menus and quiet `⋯` action triggers for track and album cards.

use nsh_base::{button, theme};
use nsh_core::{
    element::desktop::{MenuItem, popup_menu_at},
    prelude::*,
};

use crate::{
    features::playlists::{self, BatchAddOutcome, SongInput},
    nav::{self, Route},
    ui::{self, playlist_dialog::PlaylistAddTarget},
};

#[derive(Clone, Default)]
struct ActiveMenuState {
    open_key: Option<SharedString>,
}

fn active_menu_state() -> Signal<ActiveMenuState> {
    global::<ActiveMenuState>()
}

pub fn is_menu_open(key: &str) -> bool {
    active_menu_state().with(|s| s.open_key.as_deref() == Some(key))
}

/// Shows a native popup menu at `at` and tracks `open_key` until the menu closes.
pub fn show_popup_menu(
    menu_key: Option<SharedString>,
    items: Vec<MenuItem>,
    at: Point<Points>,
) {
    active_menu_state().update(|s| s.open_key = menu_key.clone());
    Owner::detached().run(|| {
        spawn(async move {
            let _ = popup_menu_at(items, at).await;
            active_menu_state().update(|s| {
                if s.open_key == menu_key {
                    s.open_key = None;
                }
            });
        });
    });
}

/// Measures `trigger_ref` and invokes `open_at` anchored directly below it.
pub fn open_menu_below(
    trigger_ref: ElementRef,
    open_at: impl FnOnce(Point<Points>) + 'static,
) {
    Owner::detached().run(|| {
        spawn(async move {
            if let Some(m) = trigger_ref.measure().await {
                let pos = point(m.page.x, m.page.y + m.frame.size.height + px(4.0));
                open_at(pos);
            }
        });
    });
}

/// Quiet `⋯` row action button, hidden at rest and revealed on row hover, keyboard focus, or open menu.
pub fn row_more_button(
    menu_key: impl Fn() -> Option<SharedString> + Clone + 'static,
    a11y_label: impl Fn() -> SharedString + 'static,
    on_open_at: impl Fn(Point<Points>) + Clone + 'static,
) -> impl IntoElement {
    let btn_ref = element_ref();
    let key_for_opacity = menu_key.clone();
    let key_for_bg = menu_key;

    let is_open_opacity = move || key_for_opacity().is_some_and(|k| is_menu_open(k.as_ref()));
    let is_open_bg = move || key_for_bg().is_some_and(|k| is_menu_open(k.as_ref()));

    button()
        .element_ref(&btn_ref)
        .accessibility_label(a11y_label)
        .size(px(28.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .opacity(0.0)
        .style_when(is_open_opacity, |s| s.opacity(1.0))
        .group_hover(|s| s.opacity(1.0))
        .group_focus_within(|s| s.opacity(1.0))
        .focus_visible(|s| ui::focus_ring(s).opacity(1.0))
        .bg(move || {
            if is_open_bg() {
                theme().muted
            } else {
                theme().background.opacity(0.0)
            }
        })
        .hover(|s| s.bg(move || theme().muted))
        .active(|s| s.opacity(ui::motion::PRESS_SUBTLE_OPACITY))
        .transition()
        .duration(ui::motion::FAST_MS)
        .on_press(move || {
            let on_open_at = on_open_at.clone();
            open_menu_below(btn_ref, on_open_at);
        })
        .child(
            text("⋯")
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
}

#[derive(Clone)]
pub enum TrackRemoval {
    FromPlaylist {
        playlist_id: String,
    },
    FromAllSongs,
}

#[derive(Clone)]
pub enum AlbumMenuTarget {
    LoadedRelease {
        title: String,
        songs: Vec<SongInput>,
    },
    ReleaseGroup {
        rg_id: String,
        title: String,
    },
}

pub fn open_track_menu(
    song: SongInput,
    song_id: Option<String>,
    open_route: Option<Route>,
    removal: Option<TrackRemoval>,
    menu_key: Option<SharedString>,
    at: Point<Points>,
) {
    let mut items = Vec::new();
    if let Some(route) = open_route {
        items.push(MenuItem::new("Open in New Tab").on_select(move || nav::open_in_new_tab(route.clone())));
        items.push(MenuItem::separator());
    }

    let in_library = playlists::is_in_library(&song.song_key);
    let lib_song = song.clone();
    items.push(
        MenuItem::new("Save to All Songs")
            .checked(in_library)
            .on_select(move || {
                let title = lib_song.title.clone();
                playlists::toggle_song_in_library(lib_song.clone(), move |res| match res {
                    Ok(true) => ui::toast::show_success(format!("Saved “{title}” to All songs")),
                    Ok(false) => {
                        ui::toast::show_success(format!("Removed “{title}” from All songs"))
                    }
                    Err(err) => ui::toast::show_error(err),
                });
            }),
    );

    let all_playlists = playlists::playlists();
    let memberships = playlists::playlists_for_song(&song.song_key);
    let mut submenu_items = Vec::new();
    for pl in &all_playlists {
        let pl_id = pl.id.clone();
        let pl_name = pl.name.clone();
        let pl_song = song.clone();
        let checked = memberships.contains(&pl.id);
        submenu_items.push(MenuItem::new(pl.name.clone()).checked(checked).on_select(
            move || {
                let title = pl_song.title.clone();
                let name = pl_name.clone();
                playlists::toggle_song(pl_id.clone(), pl_song.clone(), move |res| match res {
                    Ok(true) => {
                        ui::toast::show_success(format!("Added “{title}” to {name}"))
                    }
                    Ok(false) => {
                        ui::toast::show_success(format!("Removed “{title}” from {name}"))
                    }
                    Err(err) => ui::toast::show_error(err),
                });
            },
        ));
    }
    if !all_playlists.is_empty() {
        submenu_items.push(MenuItem::separator());
    }
    let new_song = song.clone();
    submenu_items.push(MenuItem::new("New Playlist…").on_select(move || {
        ui::playlist_dialog::open_new_playlist(Some(PlaylistAddTarget::Track(new_song.clone())));
    }));
    items.push(MenuItem::submenu("Add to Playlist", submenu_items));

    if let (Some(removal), Some(sid)) = (removal, song_id) {
        items.push(MenuItem::separator());
        match removal {
            TrackRemoval::FromPlaylist { playlist_id } => {
                items.push(
                    MenuItem::new("Remove from Playlist")
                        .destructive(true)
                        .on_select(move || {
                            playlists::remove_song(playlist_id.clone(), sid.clone(), |res| {
                                if let Err(err) = res {
                                    ui::toast::show_error(err);
                                }
                            });
                        }),
                );
            }
            TrackRemoval::FromAllSongs => {
                let title = song.title.clone();
                let song_key = song.song_key.clone();
                items.push(
                    MenuItem::new("Remove from All Songs…")
                        .destructive(true)
                        .on_select(move || {
                            remove_from_all_songs_with_prompt(
                                sid.clone(),
                                title.clone(),
                                song_key.clone(),
                            );
                        }),
                );
            }
        }
    }

    show_popup_menu(menu_key, items, at);
}

/// Removes a song from `All songs`, prompting first if it belongs to any user playlists.
pub fn remove_from_all_songs_with_prompt(song_id: String, title: String, song_key: String) {
    let playlist_count = playlists::song_playlist_count(&song_key);
    if playlist_count == 0 {
        playlists::remove_song_from_all(song_id, |res| {
            if let Err(err) = res {
                ui::toast::show_error(err);
            }
        });
        return;
    }

    Owner::detached().run(|| {
        spawn(async move {
            let count_text = ui::pluralize(playlist_count, "playlist", "playlists");
            let confirmed = ui::confirm_dialog(
                format!("Remove “{title}” from All songs?"),
                format!("This will also remove it from {count_text}."),
                "Cancel",
                "Remove",
            )
            .await;
            if confirmed {
                playlists::remove_song_from_all(song_id, |res| {
                    if let Err(err) = res {
                        ui::toast::show_error(err);
                    }
                });
            }
        });
    });
}

fn format_loaded_album_toast(target_name: &str, outcome: BatchAddOutcome) -> String {
    let total = outcome.added + outcome.already_present;
    if outcome.added == 0 {
        if total == 0 {
            format!("No tracks available to add to {target_name}")
        } else if total == 1 {
            format!("Track already in {target_name}")
        } else {
            format!("All {total} tracks already in {target_name}")
        }
    } else if outcome.added == 1 {
        format!("Added 1 track to {target_name}")
    } else {
        format!("Added {} tracks to {target_name}", outcome.added)
    }
}

pub fn open_album_menu(
    target: AlbumMenuTarget,
    open_route: Option<Route>,
    menu_key: Option<SharedString>,
    at: Point<Points>,
) {
    let mut items = Vec::new();
    if let Some(route) = open_route {
        items.push(
            MenuItem::new("Open in New Tab").on_select(move || nav::open_in_new_tab(route.clone())),
        );
        items.push(MenuItem::separator());
    }

    let lib_target = target.clone();
    items.push(MenuItem::new("Save Album to All Songs").on_select(move || match &lib_target {
        AlbumMenuTarget::LoadedRelease { songs, .. } => {
            if songs.is_empty() {
                ui::toast::show_error("No tracks with recordings found on this edition.");
                return;
            }
            playlists::add_songs_to_library(songs.clone(), |res| match res {
                Ok(outcome) => {
                    ui::toast::show_success(format_loaded_album_toast("All songs", outcome));
                }
                Err(err) => ui::toast::show_error(err),
            });
        }
        AlbumMenuTarget::ReleaseGroup { rg_id, title } => {
            playlists::add_release_group_to_library(rg_id.clone(), title.clone());
        }
    }));

    let all_playlists = playlists::playlists();
    let mut submenu_items = Vec::new();
    for pl in &all_playlists {
        let pl_id = pl.id.clone();
        let pl_name = pl.name.clone();
        let pl_target = target.clone();
        submenu_items.push(MenuItem::new(pl.name.clone()).on_select(move || match &pl_target {
            AlbumMenuTarget::LoadedRelease { songs, .. } => {
                if songs.is_empty() {
                    ui::toast::show_error("No tracks with recordings found on this edition.");
                    return;
                }
                let name = pl_name.clone();
                playlists::add_songs_to_playlist(pl_id.clone(), songs.clone(), move |res| {
                    match res {
                        Ok(outcome) => {
                            ui::toast::show_success(format_loaded_album_toast(&name, outcome));
                        }
                        Err(err) => ui::toast::show_error(err),
                    }
                });
            }
            AlbumMenuTarget::ReleaseGroup { rg_id, title } => {
                playlists::add_release_group_to_playlist(
                    pl_id.clone(),
                    pl_name.clone(),
                    rg_id.clone(),
                    title.clone(),
                );
            }
        }));
    }
    if !all_playlists.is_empty() {
        submenu_items.push(MenuItem::separator());
    }
    submenu_items.push(MenuItem::new("New Playlist…").on_select(move || {
        let dialog_target = match &target {
            AlbumMenuTarget::LoadedRelease { title, songs } => PlaylistAddTarget::Songs {
                title: title.clone(),
                songs: songs.clone(),
            },
            AlbumMenuTarget::ReleaseGroup { rg_id, title } => PlaylistAddTarget::ReleaseGroup {
                rg_id: rg_id.clone(),
                title: title.clone(),
            },
        };
        ui::playlist_dialog::open_new_playlist(Some(dialog_target));
    }));
    items.push(MenuItem::submenu("Add to Playlist", submenu_items));

    show_popup_menu(menu_key, items, at);
}
