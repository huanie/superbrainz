//! Shared modal dialog for creating and renaming playlists.

use nsh_base::{dialog, theme};
use nsh_core::prelude::*;

use crate::{
    features::playlists::{self, SongInput},
    ui,
};

#[derive(Clone)]
pub enum PlaylistAddTarget {
    Track(SongInput),
    Songs { title: String, songs: Vec<SongInput> },
    ReleaseGroup { rg_id: String, title: String },
}

#[derive(Clone)]
pub enum PlaylistDialogMode {
    NewPlaylist { target: Option<PlaylistAddTarget> },
    RenamePlaylist { playlist_id: String },
}

#[derive(Clone, Default)]
struct PlaylistDialogState {
    mode: Option<PlaylistDialogMode>,
    draft: String,
    busy: bool,
    error: Option<String>,
}

fn state() -> Signal<PlaylistDialogState> {
    global::<PlaylistDialogState>()
}

pub fn open_new_playlist(target: Option<PlaylistAddTarget>) {
    state().set(PlaylistDialogState {
        mode: Some(PlaylistDialogMode::NewPlaylist { target }),
        draft: String::new(),
        busy: false,
        error: None,
    });
}

pub fn open_rename_playlist(playlist_id: String, current_name: String) {
    state().set(PlaylistDialogState {
        mode: Some(PlaylistDialogMode::RenamePlaylist { playlist_id }),
        draft: current_name,
        busy: false,
        error: None,
    });
}

fn close_if_idle() {
    state().update(|s| {
        if !s.busy {
            s.mode = None;
            s.error = None;
        }
    });
}

fn submit_dialog() {
    let (mode, draft, busy) = state().with_untracked(|s| (s.mode.clone(), s.draft.clone(), s.busy));
    let Some(mode) = mode else {
        return;
    };
    if busy || draft.trim().is_empty() {
        return;
    }

    match mode {
        PlaylistDialogMode::NewPlaylist {
            target: Some(PlaylistAddTarget::ReleaseGroup { rg_id, title }),
        } => {
            state().set(PlaylistDialogState::default());
            playlists::create_playlist_and_add_release_group(draft, rg_id, title, |_| {});
        }
        PlaylistDialogMode::NewPlaylist {
            target: Some(PlaylistAddTarget::Track(song)),
        } => {
            let track_title = song.title.clone();
            state().update(|s| {
                s.busy = true;
                s.error = None;
            });
            playlists::create_and_add_songs(draft, vec![song], move |res| match res {
                Ok((summary, _)) => {
                    state().set(PlaylistDialogState::default());
                    ui::toast::show_success(format!(
                        "Added “{track_title}” to {}",
                        summary.name
                    ));
                }
                Err(err) => {
                    state().update(|s| {
                        s.busy = false;
                        s.error = Some(err);
                    });
                }
            });
        }
        PlaylistDialogMode::NewPlaylist {
            target: Some(PlaylistAddTarget::Songs { title, songs }),
        } => {
            state().update(|s| {
                s.busy = true;
                s.error = None;
            });
            playlists::create_and_add_songs(draft, songs, move |res| match res {
                Ok((summary, outcome)) => {
                    state().set(PlaylistDialogState::default());
                    let msg = if outcome.added == 0 {
                        format!("No tracks added from “{title}”")
                    } else if outcome.added == 1 {
                        format!("Added 1 track to {}", summary.name)
                    } else {
                        format!("Added {} tracks to {}", outcome.added, summary.name)
                    };
                    ui::toast::show_success(msg);
                }
                Err(err) => {
                    state().update(|s| {
                        s.busy = false;
                        s.error = Some(err);
                    });
                }
            });
        }
        PlaylistDialogMode::NewPlaylist { target: None } => {
            state().update(|s| {
                s.busy = true;
                s.error = None;
            });
            playlists::create_playlist(draft, move |res| match res {
                Ok(_) => state().set(PlaylistDialogState::default()),
                Err(err) => {
                    state().update(|s| {
                        s.busy = false;
                        s.error = Some(err);
                    });
                }
            });
        }
        PlaylistDialogMode::RenamePlaylist { playlist_id } => {
            state().update(|s| {
                s.busy = true;
                s.error = None;
            });
            playlists::rename_playlist(playlist_id, draft, move |res| match res {
                Ok(()) => state().set(PlaylistDialogState::default()),
                Err(err) => {
                    state().update(|s| {
                        s.busy = false;
                        s.error = Some(err);
                    });
                }
            });
        }
    }
}

/// Mounts the shared modal dialog for creating or renaming a playlist.
pub fn playlist_dialog_host() -> impl IntoElement {
    let draft_signal = signal(String::new());
    let input_ref = element_ref();

    effect(move || {
        let store_draft = state().with(|s| s.draft.clone());
        if draft_signal.get_untracked() != store_draft {
            draft_signal.set(store_draft);
        }
    });
    effect(move || {
        let next = draft_signal.get();
        state().update(|s| {
            if s.draft != next {
                s.draft = next;
            }
        });
    });

    when(
        move || state().with(|s| s.mode.is_some()),
        move || {
            let heading_text = move || {
                state().with(|s| match &s.mode {
                    Some(PlaylistDialogMode::RenamePlaylist { .. }) => {
                        SharedString::from("Rename playlist")
                    }
                    _ => SharedString::from("New playlist"),
                })
            };
            let confirm_text = move || {
                state().with(|s| match &s.mode {
                    Some(PlaylistDialogMode::RenamePlaylist { .. }) => SharedString::from("Save"),
                    _ => SharedString::from("Create"),
                })
            };

            dialog()
                .animation(if reduce_motion() {
                    ModalAnimation::None
                } else {
                    ModalAnimation::Fade
                })
                .label(heading_text)
                .on_cancel(close_if_idle)
                .on_open(move || input_ref.focus())
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .child(
                            view()
                                .absolute()
                                .inset_0()
                                .bg(move || theme().background.opacity(0.65))
                                .on_press(close_if_idle),
                        )
                        .child(
                            ui::surface()
                                .w(px(360.0))
                                .p_5()
                                .gap_3()
                                .shadow_lg()
                                .child(
                                    text(heading_text)
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    ui::text_input(draft_signal, "Playlist name")
                                        .element_ref(&input_ref)
                                        .on_submit(move |_: &str| submit_dialog())
                                        .h_9()
                                        .w_full()
                                        .px_2p5()
                                        .text_sm()
                                        .rounded(move || theme().radius)
                                        .border_1()
                                        .border_color(move || theme().input),
                                )
                                .child(when(
                                    move || state().with(|s| s.error.is_some()),
                                    move || {
                                        ui::error_text(move || {
                                            SharedString::from(
                                                state().with(|s| s.error.clone()).unwrap_or_default(),
                                            )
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
                                        .child(
                                            ui::ghost_button("Cancel", close_if_idle)
                                                .disabled(move || state().with(|s| s.busy)),
                                        )
                                        .child(
                                            ui::primary_button(confirm_text, submit_dialog)
                                                .h_8()
                                                .px_3()
                                                .disabled(move || {
                                                    state().with(|s| {
                                                        s.busy || s.draft.trim().is_empty()
                                                    })
                                                }),
                                        ),
                                ),
                        ),
                )
        },
    )
}
