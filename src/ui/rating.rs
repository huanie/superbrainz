//! Reusable CritiqueBrainz 1–5 star release rating trigger and anchored popover.

use nsh_base::{PopoverEvent, button, theme, toolbar};
use nsh_core::prelude::*;

use crate::{
    features::{
        auth::{self, Service, ServiceStatus},
        ratings,
    },
    ui,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RatingVariant {
    Hero,
    Compact,
}

/// Release hero rating trigger (`☆ Rate` / `★ 4/5`) with inline error text beside it.
pub fn release_rating_button(
    release_group_id: impl Fn() -> SharedString + Clone + 'static,
    title: impl Fn() -> SharedString + Clone + 'static,
) -> impl IntoElement {
    let open = signal(false);
    let hover_star = signal(None::<u8>);

    let rg_for_rating = release_group_id.clone();
    let rg_for_written = release_group_id.clone();
    let rg_for_error = release_group_id.clone();
    let rg_for_inline_error = release_group_id.clone();
    let rg_for_rate = release_group_id;

    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(rating_popover(
            RatingVariant::Hero,
            title,
            move || ratings::rating_for(rg_for_rating().as_str()),
            move || ratings::has_written_review(rg_for_written().as_str()),
            move || ratings::error_for(rg_for_error().as_str()),
            || auth::status(Service::CritiqueBrainz),
            move || open.get(),
            hover_star,
            move |next| {
                if !next {
                    hover_star.set(None);
                }
                open.set(next);
            },
            move |next_rating| ratings::set_rating(rg_for_rate().to_string(), next_rating),
            || auth::start_oauth(Service::CritiqueBrainz),
            || auth::cancel_pending(Service::CritiqueBrainz),
        ))
        .child(when(
            {
                let rg_id = rg_for_inline_error.clone();
                move || ratings::error_for(rg_id().as_str()).is_some()
            },
            move || {
                let rg_id = rg_for_inline_error.clone();
                ui::error_text(move || {
                    SharedString::from(ratings::error_for(rg_id().as_str()).unwrap_or_default())
                })
            },
        ))
}

/// Compact discography row rating trigger (`☆` / `★ 4`), using section-owned `open_rg_id` and
/// `hover_star` signals so recycled `virtual_list` cells hold no local signals.
pub fn discography_rating_button(
    release_group_id: impl Fn() -> SharedString + Clone + 'static,
    title: impl Fn() -> SharedString + Clone + 'static,
    open_rg_id: Signal<Option<SharedString>>,
    hover_star: Signal<Option<u8>>,
) -> impl IntoElement {
    let rg_for_rating = release_group_id.clone();
    let rg_for_written = release_group_id.clone();
    let rg_for_error = release_group_id.clone();
    let rg_for_open = release_group_id.clone();
    let rg_for_open_change = release_group_id.clone();
    let rg_for_rate = release_group_id;

    rating_popover(
        RatingVariant::Compact,
        title,
        move || ratings::rating_for(rg_for_rating().as_str()),
        move || ratings::has_written_review(rg_for_written().as_str()),
        move || ratings::error_for(rg_for_error().as_str()),
        || auth::status(Service::CritiqueBrainz),
        move || {
            let current_rg = rg_for_open();
            !current_rg.is_empty() && open_rg_id.with(|open| open.as_ref() == Some(&current_rg))
        },
        hover_star,
        move |next| {
            let current_rg = rg_for_open_change();
            if next {
                if !current_rg.is_empty() {
                    hover_star.set(None);
                    open_rg_id.set(Some(current_rg));
                }
            } else {
                hover_star.set(None);
                open_rg_id.update(|open| {
                    if open.as_ref() == Some(&current_rg) {
                        *open = None;
                    }
                });
            }
        },
        move |next_rating| {
            let current_rg = rg_for_rate();
            if !current_rg.is_empty() {
                ratings::set_rating(current_rg.to_string(), next_rating);
            }
        },
        || auth::start_oauth(Service::CritiqueBrainz),
        || auth::cancel_pending(Service::CritiqueBrainz),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rating_popover(
    variant: RatingVariant,
    title: impl Fn() -> SharedString + Clone + 'static,
    rating: impl Fn() -> Option<u8> + Clone + 'static,
    has_written_review: impl Fn() -> bool + Clone + 'static,
    error: impl Fn() -> Option<String> + Clone + 'static,
    auth_status: impl Fn() -> ServiceStatus + Clone + 'static,
    open: impl Fn() -> bool + Clone + 'static,
    hover_star: Signal<Option<u8>>,
    on_open_change: impl Fn(bool) + Clone + 'static,
    on_rate: impl Fn(Option<u8>) + Clone + 'static,
    on_connect: impl Fn() + Clone + 'static,
    on_cancel_connect: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    let trigger_ref = element_ref();
    let connect_ref = element_ref();
    let star_refs: [ElementRef; 5] = std::array::from_fn(|_| element_ref());

    let align = match variant {
        RatingVariant::Hero => Align::Start,
        RatingVariant::Compact => Align::End,
    };

    let open_for_popover = open.clone();
    let open_for_trigger = open;
    let on_open_change_for_popover = on_open_change.clone();
    let auth_for_open = auth_status.clone();
    let rating_for_open = rating.clone();

    let trigger_label = {
        let title = title.clone();
        let rating = rating.clone();
        move || {
            let name = title();
            match rating() {
                Some(score) if name.is_empty() => {
                    SharedString::from(format!("Your rating: {score} out of 5"))
                }
                Some(score) => {
                    SharedString::from(format!("Your rating for {name}: {score} out of 5"))
                }
                None if name.is_empty() => SharedString::from("Rate release"),
                None => SharedString::from(format!("Rate {name}")),
            }
        }
    };

    let trigger_text = {
        let rating = rating.clone();
        move || match (variant, rating()) {
            (RatingVariant::Hero, Some(score)) => SharedString::from(format!("★ {score}/5")),
            (RatingVariant::Hero, None) => SharedString::from("☆ Rate"),
            (RatingVariant::Compact, Some(score)) => SharedString::from(format!("★ {score}")),
            (RatingVariant::Compact, None) => SharedString::from("☆"),
        }
    };

    let is_rated = {
        let rating = rating.clone();
        move || rating().is_some()
    };

    let trigger_button = match variant {
        RatingVariant::Hero => button()
            .h_7()
            .px_2p5()
            .rounded(move || theme().radius)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || {
                if open_for_trigger() {
                    theme().accent
                } else {
                    theme().background
                }
            }),
        RatingVariant::Compact => button()
            .w(px(52.0))
            .h_7()
            .rounded_md()
            .bg(move || {
                if open_for_trigger() {
                    theme().muted
                } else {
                    theme().background.opacity(0.0)
                }
            }),
    }
    .element_ref(&trigger_ref)
    .accessibility_label(trigger_label)
    .items_center()
    .justify_center()
    .hover(move |style| {
        style.bg(move || match variant {
            RatingVariant::Hero => theme().accent,
            RatingVariant::Compact => theme().muted,
        })
    })
    .active(|style| style.opacity(ui::motion::PRESS_SUBTLE_OPACITY))
    .transition_colors()
    .duration(ui::motion::FAST_MS)
    .focus_visible(ui::focus_ring)
    .child(
        text(trigger_text)
            .tabular_nums()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || {
                if is_rated() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            }),
    );

    ui::styled_popover()
        .open(move || Some(open_for_popover()))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *event {
                on_open_change_for_popover(next);
            }
        })
        .on_open(move || {
            if matches!(auth_for_open(), ServiceStatus::Connected { .. }) {
                let idx = rating_for_open().map_or(0, |r| (r.clamp(1, 5) - 1) as usize);
                star_refs[idx].focus();
            } else {
                connect_ref.focus();
            }
        })
        .align(align)
        .trigger(trigger_button)
        .child(popover_content(
            rating,
            has_written_review,
            error,
            auth_status,
            hover_star,
            star_refs,
            connect_ref,
            trigger_ref,
            on_open_change,
            on_rate,
            on_connect,
            on_cancel_connect,
        ))
}

#[allow(clippy::too_many_arguments)]
fn popover_content(
    rating: impl Fn() -> Option<u8> + Clone + 'static,
    has_written_review: impl Fn() -> bool + Clone + 'static,
    error: impl Fn() -> Option<String> + Clone + 'static,
    auth_status: impl Fn() -> ServiceStatus + Clone + 'static,
    hover_star: Signal<Option<u8>>,
    star_refs: [ElementRef; 5],
    connect_ref: ElementRef,
    trigger_ref: ElementRef,
    on_open_change: impl Fn(bool) + Clone + 'static,
    on_rate: impl Fn(Option<u8>) + Clone + 'static,
    on_connect: impl Fn() + Clone + 'static,
    on_cancel_connect: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    let auth_check = auth_status.clone();
    view().p_3().gap_2().child(
        when(
            move || matches!(auth_check(), ServiceStatus::Connected { .. }),
            move || {
                signed_in_picker(
                    rating.clone(),
                    has_written_review.clone(),
                    error.clone(),
                    hover_star,
                    star_refs,
                    trigger_ref,
                    on_open_change.clone(),
                    on_rate.clone(),
                )
            },
        )
        .otherwise(move || {
            signed_out_prompt(
                auth_status.clone(),
                connect_ref,
                on_connect.clone(),
                on_cancel_connect.clone(),
            )
        }),
    )
}

#[allow(clippy::too_many_arguments)]
fn signed_in_picker(
    rating: impl Fn() -> Option<u8> + Clone + 'static,
    has_written_review: impl Fn() -> bool + Clone + 'static,
    error: impl Fn() -> Option<String> + Clone + 'static,
    hover_star: Signal<Option<u8>>,
    star_refs: [ElementRef; 5],
    trigger_ref: ElementRef,
    on_open_change: impl Fn(bool) + Clone + 'static,
    on_rate: impl Fn(Option<u8>) + Clone + 'static,
) -> impl IntoElement {
    let rating_for_readout = rating.clone();
    let rating_for_remove_when = rating.clone();
    let rating_for_stars = rating;
    let error_check = error.clone();
    let on_rate_remove = on_rate.clone();
    let on_close_remove = on_open_change.clone();

    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text("Your rating")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(move || match (hover_star.get(), rating_for_readout()) {
                        (Some(hovered), Some(current)) if hovered == current => {
                            SharedString::from("Remove")
                        }
                        (Some(hovered), _) => SharedString::from(format!("{hovered}/5")),
                        (None, Some(current)) => SharedString::from(format!("{current}/5")),
                        (None, None) => SharedString::from("Unrated"),
                    })
                    .tabular_nums()
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(star_picker(
            "Star rating",
            rating_for_stars.clone(),
            Some(hover_star),
            Some(star_refs),
            28.0,
            move |star| {
                let next = if rating_for_stars() == Some(star) {
                    None
                } else {
                    Some(star)
                };
                on_rate(next);
                on_open_change(false);
                trigger_ref.focus();
            },
        ))
        .child(when(
            move || rating_for_remove_when().is_some(),
            move || {
                let on_rate_remove = on_rate_remove.clone();
                let on_close_remove = on_close_remove.clone();
                let has_written = has_written_review.clone();
                view()
                    .gap_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(move || theme().border)
                    .child(
                        ui::ghost_button("Remove rating", move || {
                            on_rate_remove(None);
                            on_close_remove(false);
                            trigger_ref.focus();
                        })
                        .accessibility_label("Remove rating")
                        .self_start(),
                    )
                    .child(when(has_written, || {
                        text("Updates rating on your existing review.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    }))
            },
        ))
        .child(when(
            move || error_check().is_some(),
            move || {
                let error = error.clone();
                ui::error_text(move || SharedString::from(error().unwrap_or_default()))
            },
        ))
}

/// Shared CritiqueBrainz sign-in prompt used in both the rating popover and review composer.
pub fn critiquebrainz_connect_prompt(
    auth_status: impl Fn() -> ServiceStatus + Clone + 'static,
    connect_ref: Option<ElementRef>,
    on_connect: impl Fn() + Clone + 'static,
    on_cancel_connect: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    let status_waiting = auth_status.clone();
    let status_exchanging = auth_status.clone();
    let status_error = auth_status.clone();
    let status_error_text = auth_status.clone();
    let status_idle = auth_status;

    view()
        .gap_2()
        .child(when(
            move || {
                matches!(
                    status_idle(),
                    ServiceStatus::Disconnected | ServiceStatus::Error(_)
                )
            },
            move || {
                let on_connect = on_connect.clone();
                let btn = ui::outline_button("Connect CritiqueBrainz", on_connect)
                    .accessibility_label("Connect CritiqueBrainz")
                    .h_7()
                    .px_2p5()
                    .self_start();
                if let Some(ref r) = connect_ref {
                    btn.element_ref(r)
                } else {
                    btn
                }
            },
        ))
        .child(when(
            move || matches!(status_waiting(), ServiceStatus::WaitingForBrowser),
            move || {
                let on_cancel_connect = on_cancel_connect.clone();
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text("Waiting for browser approval…")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        ui::ghost_button("Cancel", on_cancel_connect)
                            .accessibility_label("Cancel CritiqueBrainz sign-in"),
                    )
            },
        ))
        .child(when(
            move || matches!(status_exchanging(), ServiceStatus::Exchanging),
            || {
                text("Verifying…")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || matches!(status_error(), ServiceStatus::Error(_)),
            move || {
                let status_error_text = status_error_text.clone();
                ui::error_text(move || match status_error_text() {
                    ServiceStatus::Error(message) => SharedString::from(message),
                    _ => SharedString::default(),
                })
            },
        ))
}

/// Shared 1–5 star rating toolbar for both the rating popover and review composer.
pub fn star_picker(
    accessibility_label: &'static str,
    rating: impl Fn() -> Option<u8> + Clone + 'static,
    hover_star: Option<Signal<Option<u8>>>,
    star_refs: Option<[ElementRef; 5]>,
    button_size: f32,
    on_select: impl Fn(u8) + Clone + 'static,
) -> impl IntoElement {
    let tb = toolbar()
        .accessibility_label(accessibility_label)
        .flex_row()
        .items_center()
        .gap_1();
    let tb = if let Some(hover) = hover_star {
        tb.on_mouse_leave(move |_: &MouseEvent| hover.set(None))
    } else {
        tb
    };
    tb.children((1..=5_u8).map(move |star| {
        let rating_for_selected = rating.clone();
        let rating_for_glyph = rating.clone();
        let rating_for_color = rating.clone();
        let on_select = on_select.clone();

        let is_filled = move || {
            let preview = hover_star
                .and_then(|h| h.get())
                .or_else(&rating_for_glyph)
                .unwrap_or(0);
            star <= preview
        };
        let is_filled_color = move || {
            let preview = hover_star
                .and_then(|h| h.get())
                .or_else(&rating_for_color)
                .unwrap_or(0);
            star <= preview
        };

        let mut btn = button()
            .size(px(button_size))
            .items_center()
            .justify_center()
            .rounded_sm()
            .selected(move || rating_for_selected() == Some(star))
            .accessibility_label(format!("Rate {star} out of 5"))
            .on_press(move || on_select(star))
            .hover(|style| style.bg(move || theme().accent))
            .when(!reduce_motion(), |b| b.active(|style| style.scale(0.94)))
            .when(reduce_motion(), |b| b.active(|style| style.opacity(ui::motion::PRESS_OPACITY)))
            .transition()
            .duration(ui::motion::FAST_MS)
            .focus_visible(ui::focus_ring);

        if let Some(refs) = star_refs {
            btn = btn.element_ref(&refs[(star - 1) as usize]);
        }
        if let Some(hover) = hover_star {
            btn = btn.on_mouse_enter(move |_: &MouseEvent| hover.set(Some(star)));
        }

        btn.child(
            text(move || if is_filled() { "★" } else { "☆" })
                .text_base()
                .text_color(move || {
                    if is_filled_color() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
    }))
}

fn signed_out_prompt(
    auth_status: impl Fn() -> ServiceStatus + Clone + 'static,
    connect_ref: ElementRef,
    on_connect: impl Fn() + Clone + 'static,
    on_cancel_connect: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    view()
        .w(px(228.0))
        .gap_2()
        .child(
            text("Connect CritiqueBrainz to rate releases.")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(critiquebrainz_connect_prompt(
            auth_status,
            Some(connect_ref),
            on_connect,
            on_cancel_connect,
        ))
}
