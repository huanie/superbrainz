//! Top-right MetaBrainz Accounts button and anchored popover for session-only connections.

use nsh_base::{Input, PopoverEvent, button, input, popover, theme};
use nsh_core::prelude::*;

use crate::{
    features::auth::{self, Service, ServiceStatus},
    ui,
};

pub fn accounts_button() -> impl IntoElement {
    let open = signal(false);

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *event {
                open.set(next);
            }
        })
        .align(Align::End)
        .offset(px(6.0))
        .trigger(
            button()
                .accessibility_label("MetaBrainz accounts")
                .h_9()
                .px_3()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || {
                    if open.get() {
                        theme().accent
                    } else {
                        theme().background
                    }
                })
                .hover(|style| style.bg(move || theme().accent))
                .active(|style| style.opacity(0.82))
                .transition_colors()
                .duration(ui::motion::FAST_MS)
                .focus_visible(ui::focus_ring)
                .child(
                    text(move || {
                        if auth::connected_count() > 0 {
                            "●"
                        } else {
                            "○"
                        }
                    })
                    .text_xs()
                    .text_color(move || {
                        if auth::connected_count() > 0 {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
                )
                .child(
                    text(move || {
                        let waiting = Service::ALL.iter().any(|&svc| {
                            matches!(
                                auth::status(svc),
                                ServiceStatus::WaitingForBrowser | ServiceStatus::Exchanging
                            )
                        });
                        if waiting {
                            return SharedString::from("Connecting…");
                        }
                        let count = auth::connected_count();
                        if count == 0 {
                            SharedString::from("Accounts")
                        } else if let Some(user) = auth::primary_username() {
                            if count > 1 {
                                SharedString::from(format!("@{user} · {count}/3"))
                            } else {
                                SharedString::from(format!("@{user}"))
                            }
                        } else {
                            SharedString::from(format!("{count}/3 connected"))
                        }
                    })
                    .tabular_nums()
                    .text_sm()
                    .text_color(move || theme().foreground),
                ),
        )
        .child(accounts_popover_content())
}

fn accounts_popover_content() -> impl IntoElement {
    view()
        .w(px(396.0))
        .max_w(px(440.0))
        .rounded_lg()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().popover)
        .shadow_md()
        .p_4()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text("MetaBrainz Accounts")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(ui::badge("Session only")),
        )
        .child(
            text("Connect MusicBrainz first — CritiqueBrainz and ListenBrainz reuse your browser login. Tokens stay in memory only.")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            scroll().w_full().max_h(px(460.0)).child(
                view()
                    .flex_col()
                    .gap_2()
                    .child(service_card(Service::MusicBrainz))
                    .child(service_card(Service::CritiqueBrainz))
                    .child(service_card(Service::ListenBrainz)),
            ),
        )
}

fn service_card(service: Service) -> impl IntoElement {
    let expanded = signal(false);
    let lb_token = signal(String::new());

    let start_connect = move || {
        if service.is_oauth() {
            auth::start_oauth(service);
        } else {
            expanded.update(|open| *open = !*open);
        }
    };

    ui::surface()
        .p_3()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_0p5()
                        .child(
                            text(service.name())
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(service.capability())
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(service_header_action(service, expanded, start_connect)),
        )
        .child(service_status_line(service))
        .child(when(
            move || {
                !service.is_oauth()
                    && expanded.get()
                    && !matches!(auth::status(service), ServiceStatus::Connected { .. })
            },
            move || listenbrainz_setup_drawer(expanded, lb_token),
        ))
}

fn service_header_action(
    service: Service,
    expanded: Signal<bool>,
    start_connect: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .child(when(
            move || {
                matches!(
                    auth::status(service),
                    ServiceStatus::Disconnected | ServiceStatus::Error(_)
                )
            },
            move || {
                let label = format!("Connect {}", service.name());
                compact_outline_button("Connect", label, start_connect)
            },
        ))
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::WaitingForBrowser),
            move || {
                ui::ghost_button("Cancel", move || auth::cancel_pending(service))
                    .accessibility_label(format!("Cancel {} sign-in", service.name()))
            },
        ))
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::Exchanging),
            || {
                text("Verifying…")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::Connected { .. }),
            move || {
                ui::ghost_button("Disconnect", move || {
                    expanded.set(false);
                    auth::disconnect(service);
                })
                .accessibility_label(format!("Disconnect {}", service.name()))
            },
        ))
}

fn service_status_line(service: Service) -> impl IntoElement {
    view()
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::Connected { .. }),
            move || {
                text(move || match auth::status(service) {
                    ServiceStatus::Connected { username } => {
                        SharedString::from(format!("Connected as @{username}"))
                    }
                    _ => SharedString::default(),
                })
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground)
            },
        ))
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::WaitingForBrowser),
            || {
                text("Waiting for browser approval…")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || matches!(auth::status(service), ServiceStatus::Error(_)),
            move || {
                ui::error_text(move || match auth::status(service) {
                    ServiceStatus::Error(message) => SharedString::from(message),
                    _ => SharedString::default(),
                })
            },
        ))
}

fn listenbrainz_setup_drawer(
    expanded: Signal<bool>,
    token: Signal<String>,
) -> impl IntoElement {
    let submit = move || {
        auth::connect_listenbrainz(token.get_untracked());
    };

    view()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(move || theme().border)
        .child(ui::external_link(
            Service::ListenBrainz.setup_link_label(),
            Service::ListenBrainz.setup_url(),
        ))
        .child(credential_input(
            token,
            "Paste ListenBrainz User Token",
            true,
            submit,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .pt_1()
                .child(ui::ghost_button("Hide", move || expanded.set(false)))
                .child(
                    button()
                        .on_press(submit)
                        .disabled(move || token.with(|v| v.trim().is_empty()))
                        .h_8()
                        .px_3()
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius)
                        .bg(move || theme().primary)
                        .active(|style| style.opacity(0.82))
                        .disabled_style(|style| style.opacity(0.5))
                        .transition_colors()
                        .duration(ui::motion::FAST_MS)
                        .focus_visible(ui::focus_ring)
                        .child(
                            text("Validate & connect")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary_foreground),
                        ),
                ),
        )
}

fn credential_input(
    value: Signal<String>,
    placeholder: &'static str,
    masked: bool,
    on_submit: impl Fn() + 'static,
) -> Input {
    input()
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .on_submit(move |_: &str| on_submit())
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().primary))
        .text_color(move || theme().foreground)
        .masked(masked)
        .h_8()
        .w_full()
        .px_2()
        .text_xs()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .focus(|style| style.border_color(move || theme().ring))
}

fn compact_outline_button(
    label: &'static str,
    a11y_label: String,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .h_7()
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(0.82))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .focus_visible(ui::focus_ring)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}
