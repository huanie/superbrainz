use std::collections::HashSet;

use nsh_base::{PopoverEvent, button, theme};
use nsh_core::prelude::*;

use crate::{
    features::{
        auth::{self, Service, ServiceStatus},
        catalog::{
            self,
            types::{AverageRating, ReviewItem, ReviewSort, ReviewsResponse},
        },
        ratings::{self, REVIEW_MAX_CHARS, REVIEW_MIN_CHARS, UserReleaseRating},
    },
    pages::PagedList,
    ui::{
        self,
        markdown_editor::{EditorMode, markdown_editor, markdown_view},
    },
};

pub(super) const REVIEWS_PAGE_SIZE: usize = 10;
const REVIEW_COLLAPSE_CHARS: usize = 400;
const REVIEW_SORT_OPTIONS: &[(ReviewSort, &str)] = &[
    (ReviewSort::Popularity, "Most popular"),
    (ReviewSort::PublishedOn, "Newest"),
];

pub(super) fn reviews_section(
    release_group_id: String,
    sort: Signal<ReviewSort>,
    reviews_res: Resource<ReviewsResponse, String>,
) -> impl IntoElement {
    let list = PagedList::<ReviewItem>::new();
    let expanded_ids = signal(HashSet::<SharedString>::new());
    let report_popover_id = signal(None::<SharedString>);
    let confirming_report = signal(false);
    let composer_open = signal(false);
    let draft_text = signal(String::new());
    let draft_rating = signal(None::<u8>);
    let editor_mode = signal(EditorMode::Rich);
    let composer_error = signal(None::<String>);

    effect(move || {
        reviews_res.with(|res| {
            if let Some(data) = res {
                list.seed(data.reviews.clone(), data.count, data.reviews.len());
            }
        });
    });

    let initial_error =
        computed(move || (!reviews_res.loading()).then(|| reviews_res.error()).flatten());
    let is_refreshing = move || reviews_res.state() == ResourceState::Refreshing;

    let select_sort = move |next_sort: ReviewSort| {
        if sort.get_untracked() == next_sort {
            if untracked(|| reviews_res.state()) == ResourceState::Errored {
                list.exhausted.set(false);
                reviews_res.refetch();
            }
            return;
        }
        list.cancel();
        sort.set(next_sort);
    };

    let rg_for_load = release_group_id.clone();
    let load_more = move |force_retry: bool| {
        if untracked(|| reviews_res.loading())
            || untracked(|| reviews_res.state()) == ResourceState::Errored
        {
            return;
        }
        let rg_id = rg_for_load.clone();
        let request_sort = sort.get_untracked();
        list.load_more(
            force_retry,
            usize::MAX,
            |r| r.id.as_str(),
            move |offset| async move {
                let response =
                    catalog::release_reviews(rg_id, request_sort, REVIEWS_PAGE_SIZE, offset)
                        .await?;
                Ok((response.reviews, response.count))
            },
        );
    };

    let retry_initial = move || {
        list.cancel();
        reviews_res.refetch();
    };

    let rg_for_own = release_group_id.clone();
    let own_review = computed(move || ratings::written_review_for(&rg_for_own));

    let community_reviews = computed(move || {
        let own_id = own_review.with(|own| {
            own.as_ref()
                .map(|r| r.review_id.as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        });
        list.items.with(|items| match own_id.as_deref() {
            Some(id) => items.iter().filter(|r| r.id != id).cloned().collect(),
            None => items.clone(),
        })
    });

    let rg_for_open = release_group_id.clone();
    let open_composer = move || {
        let saved = ratings::review_text_for(&rg_for_open).unwrap_or_default();
        let has_unsaved = draft_text.with_untracked(|cur| {
            let trimmed = cur.trim();
            !trimmed.is_empty() && trimmed != saved.trim()
        });
        if !has_unsaved {
            draft_text.set(saved);
            draft_rating.set(ratings::rating_for(&rg_for_open));
        }
        composer_error.set(None);
        composer_open.set(true);
    };

    let open_from_header = open_composer.clone();
    let rg_for_composer = release_group_id;

    view()
        .gap_4()
        .border_t_1()
        .border_color(move || theme().border)
        .pt_7()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    view()
                        .gap_1()
                        .child(
                            text(move || {
                                if reviews_res.error().is_some() {
                                    return "Reviews".into();
                                }
                                reviews_res.with(|res| match res {
                                    Some(data) => format_reviews_heading(data.count),
                                    None => "Reviews".into(),
                                })
                            })
                            .role(AccessibilityRole::Header)
                            .tabular_nums()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                        )
                        .child(ui::body(
                            "CritiqueBrainz community reviews across all editions of this release.",
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(when(is_refreshing, || {
                            text("Updating…")
                                .label("Updating reviews")
                                .text_xs()
                                .text_color(move || theme().muted_foreground)
                        }))
                        .child(ui::segmented_tabs(
                            "Sort reviews",
                            sort,
                            REVIEW_SORT_OPTIONS,
                            select_sort,
                        ))
                        .child(when(
                            move || own_review.with(Option::is_none),
                            move || {
                                let open_from_header = open_from_header.clone();
                                ui::outline_button("Write review", move || {
                                    if composer_open.get_untracked() {
                                        composer_open.set(false);
                                    } else {
                                        open_from_header();
                                    }
                                })
                                .accessibility_label("Write a review")
                                .h_7()
                                .px_2p5()
                            },
                        )),
                ),
        )
        .child(
            when(
                move || composer_open.get(),
                move || {
                    review_composer(
                        rg_for_composer.clone(),
                        composer_open,
                        draft_text,
                        draft_rating,
                        editor_mode,
                        composer_error,
                    )
                },
            )
            .otherwise(move || {
                let open_from_card = open_composer.clone();
                when(
                    move || own_review.with(Option::is_some),
                    move || {
                        own_review_card(
                            own_review,
                            list.items,
                            expanded_ids,
                            open_from_card.clone(),
                        )
                    },
                )
            }),
        )
        .child(when(
            move || reviews_res.loading() && reviews_res.with(|res| res.is_none()),
            || ui::body("Loading reviews…"),
        ))
        .child(when(
            move || initial_error.with(Option::is_some),
            move || {
                ui::inline_error(
                    move || initial_error.get().unwrap_or_default(),
                    "Retry loading reviews",
                    retry_initial,
                )
            },
        ))
        .child(when(
            move || {
                !reviews_res.loading()
                    && initial_error.with(Option::is_none)
                    && own_review.with(Option::is_none)
                    && community_reviews.with(Vec::is_empty)
            },
            || ui::body("No written reviews for this release yet."),
        ))
        .child(when(
            move || community_reviews.with(|items| !items.is_empty()),
            move || {
                let load_more_on_scroll = load_more.clone();
                let load_more_for_retry = load_more.clone();
                view()
                    .style_when(is_refreshing, |style| style.opacity(ui::motion::REFRESH_DIM_OPACITY))
                    .transition_opacity()
                    .duration(ui::motion::FAST_MS)
                    .child(
                        virtual_list(move || community_reviews.with(Vec::len), move |at| {
                            let review = computed(move || {
                                community_reviews.with(|items| items.get(at.index()).cloned())
                            });
                            review_card(review, expanded_ids, report_popover_id, confirming_report)
                        })
                        .viewport(ListViewport::Parent)
                        .keys(move || {
                            community_reviews.with(|items| {
                                items.iter().map(|r| r.id.clone()).collect::<Vec<_>>()
                            })
                        })
                        .estimated_item_size(px(180.0))
                        .row_gap(px(16.0))
                        .load_more_threshold(0.35)
                        .on_load_more(move || load_more_on_scroll(false))
                        .footer(ui::infinite_load_footer(
                            list.loading_more,
                            list.error,
                            "Loading more reviews…",
                            "Retry loading more reviews",
                            move || load_more_for_retry(true),
                        )),
                    )
            },
        ))
}

fn own_review_card(
    own_review: Memo<Option<UserReleaseRating>>,
    community_items: Signal<Vec<ReviewItem>>,
    expanded_ids: Signal<HashSet<SharedString>>,
    on_edit: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    let matching_item = computed(move || {
        let id = own_review.with(|own| {
            own.as_ref()
                .map(|r| r.review_id.clone())
                .unwrap_or_default()
        });
        if id.is_empty() {
            return None;
        }
        community_items.with(|items| items.iter().find(|r| r.id == id).cloned())
    });

    let review_id = computed(move || {
        own_review.with(|own| {
            own.as_ref()
                .map(|r| SharedString::from(r.review_id.clone()))
                .unwrap_or_default()
        })
    });
    let author_name = || match auth::status(Service::CritiqueBrainz) {
        ServiceStatus::Connected { username } if !username.trim().is_empty() => {
            SharedString::from(username)
        }
        _ => SharedString::from("You"),
    };
    let rating_value = move || own_review.with(|own| own.as_ref().and_then(|r| r.rating));
    let published_on = move || {
        matching_item
            .with(|item| item.as_ref().and_then(|r| r.published_on.clone()))
            .or_else(|| own_review.with(|own| own.as_ref().and_then(|r| r.published_on.clone())))
            .map(SharedString::from)
    };
    let full_text = move || {
        own_review.with(|own| {
            own.as_ref()
                .and_then(|r| r.text.clone())
                .map(SharedString::from)
                .unwrap_or_default()
        })
    };
    let votes = move || {
        matching_item
            .with(|item| {
                item.as_ref()
                    .map(|r| (r.positive_votes, r.negative_votes))
            })
            .unwrap_or_else(|| {
                own_review.with(|own| {
                    own.as_ref()
                        .map_or((0, 0), |r| (r.positive_votes, r.negative_votes))
                })
            })
    };

    ui::surface()
        .p_4()
        .gap_3()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            text(author_name)
                                .select_text()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(ui::badge("Your review"))
                        .child(when(
                            move || rating_value().is_some(),
                            move || {
                                text(move || {
                                    rating_value()
                                        .map(format_star_rating)
                                        .unwrap_or_default()
                                })
                                .label(move || {
                                    rating_value()
                                        .map(|rating| {
                                            format!("Rated {} out of 5", rating.clamp(1, 5))
                                        })
                                        .unwrap_or_default()
                                })
                                .tabular_nums()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(when(
                            move || published_on().is_some(),
                            move || {
                                text(move || published_on().unwrap_or_default())
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(
                            ui::outline_button("Edit", on_edit)
                                .accessibility_label("Edit your review")
                                .h_7()
                                .px_2p5(),
                        ),
                ),
        )
        .child(review_body(review_id, full_text, author_name, expanded_ids))
        .child(review_votes(votes))
}

fn review_card(
    review: Memo<Option<ReviewItem>>,
    expanded_ids: Signal<HashSet<SharedString>>,
    report_popover_id: Signal<Option<SharedString>>,
    confirming_report: Signal<bool>,
) -> impl IntoElement {
    let review_id = computed(move || {
        review.with(|item| {
            item.as_ref()
                .map(|r| SharedString::from(r.id.clone()))
                .unwrap_or_default()
        })
    });
    let author_name = move || {
        review.with(|item| {
            item.as_ref()
                .map(|r| SharedString::from(r.author.clone()))
                .unwrap_or_default()
        })
    };
    let full_text = move || {
        review.with(|item| {
            item.as_ref()
                .map(|r| SharedString::from(r.text.clone()))
                .unwrap_or_default()
        })
    };
    let votes = move || {
        review.with(|item| {
            item.as_ref()
                .map_or((0, 0), |r| (r.positive_votes, r.negative_votes))
        })
    };
    let source_url = move || {
        review.with(|item| {
            item.as_ref()
                .and_then(|r| r.source_url.as_ref())
                .filter(|url| crate::features::is_safe_http_url(url))
                .cloned()
                .map(SharedString::from)
        })
    };

    ui::surface()
        .p_4()
        .gap_3()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_baseline()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_baseline()
                        .gap_2()
                        .child(
                            text(author_name)
                                .select_text()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(when(
                            move || {
                                review.with(|item| item.as_ref().is_some_and(|r| r.rating.is_some()))
                            },
                            move || {
                                text(move || {
                                    review.with(|item| {
                                        item.as_ref()
                                            .and_then(|r| r.rating)
                                            .map(format_star_rating)
                                            .unwrap_or_default()
                                    })
                                })
                                .label(move || {
                                    review.with(|item| {
                                        item.as_ref()
                                            .and_then(|r| r.rating)
                                            .map(|rating| {
                                                format!("Rated {} out of 5", rating.clamp(1, 5))
                                            })
                                            .unwrap_or_default()
                                    })
                                })
                                .tabular_nums()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                            },
                        )),
                )
                .child(when(
                    move || {
                        review.with(|item| {
                            item.as_ref()
                                .is_some_and(|r| r.published_on.is_some() || r.source.is_some())
                        })
                    },
                    move || {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_baseline()
                            .gap_1()
                            .child(when(
                                move || {
                                    review.with(|item| {
                                        item.as_ref().is_some_and(|r| r.published_on.is_some())
                                    })
                                },
                                move || {
                                    text(move || {
                                        review.with(|item| {
                                            item.as_ref()
                                                .and_then(|r| r.published_on.clone())
                                                .map(SharedString::from)
                                                .unwrap_or_default()
                                        })
                                    })
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                                },
                            ))
                            .child(when(
                                move || {
                                    review.with(|item| {
                                        item.as_ref().is_some_and(|r| {
                                            r.published_on.is_some() && r.source.is_some()
                                        })
                                    })
                                },
                                || {
                                    text("·")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground)
                                },
                            ))
                            .child(when(
                                move || {
                                    review.with(|item| {
                                        item.as_ref().is_some_and(|r| r.source.is_some())
                                    })
                                },
                                move || {
                                    let label = move || {
                                        review.with(|item| {
                                            SharedString::from(format!(
                                                "via {}",
                                                item.as_ref()
                                                    .and_then(|r| r.source.as_deref())
                                                    .unwrap_or_default()
                                            ))
                                        })
                                    };
                                    when(
                                        move || source_url().is_some(),
                                        move || ui::external_link(label, source_url),
                                    )
                                    .otherwise(move || {
                                        text(label)
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground)
                                    })
                                },
                            ))
                    },
                )),
        )
        .child(review_body(review_id, full_text, author_name, expanded_ids))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(review_votes(votes))
                .child(review_report_action(
                    review_id,
                    author_name,
                    report_popover_id,
                    confirming_report,
                )),
        )
        .child(when(
            move || {
                let id = review_id.get();
                !id.is_empty() && ratings::report_error_for(id.as_str()).is_some()
            },
            move || {
                ui::error_text(move || {
                    let id = review_id.get();
                    SharedString::from(ratings::report_error_for(id.as_str()).unwrap_or_default())
                })
            },
        ))
}

fn review_report_action(
    review_id: Memo<SharedString>,
    author_name: impl Fn() -> SharedString + Clone + 'static,
    report_popover_id: Signal<Option<SharedString>>,
    confirming_report: Signal<bool>,
) -> impl IntoElement {
    let report_a11y = move |author: SharedString| {
        let trimmed = author.trim();
        if trimmed.is_empty() {
            SharedString::from("Report review as spam")
        } else {
            SharedString::from(format!("Report review by {trimmed} as spam"))
        }
    };

    when(
        move || !review_id.with(|id| id.is_empty()),
        move || {
            let author_for_signed_in = author_name.clone();
            let author_for_signed_out = author_name.clone();
            when(
                move || ratings::is_review_reported(review_id.get().as_str()),
                || {
                    text("Reported")
                        .label("Review reported as spam")
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                },
            )
            .otherwise(move || {
                let author_for_signed_in = author_for_signed_in.clone();
                let author_for_signed_out = author_for_signed_out.clone();
                when(
                    || {
                        matches!(
                            auth::status(Service::CritiqueBrainz),
                            ServiceStatus::Connected { .. }
                        )
                    },
                    move || {
                        let author_for_dialog = author_for_signed_in.clone();
                        let author_for_a11y = author_for_signed_in.clone();
                        ui::ghost_button(
                            move || {
                                if ratings::is_reporting_review(review_id.get().as_str()) {
                                    SharedString::from("Reporting…")
                                } else {
                                    SharedString::from("Report")
                                }
                            },
                            move || {
                                let id = review_id.get_untracked();
                                if id.is_empty()
                                    || confirming_report.get_untracked()
                                    || ratings::is_reporting_review(id.as_str())
                                    || ratings::is_review_reported(id.as_str())
                                {
                                    return;
                                }
                                let author = author_for_dialog();
                                let description = if author.trim().is_empty() {
                                    "Flag this review as spam for CritiqueBrainz moderators."
                                        .to_owned()
                                } else {
                                    format!(
                                        "Flag {}'s review as spam for CritiqueBrainz moderators.",
                                        author.trim()
                                    )
                                };
                                confirming_report.set(true);
                                spawn(async move {
                                    let confirmed = ui::confirm_dialog(
                                        "Report review as spam?",
                                        description,
                                        "Cancel",
                                        "Report spam",
                                    )
                                    .await;
                                    confirming_report.set(false);
                                    if confirmed {
                                        ratings::report_review(id.to_string());
                                    }
                                });
                            },
                        )
                        .disabled(move || {
                            confirming_report.get()
                                || ratings::is_reporting_review(review_id.get().as_str())
                        })
                        .accessibility_label(move || Some(report_a11y(author_for_a11y())))
                    },
                )
                .otherwise(move || {
                    let author_for_a11y = author_for_signed_out.clone();
                    let is_open = move || {
                        let id = review_id.get();
                        !id.is_empty()
                            && report_popover_id.with(|open| open.as_ref() == Some(&id))
                    };
                    let trigger_btn = button()
                        .items_center()
                        .justify_center()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(move || {
                            if is_open() {
                                theme().accent
                            } else {
                                theme().background.opacity(0.0)
                            }
                        })
                        .hover(|style| style.bg(move || theme().accent))
                        .active(|style| {
                            style
                                .bg(move || theme().accent)
                                .opacity(ui::motion::PRESS_OPACITY)
                        })
                        .transition()
                        .duration(ui::motion::FAST_MS)
                        .focus_visible(ui::focus_ring)
                        .accessibility_label(move || Some(report_a11y(author_for_a11y())))
                        .child(
                            text("Report")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().muted_foreground),
                        );

                    ui::styled_popover()
                        .open(move || Some(is_open()))
                        .on_open_change(move |event: &PopoverEvent| {
                            if let PopoverEvent::OpenChange(next, _) = *event {
                                let id = review_id.get_untracked();
                                if next {
                                    if !id.is_empty() {
                                        report_popover_id.set(Some(id));
                                    }
                                } else {
                                    report_popover_id.update(|open| {
                                        if open.as_ref() == Some(&id) {
                                            *open = None;
                                        }
                                    });
                                }
                            }
                        })
                        .align(Align::End)
                        .trigger(trigger_btn)
                        .child(
                            view()
                                .w(px(228.0))
                                .p_3()
                                .gap_2()
                                .child(
                                    text("Connect CritiqueBrainz to report spam.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(ui::rating::critiquebrainz_connect_prompt(
                                    || auth::status(Service::CritiqueBrainz),
                                    None,
                                    || auth::start_oauth(Service::CritiqueBrainz),
                                    || auth::cancel_pending(Service::CritiqueBrainz),
                                )),
                        )
                })
            })
        },
    )
}

fn push_plain_word_sep(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
}

fn collect_plain_text(node: &markdown::mdast::Node, out: &mut String) {
    use markdown::mdast::Node;
    match node {
        Node::Text(t) => {
            for word in t.value.split_whitespace() {
                push_plain_word_sep(out);
                out.push_str(word);
            }
        }
        Node::InlineCode(c) => {
            for word in c.value.split_whitespace() {
                push_plain_word_sep(out);
                out.push_str(word);
            }
        }
        Node::Code(c) => {
            push_plain_word_sep(out);
            for word in c.value.split_whitespace() {
                push_plain_word_sep(out);
                out.push_str(word);
            }
            push_plain_word_sep(out);
        }
        Node::Image(img) => {
            for word in img.alt.split_whitespace() {
                push_plain_word_sep(out);
                out.push_str(word);
            }
        }
        Node::Break(_) | Node::ThematicBreak(_) => push_plain_word_sep(out),
        other => {
            let is_block = matches!(
                other,
                Node::Paragraph(_)
                    | Node::Heading(_)
                    | Node::Blockquote(_)
                    | Node::ListItem(_)
                    | Node::TableRow(_)
                    | Node::TableCell(_)
            );
            if is_block {
                push_plain_word_sep(out);
            }
            if let Some(children) = other.children() {
                for child in children {
                    collect_plain_text(child, out);
                }
            }
            if is_block {
                push_plain_word_sep(out);
            }
        }
    }
}

fn collapsed_review_preview(raw: &str, max_chars: usize) -> Option<SharedString> {
    let mut plain = String::new();
    match markdown::to_mdast(raw, &markdown::ParseOptions::gfm()) {
        Ok(root) => collect_plain_text(&root, &mut plain),
        Err(_) => {
            for word in raw.split_whitespace() {
                push_plain_word_sep(&mut plain);
                plain.push_str(word);
            }
        }
    }
    let trimmed = plain.trim();
    let (limit_idx, _) = trimmed.char_indices().nth(max_chars)?;
    let prefix = &trimmed[..limit_idx];
    let cut = prefix
        .rfind(' ')
        .filter(|&space_idx| space_idx > limit_idx / 2)
        .unwrap_or(limit_idx);
    Some(SharedString::from(format!("{}…", trimmed[..cut].trim_end())))
}

fn review_body(
    review_id: Memo<SharedString>,
    full_text: impl Fn() -> SharedString + Clone + 'static,
    author_name: impl Fn() -> SharedString + Clone + 'static,
    expanded_ids: Signal<HashSet<SharedString>>,
) -> impl IntoElement {
    let full_for_preview = full_text.clone();
    let preview = computed(move || {
        let raw = full_for_preview();
        collapsed_review_preview(raw.as_str(), REVIEW_COLLAPSE_CHARS)
    });
    let is_long = move || preview.with(Option::is_some);
    let is_expanded = move || {
        let id = review_id.get();
        expanded_ids.with(|set| set.contains(&id))
    };

    view()
        .gap_3()
        .child(
            when(
                move || is_long() && !is_expanded(),
                move || {
                    ui::body_text(move || preview.get().unwrap_or_default()).select_text()
                },
            )
            .otherwise(move || markdown_view(full_text.clone())),
        )
        .child(when(is_long, move || {
            let author_name = author_name.clone();
            ui::ghost_button(
                move || {
                    let id = review_id.get();
                    if expanded_ids.with(|set| set.contains(&id)) {
                        SharedString::from("Show less")
                    } else {
                        SharedString::from("Read more")
                    }
                },
                move || {
                    let id = review_id.get_untracked();
                    if id.is_empty() {
                        return;
                    }
                    expanded_ids.update(|set| {
                        if !set.remove(&id) {
                            set.insert(id);
                        }
                    });
                },
            )
            .expanded(move || {
                let id = review_id.get();
                Some(expanded_ids.with(|set| set.contains(&id)))
            })
            .accessibility_label(move || {
                let id = review_id.get();
                let verb = if expanded_ids.with(|set| set.contains(&id)) {
                    "Show less"
                } else {
                    "Read more"
                };
                let author = author_name();
                Some(SharedString::from(format!("{verb} of review by {author}")))
            })
            .self_start()
        }))
}

fn review_votes(votes: impl Fn() -> (u64, u64) + Clone + 'static) -> impl IntoElement {
    let votes_up = votes.clone();
    let votes_up_a11y = votes.clone();
    let votes_down = votes.clone();
    let votes_down_a11y = votes.clone();
    let votes_has_any = votes.clone();

    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(move || SharedString::from(format!("↑ {}", votes_up().0)))
                        .label(move || format_vote_a11y(votes_up_a11y().0, "upvote", "upvotes"))
                        .tabular_nums()
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(move || SharedString::from(format!("↓ {}", votes_down().1)))
                        .label(move || {
                            format_vote_a11y(votes_down_a11y().1, "downvote", "downvotes")
                        })
                        .tabular_nums()
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(when(
            move || {
                let (up, down) = votes_has_any();
                up + down > 0
            },
            move || {
                let votes = votes.clone();
                text(move || {
                    let (up, down) = votes();
                    let total_votes = up + down;
                    format!("{up} of {total_votes} found this review helpful")
                })
                .tabular_nums()
                .text_xs()
                .text_color(move || theme().muted_foreground)
            },
        ))
}

fn review_composer(
    release_group_id: String,
    composer_open: Signal<bool>,
    draft_text: Signal<String>,
    draft_rating: Signal<Option<u8>>,
    editor_mode: Signal<EditorMode>,
    composer_error: Signal<Option<String>>,
) -> impl IntoElement {
    let rg_signed_in = release_group_id;
    ui::surface()
        .p_4()
        .gap_3()
        .child(
            when(
                || matches!(auth::status(Service::CritiqueBrainz), ServiceStatus::Connected { .. }),
                move || {
                    composer_signed_in(
                        rg_signed_in.clone(),
                        composer_open,
                        draft_text,
                        draft_rating,
                        editor_mode,
                        composer_error,
                    )
                },
            )
            .otherwise(move || composer_signed_out(composer_open)),
        )
}

fn composer_signed_out(composer_open: Signal<bool>) -> impl IntoElement {
    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(ui::body("Connect CritiqueBrainz to write reviews."))
                .child(
                    ui::ghost_button("Close", move || composer_open.set(false))
                        .accessibility_label("Close review composer"),
                ),
        )
        .child(ui::rating::critiquebrainz_connect_prompt(
            || auth::status(Service::CritiqueBrainz),
            None,
            || auth::start_oauth(Service::CritiqueBrainz),
            || auth::cancel_pending(Service::CritiqueBrainz),
        ))
}

fn composer_signed_in(
    release_group_id: String,
    composer_open: Signal<bool>,
    draft_text: Signal<String>,
    draft_rating: Signal<Option<u8>>,
    editor_mode: Signal<EditorMode>,
    composer_error: Signal<Option<String>>,
) -> impl IntoElement {
    let char_count = computed(move || draft_text.with(|s| s.trim().chars().count()));
    let is_valid = computed(move || draft_text.with(|s| ratings::validate_review_text(s).is_ok()));
    let confirming_delete = signal(false);

    let rg_title = release_group_id.clone();
    let rg_saving_submit = release_group_id.clone();
    let rg_saving_delete = release_group_id.clone();
    let rg_saving_label = release_group_id.clone();
    let rg_submit = release_group_id.clone();
    let rg_delete_visible = release_group_id.clone();
    let rg_delete_action = release_group_id.clone();
    let rg_edit_label = release_group_id.clone();
    let rg_error = release_group_id.clone();
    let rg_error_text = release_group_id;

    let has_error = move || {
        composer_error.with(Option::is_some) || ratings::review_error_for(&rg_error).is_some()
    };

    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text(move || {
                        if ratings::has_written_review(&rg_title) {
                            SharedString::from("Edit your review")
                        } else {
                            SharedString::from("Write a review")
                        }
                    })
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
                )
                .child(composer_star_picker(draft_rating)),
        )
        .child(markdown_editor(
            draft_text,
            editor_mode,
            "Share your thoughts on this release…",
        ))
        .child(when(has_error, move || {
            let rg_id = rg_error_text.clone();
            ui::error_text(move || {
                composer_error
                    .get()
                    .or_else(|| ratings::review_error_for(&rg_id))
                    .map(SharedString::from)
                    .unwrap_or_default()
            })
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || {
                                SharedString::from(format!("{} / {REVIEW_MAX_CHARS}", char_count.get()))
                            })
                            .tabular_nums()
                            .text_xs()
                            .text_color(move || {
                                if char_count.get() > REVIEW_MAX_CHARS {
                                    theme().destructive
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                        )
                        .child(when(
                            move || char_count.get() < REVIEW_MIN_CHARS,
                            || {
                                text("· At least 25 characters")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(
                            text("· CC BY-SA 3.0")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(when(
                            move || ratings::has_written_review(&rg_delete_visible),
                            move || {
                                let rg_id = rg_delete_action.clone();
                                let rg_busy = rg_saving_delete.clone();
                                ui::destructive_button("Delete", move || {
                                    if confirming_delete.get_untracked() {
                                        return;
                                    }
                                    confirming_delete.set(true);
                                    let rg_id = rg_id.clone();
                                    composer_error.set(None);
                                    spawn(async move {
                                        let confirmed = ui::confirm_dialog(
                                            "Delete your review?",
                                            "This permanently removes your review and rating from CritiqueBrainz.",
                                            "Cancel",
                                            "Delete",
                                        )
                                        .await;
                                        confirming_delete.set(false);
                                        if confirmed {
                                            ratings::delete_review(rg_id, move |outcome| match outcome {
                                                Ok(()) => {
                                                    draft_text.set(String::new());
                                                    draft_rating.set(None);
                                                    composer_open.set(false);
                                                }
                                                Err(err) => composer_error.set(Some(err)),
                                            });
                                        }
                                    });
                                })
                                .disabled(move || {
                                    confirming_delete.get()
                                        || ratings::is_saving_review(&rg_busy)
                                })
                                .accessibility_label("Delete review")
                            },
                        ))
                        .child(
                            ui::ghost_button("Cancel", move || {
                                composer_error.set(None);
                                composer_open.set(false);
                            })
                            .accessibility_label("Cancel review"),
                        )
                        .child(
                            ui::primary_button(
                                move || {
                                    if ratings::is_saving_review(&rg_saving_label) {
                                        SharedString::from("Saving…")
                                    } else if ratings::has_written_review(&rg_edit_label) {
                                        SharedString::from("Save changes")
                                    } else {
                                        SharedString::from("Publish")
                                    }
                                },
                                move || {
                                    composer_error.set(None);
                                    ratings::save_review(
                                        rg_submit.clone(),
                                        draft_text.get_untracked(),
                                        draft_rating.get_untracked(),
                                        move |outcome| match outcome {
                                            Ok(()) => {
                                                draft_text.set(String::new());
                                                composer_open.set(false);
                                            }
                                            Err(err) => composer_error.set(Some(err)),
                                        },
                                    );
                                },
                            )
                            .disabled(move || {
                                !is_valid.get() || ratings::is_saving_review(&rg_saving_submit)
                            })
                            .accessibility_label("Publish review")
                            .h_8()
                            .px_3(),
                        ),
                ),
        )
}

fn composer_star_picker(draft_rating: Signal<Option<u8>>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text("Rating")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(ui::rating::star_picker(
            "Review star rating",
            move || draft_rating.get(),
            None,
            None,
            24.0,
            move |star| {
                draft_rating.update(|cur| {
                    *cur = if *cur == Some(star) { None } else { Some(star) };
                });
            },
        ))
        .child(when(
            move || draft_rating.get().is_some(),
            move || {
                ui::ghost_button("Clear", move || draft_rating.set(None))
                    .accessibility_label("Clear star rating")
            },
        ))
}

fn format_vote_a11y(count: u64, singular: &str, plural: &str) -> SharedString {
    ui::pluralize(count as usize, singular, plural)
}

fn format_reviews_heading(count: usize) -> SharedString {
    ui::pluralize(count, "Review", "Reviews")
}

pub(super) fn format_average_rating(avg: Option<&AverageRating>) -> SharedString {
    match avg {
        Some(avg) => SharedString::from(format!(
            "{:.1}/5 from {}",
            avg.rating,
            ui::pluralize(avg.count, "rating", "ratings")
        )),
        None => SharedString::from("0/5 from 0 ratings"),
    }
}

pub(super) fn format_average_rating_a11y(avg: Option<&AverageRating>) -> SharedString {
    match avg {
        Some(avg) => SharedString::from(format!(
            "Average rating {:.1} out of 5 from {}",
            avg.rating,
            ui::pluralize(avg.count, "rating", "ratings")
        )),
        None => SharedString::from("Average rating 0 out of 5 from 0 ratings"),
    }
}

const STAR_RATINGS: [&str; 5] = [
    "★☆☆☆☆ 1/5",
    "★★☆☆☆ 2/5",
    "★★★☆☆ 3/5",
    "★★★★☆ 4/5",
    "★★★★★ 5/5",
];

fn format_star_rating(rating: u8) -> SharedString {
    SharedString::from(STAR_RATINGS[rating.clamp(1, 5) as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::collapsed_review_preview;

    #[test]
    fn collapsed_preview_strips_markdown_syntax_and_truncates_cleanly() {
        assert_eq!(
            collapsed_review_preview("## Short\n\n**Nice** [album](https://example.com).", 80),
            None
        );

        let long_md = "## Standout Track\n\nThis **bold** and *italic* [review link](https://example.com/very/long/url/that/should/not/count/as/visible/prose) has `inline code` and keeps going across multiple words so it exceeds the preview limit cleanly without breaking tokens mid-link.";
        let preview = collapsed_review_preview(long_md, 80).unwrap();
        assert!(preview.ends_with('…'));
        assert!(!preview.contains("https://"));
        assert!(!preview.contains("**"));
        assert!(!preview.contains("##"));
        assert!(preview.contains("Standout Track This bold and italic review link"));

        let utf8 = format!("{} café résumé", "a ".repeat(45));
        let utf8_preview = collapsed_review_preview(&utf8, 80).unwrap();
        assert!(utf8_preview.ends_with('…'));
    }
}
