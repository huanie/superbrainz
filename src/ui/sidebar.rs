use std::{cell::RefCell, rc::Rc};

use nsh_base::{button, theme};
use nsh_core::{
    element::desktop::{MenuItem, popup_menu_at},
    prelude::*,
};

use crate::{
    features::playlists::{self, PlaylistSummary},
    nav::{self, Route},
    ui,
};

const WIDTH: f32 = 240.0;
const DRAG_SLOP_PX: f32 = 6.0;

#[derive(Clone, Debug, PartialEq)]
struct DragState {
    moving_id: String,
    slot: usize,
    line_y: Option<f32>,
}

#[derive(Clone)]
struct MeasuredRow {
    top_y: f32,
    bottom_y: f32,
    center_y: f32,
}

#[derive(Clone)]
struct MeasuredList {
    list_top_y: f32,
    rows: Vec<MeasuredRow>,
}

/// The shell's always-visible navigation column.
pub fn sidebar() -> impl IntoElement {
    view()
        .w(px(WIDTH))
        .flex_shrink_0()
        .flex_col()
        .border_r_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(
            view()
                .w(px(WIDTH))
                .flex_col()
                .gap_1()
                .px_3()
                .pt_4()
                .pb_2()
                .child(sidebar_label("Library"))
                .child(sidebar_item(
                    "⌂",
                    "Home",
                    |in_new_tab| {
                        if in_new_tab {
                            nav::home_in_new_tab();
                        } else {
                            nav::home();
                        }
                    },
                    nav::active_is_home,
                ))
                .child(sidebar_item(
                    "▥",
                    "Charts",
                    |in_new_tab| nav::open_route(Route::Charts, in_new_tab),
                    || nav::active_route_is(&Route::Charts),
                ))
                .child(sidebar_item(
                    "♪",
                    "All songs",
                    |in_new_tab| nav::open_route(Route::AllSongs, in_new_tab),
                    || nav::active_route_is(&Route::AllSongs),
                ))
                .child(sidebar_item(
                    "⭳",
                    "Imported",
                    |in_new_tab| nav::open_route(Route::Imported, in_new_tab),
                    || nav::active_route_is(&Route::Imported),
                )),
        )
        .child(view().h(px(1.0)).mx_3().my_1().bg(move || theme().border))
        .child(playlists_section())
}

fn playlists_section() -> impl IntoElement {
    let list_ref = element_ref();
    let row_refs: Rc<RefCell<Vec<(String, ElementRef)>>> = Rc::new(RefCell::new(Vec::new()));
    let drag: Signal<Option<DragState>> = signal(None);
    let measured: Stored<Option<MeasuredList>> = stored(None);

    let open_empty_menu = move |at: Point<Points>| {
        let items = vec![
            MenuItem::new("New Playlist…")
                .on_select(|| ui::playlist_dialog::open_new_playlist(None)),
        ];
        Owner::detached().run(|| {
            spawn(async move {
                let _ = popup_menu_at(items, at).await;
            });
        });
    };

    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .px_3()
        .pt_2()
        .pb_3()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .pl_3()
                .pr_1()
                .pb_1()
                .child(
                    text("Playlists")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    button()
                        .accessibility_label("New playlist")
                        .on_press(|| ui::playlist_dialog::open_new_playlist(None))
                        .size(px(24.0))
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .hover(|s| s.bg(move || theme().sidebar_accent))
                        .active(|s| s.opacity(ui::motion::PRESS_SUBTLE_OPACITY))
                        .transition_colors()
                        .duration(ui::motion::FAST_MS)
                        .focus_visible(ui::focus_ring)
                        .child(
                            text("+")
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(when(
            || !playlists::is_loading() && playlists::load_error().is_some(),
            || {
                view().px_3().py_1().child(ui::inline_error(
                    || SharedString::from(playlists::load_error().unwrap_or_default()),
                    "Retry loading playlists",
                    playlists::reload,
                ))
            },
        ))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .label("Playlists")
                .on_context_menu(move |event: &ContextMenuEvent| {
                    open_empty_menu(event.page_position);
                })
                .child(
                    view()
                        .relative()
                        .w_full()
                        .min_h(px(120.0))
                        .flex_col()
                        .gap_0p5()
                        .element_ref(&list_ref)
                        .child(each(
                            playlists::playlists,
                            |p| p.id.clone(),
                            move |entry, index| {
                                playlist_sidebar_row(
                                    entry,
                                    index,
                                    list_ref,
                                    row_refs.clone(),
                                    drag,
                                    measured,
                                )
                            },
                        ))
                        .child(when(
                            move || {
                                drag.with(|d| d.as_ref().and_then(|s| s.line_y).is_some())
                            },
                            move || {
                                view()
                                    .absolute()
                                    .left_1()
                                    .right_1()
                                    .h(px(2.0))
                                    .rounded_full()
                                    .pointer_events(PointerEvents::None)
                                    .bg(move || theme().ring)
                                    .style_with(move |s| {
                                        let y = drag
                                            .with(|d| d.as_ref().and_then(|st| st.line_y))
                                            .unwrap_or(0.0);
                                        s.top(px(y - 1.0))
                                    })
                            },
                        )),
                ),
        )
}

fn resolve_slot(m: &MeasuredList, pointer_y: f32) -> (usize, f32) {
    if m.rows.is_empty() {
        return (0, 0.0);
    }
    let slot = m
        .rows
        .iter()
        .position(|r| pointer_y < r.center_y)
        .unwrap_or(m.rows.len());
    let line_page_y = if slot == 0 {
        m.rows[0].top_y
    } else if slot >= m.rows.len() {
        m.rows[m.rows.len() - 1].bottom_y
    } else {
        (m.rows[slot - 1].bottom_y + m.rows[slot].top_y) * 0.5
    };
    (slot, line_page_y - m.list_top_y)
}

fn playlist_sidebar_row(
    entry: ReadSignal<PlaylistSummary>,
    index: ReadSignal<usize>,
    list_ref: ElementRef,
    row_refs: Rc<RefCell<Vec<(String, ElementRef)>>>,
    drag: Signal<Option<DragState>>,
    measured: Stored<Option<MeasuredList>>,
) -> impl IntoElement {
    let pid = entry.get_untracked().id;
    let me = element_ref();
    row_refs.borrow_mut().push((pid.clone(), me));
    {
        let pid_cleanup = pid.clone();
        let row_refs_cleanup = row_refs.clone();
        cleanup(move || {
            row_refs_cleanup
                .borrow_mut()
                .retain(|(id, r)| !(*id == pid_cleanup && *r == me));
        });
    }

    let pid_for_selected = pid.clone();
    let pid_for_open = pid.clone();
    let pid_for_menu = pid.clone();
    let pid_for_drag = pid.clone();
    let pid_for_dim = pid.clone();

    let name = move || SharedString::from(entry.get().name);
    let selected = move || nav::active_route_is(&Route::Playlist(pid_for_selected.clone()));
    let is_dragging_self =
        move || drag.with(|d| d.as_ref().is_some_and(|st| st.moving_id == pid_for_dim));

    let row_refs_grant = row_refs.clone();
    let pid_grant = pid_for_drag.clone();
    let pid_release = pid_for_drag;

    let open_row_menu = move |at: Point<Points>| {
        let cur = entry.get_untracked();
        let all = playlists::playlists();
        let ordered_ids: Vec<String> = all.iter().map(|p| p.id.clone()).collect();
        let pos = ordered_ids.iter().position(|id| id == &cur.id);
        let can_up = pos.is_some_and(|i| i > 0);
        let can_down = pos.is_some_and(|i| i + 1 < ordered_ids.len());

        let id_open = cur.id.clone();
        let id_up = cur.id.clone();
        let ids_up = ordered_ids.clone();
        let id_down = cur.id.clone();
        let ids_down = ordered_ids;
        let id_rename = cur.id.clone();
        let name_rename = cur.name.clone();
        let id_delete = cur.id.clone();
        let name_delete = cur.name.clone();

        let items = vec![
            MenuItem::new("Open in New Tab")
                .on_select(move || nav::open_in_new_tab(Route::Playlist(id_open.clone()))),
            MenuItem::separator(),
            MenuItem::new("Move Up")
                .disabled(!can_up)
                .on_select(move || {
                    if let Some(next) = playlists::move_playlist_by(&ids_up, &id_up, -1) {
                        playlists::reorder_playlists(next, |res| {
                            if let Err(err) = res {
                                ui::toast::show_error(err);
                            }
                        });
                    }
                }),
            MenuItem::new("Move Down")
                .disabled(!can_down)
                .on_select(move || {
                    if let Some(next) = playlists::move_playlist_by(&ids_down, &id_down, 1) {
                        playlists::reorder_playlists(next, |res| {
                            if let Err(err) = res {
                                ui::toast::show_error(err);
                            }
                        });
                    }
                }),
            MenuItem::separator(),
            MenuItem::new("Rename…").on_select(move || {
                ui::playlist_dialog::open_rename_playlist(id_rename.clone(), name_rename.clone());
            }),
            MenuItem::new("Delete…")
                .destructive(true)
                .on_select(move || {
                    let pid = id_delete.clone();
                    let pl_name = name_delete.clone();
                    Owner::detached().run(|| {
                        spawn(async move {
                            let confirmed = ui::confirm_dialog(
                                format!("Delete “{pl_name}”?"),
                                "Songs saved to All songs or other playlists are unaffected.",
                                "Cancel",
                                "Delete",
                            )
                            .await;
                            if confirmed {
                                let was_open =
                                    nav::active_route_is(&Route::Playlist(pid.clone()));
                                playlists::delete_playlist(pid, move |res| match res {
                                    Ok(()) => {
                                        if was_open {
                                            nav::open(Route::AllSongs);
                                        }
                                    }
                                    Err(err) => ui::toast::show_error(err),
                                });
                            }
                        });
                    });
                }),
            MenuItem::separator(),
            MenuItem::new("New Playlist…")
                .on_select(|| ui::playlist_dialog::open_new_playlist(None)),
        ];

        let menu_key = SharedString::from(format!("sidebar-playlist:{}", pid_for_menu));
        ui::playlist_menu::show_popup_menu(Some(menu_key), items, at);
    };

    let trigger = ui::new_tab_trigger_without_context_menu(
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .w_full()
            .h_9()
            .px_3()
            .rounded_md()
            .text_color(move || theme().sidebar_foreground)
            .bg(move || {
                if selected() {
                    theme().sidebar_accent
                } else {
                    theme().sidebar
                }
            })
            .style_when(is_dragging_self, |s| s.opacity(0.45))
            .hover(|style| style.bg(move || theme().sidebar_accent))
            .active(|style| style.bg(move || theme().sidebar_accent))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(
                text("♫")
                    .w(px(20.0))
                    .text_center()
                    .text_color(move || theme().muted_foreground),
            )
            .child(text(name.clone()).truncate().flex_1().text_sm()),
        name,
        move |in_new_tab| nav::open_route(Route::Playlist(pid_for_open.clone()), in_new_tab),
    );

    view()
        .element_ref(&me)
        .w_full()
        .on_context_menu(move |event: &ContextMenuEvent| {
            open_row_menu(event.page_position);
        })
        .claim_touches(TouchClaim::on_move().ask(move |request: &ClaimRequest| {
            let d = request.event.gesture.delta;
            if d.x.0.hypot(d.y.0) >= DRAG_SLOP_PX {
                request.claim();
            }
        }))
        .keep_touches(true)
        .on_responder_grant(move |e: &ResponderEvent| {
            let start_slot = index.get_untracked();
            let pointer_y = e.page.y.0;
            drag.set(Some(DragState {
                moving_id: pid_grant.clone(),
                slot: start_slot,
                line_y: None,
            }));
            measured.replace(None);
            let ordered_ids: Vec<String> = playlists::playlists()
                .into_iter()
                .map(|p| p.id)
                .collect();
            let refs_snapshot: Vec<(String, ElementRef)> = {
                let map = row_refs_grant.borrow();
                ordered_ids
                    .into_iter()
                    .filter_map(|id| map.iter().find(|(k, _)| *k == id).cloned())
                    .collect()
            };
            Owner::detached().run(|| {
                spawn(async move {
                    let list_m = list_ref.measure().await;
                    let mut rows = Vec::with_capacity(refs_snapshot.len());
                    for (_id, r) in refs_snapshot {
                        if let Some(m) = r.measure().await {
                            let top_y = m.page.y.0;
                            let bottom_y = top_y + m.frame.size.height.0;
                            rows.push(MeasuredRow {
                                top_y,
                                bottom_y,
                                center_y: (top_y + bottom_y) * 0.5,
                            });
                        }
                    }
                    let list_top_y = list_m.map_or(0.0, |m| m.page.y.0);
                    let m_list = MeasuredList { list_top_y, rows };
                    let (slot, line_y) = resolve_slot(&m_list, pointer_y);
                    measured.replace(Some(m_list));
                    drag.update(|d| {
                        if let Some(st) = d {
                            st.slot = slot;
                            st.line_y = Some(line_y);
                        }
                    });
                });
            });
        })
        .on_responder_move(move |e: &ResponderEvent| {
            let pointer_y = e.page.y.0;
            let resolved = measured.with(|m| m.as_ref().map(|ml| resolve_slot(ml, pointer_y)));
            if let Some((slot, line_y)) = resolved {
                drag.update(|d| {
                    if let Some(st) = d {
                        st.slot = slot;
                        st.line_y = Some(line_y);
                    }
                });
            }
        })
        .on_responder_release(move |e: &ResponderEvent| {
            let pointer_y = e.page.y.0;
            let final_slot = measured
                .with(|m| m.as_ref().map(|ml| resolve_slot(ml, pointer_y).0))
                .or_else(|| drag.with_untracked(|d| d.as_ref().map(|st| st.slot)));
            drag.set(None);
            measured.replace(None);
            if let Some(slot) = final_slot {
                let ids: Vec<String> = playlists::playlists()
                    .into_iter()
                    .map(|p| p.id)
                    .collect();
                if let Some(next) = playlists::move_to_slot(&ids, &pid_release, slot) {
                    playlists::reorder_playlists(next, |res| {
                        if let Err(err) = res {
                            ui::toast::show_error(err);
                        }
                    });
                }
            }
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            drag.set(None);
            measured.replace(None);
        })
        .child(trigger)
}

fn sidebar_item(
    icon: &'static str,
    label: &'static str,
    on_press: impl Fn(bool) + Clone + 'static,
    selected: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    ui::new_tab_trigger(
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .w_full()
            .h_10()
            .px_3()
            .rounded_md()
            .text_color(move || theme().sidebar_foreground)
            .bg(move || {
                if selected() {
                    theme().sidebar_accent
                } else {
                    theme().sidebar
                }
            })
            .hover(|style| style.bg(move || theme().sidebar_accent))
            .active(|style| style.bg(move || theme().sidebar_accent))
            .transition_colors()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring)
            .child(text(icon).w(px(20.0)).text_center())
            .child(text(label).text_sm()),
        label,
        on_press,
    )
}

fn sidebar_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || theme().muted_foreground)
        .px_3()
        .pb_2()
}
