use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc};

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{
    features::catalog::types::{AverageRating, ReviewItem, ReviewSort, ReviewsResponse},
    ui,
};

pub(super) const REVIEWS_PAGE_SIZE: usize = 10;
const REVIEW_COLLAPSE_CHARS: usize = 400;
const REVIEW_SORT_OPTIONS: &[(ReviewSort, &str)] = &[
    (ReviewSort::Popularity, "Most popular"),
    (ReviewSort::PublishedOn, "Newest"),
];

type ReviewFuture = Pin<Box<dyn Future<Output = Result<ReviewsResponse, String>> + 'static>>;
pub(super) type ReviewLoader = Arc<dyn Fn(ReviewSort, usize, usize) -> ReviewFuture + Send + Sync>;

#[cfg(test)]
fn reviews_section_with_loader(loader: ReviewLoader) -> impl IntoElement {
    let sort = signal(ReviewSort::Popularity);
    let reviews_res = resource(move || Some(sort.get()), {
        let loader = Arc::clone(&loader);
        move |current_sort, _info| loader(current_sort, REVIEWS_PAGE_SIZE, 0)
    });
    reviews_section(loader, sort, reviews_res)
}

pub(super) fn reviews_section(
    loader: ReviewLoader,
    sort: Signal<ReviewSort>,
    reviews_res: Resource<ReviewsResponse, String>,
) -> impl IntoElement {
    let loading_more = signal(false);
    let exhausted = signal(false);
    let load_more_error = signal(None::<String>);
    let load_more_task = stored(None::<Spawned<()>>);
    let load_more_gen = stored(0_u64);
    let expanded_ids = signal(HashSet::<SharedString>::new());

    let review_items = computed(move || {
        reviews_res.with(|res| {
            res.map(|data| data.reviews.clone())
                .unwrap_or_default()
        })
    });
    let total_count = computed(move || reviews_res.with(|res| res.map_or(0, |data| data.count)));
    let active_error = computed(move || {
        load_more_error
            .get()
            .or_else(|| (!reviews_res.loading()).then(|| reviews_res.error()).flatten())
    });
    let is_refreshing = move || reviews_res.state() == ResourceState::Refreshing;

    let select_sort = move |next_sort: ReviewSort| {
        if sort.get_untracked() == next_sort {
            if untracked(|| reviews_res.state()) == ResourceState::Errored {
                exhausted.set(false);
                reviews_res.refetch();
            }
            return;
        }
        if let Some(task) = load_more_task.replace(None) {
            task.cancel();
        }
        load_more_gen.with(|request_gen| *request_gen += 1);
        batch(|| {
            loading_more.set(false);
            exhausted.set(false);
            load_more_error.set(None);
            sort.set(next_sort);
        });
    };

    let load_more = {
        let loader = Arc::clone(&loader);
        move || {
            if untracked(|| reviews_res.loading())
                || loading_more.get_untracked()
                || exhausted.get_untracked()
            {
                return;
            }
            let (current_len, total) = untracked(|| {
                reviews_res.with(|res| match res {
                    Some(data) => (data.reviews.len(), data.count),
                    None => (0, 0),
                })
            });
            if current_len >= total {
                return;
            }
            if let Some(task) = load_more_task.replace(None) {
                task.cancel();
            }
            let request_gen = load_more_gen.with(|g| {
                *g += 1;
                *g
            });
            let request_sort = sort.get_untracked();
            batch(|| {
                loading_more.set(true);
                load_more_error.set(None);
            });
            let future = loader(request_sort, REVIEWS_PAGE_SIZE, current_len);
            let task = spawn(async move {
                let result = future.await;
                if load_more_gen.try_with(|g| *g) != Some(request_gen)
                    || sort.get_untracked() != request_sort
                    || untracked(|| reviews_res.loading())
                {
                    return;
                }
                match result {
                    Ok(response) => {
                        let page_empty = response.reviews.is_empty();
                        let (merged, grew) = untracked(|| {
                            reviews_res.with(|res| {
                                let mut base = res.cloned().unwrap_or_default();
                                let prev_len = base.reviews.len();
                                base.count = response.count;
                                base.limit = response.limit;
                                base.offset = response.offset;
                                if response.average_rating.is_some() {
                                    base.average_rating = response.average_rating;
                                }
                                for item in response.reviews {
                                    if !base.reviews.iter().any(|r| r.id == item.id) {
                                        base.reviews.push(item);
                                    }
                                }
                                let grew = base.reviews.len() > prev_len;
                                (base, grew)
                            })
                        });
                        batch(|| {
                            if page_empty || !grew {
                                exhausted.set(true);
                            }
                            reviews_res.mutate(merged);
                            load_more_error.set(None);
                            loading_more.set(false);
                        });
                    }
                    Err(message) => {
                        batch(|| {
                            load_more_error.set(Some(message));
                            loading_more.set(false);
                        });
                    }
                }
            });
            load_more_task.replace(Some(task));
        }
    };

    let retry = {
        let load_more = load_more.clone();
        move || {
            if load_more_error.get_untracked().is_some() {
                load_more();
            } else {
                exhausted.set(false);
                reviews_res.refetch();
            }
        }
    };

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
                        )),
                ),
        )
        .child(when(
            move || reviews_res.state() == ResourceState::Pending,
            || ui::body("Loading reviews…"),
        ))
        .child(when(
            move || active_error.with(Option::is_some),
            move || {
                let on_retry = retry.clone();
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(ui::error_text(move || active_error.get().unwrap_or_default()))
                    .child(
                        ui::ghost_button("Retry", on_retry)
                            .accessibility_label("Retry loading reviews"),
                    )
            },
        ))
        .child(when(
            move || {
                reviews_res.state() != ResourceState::Pending
                    && active_error.with(Option::is_none)
                    && review_items.with(Vec::is_empty)
            },
            || ui::body("No written reviews for this release yet."),
        ))
        .child(when(
            move || review_items.with(|items| !items.is_empty()),
            move || {
                let load_more_for_button = load_more.clone();
                view()
                    .gap_4()
                    .style_when(is_refreshing, |style| style.opacity(0.65))
                    .transition_opacity()
                    .duration(ui::motion::FAST_MS)
                    .child(each(
                        move || review_items.get(),
                        |review| review.id.clone(),
                        move |review, _| review_card(review, expanded_ids),
                    ))
                    .child(when(
                        move || !exhausted.get() && review_items.with(Vec::len) < total_count.get(),
                        move || {
                            let on_load_more = load_more_for_button.clone();
                            view().flex_row().justify_center().pt_2().child(
                                ui::secondary_button(
                                    move || {
                                        if loading_more.get() {
                                            SharedString::from("Loading more…")
                                        } else {
                                            let shown = review_items.with(Vec::len);
                                            let total = total_count.get();
                                            SharedString::from(format!(
                                                "Load more reviews ({shown} of {total})"
                                            ))
                                        }
                                    },
                                    on_load_more,
                                )
                                .disabled(move || {
                                    loading_more.get()
                                        || is_refreshing()
                                        || reviews_res.state() == ResourceState::Errored
                                })
                                .accessibility_label("Load more reviews"),
                            )
                        },
                    ))
            },
        ))
}

fn review_card(
    review: ReadSignal<ReviewItem>,
    expanded_ids: Signal<HashSet<SharedString>>,
) -> impl IntoElement {
    let review_id = review.with_untracked(|item| SharedString::from(item.id.clone()));
    let is_long = computed(move || {
        review.with(|item| item.text.chars().nth(REVIEW_COLLAPSE_CHARS).is_some())
    });
    let collapsed_text = computed(move || {
        review.with(|item| {
            if let Some((idx, _)) = item.text.char_indices().nth(REVIEW_COLLAPSE_CHARS) {
                SharedString::from(format!("{}…", item.text[..idx].trim_end()))
            } else {
                SharedString::from(item.text.clone())
            }
        })
    });
    let source_url = move || {
        review.with(|item| {
            item.source_url
                .as_ref()
                .filter(|url| !url.trim().is_empty())
                .cloned()
                .map(SharedString::from)
        })
    };

    let id_for_text = review_id.clone();
    let id_for_toggle = review_id.clone();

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
                            text(move || review.with(|item| SharedString::from(item.author.clone())))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(when(
                            move || review.with(|item| item.rating.is_some()),
                            move || {
                                text(move || {
                                    review.with(|item| {
                                        item.rating
                                            .map(format_star_rating)
                                            .unwrap_or_default()
                                    })
                                })
                                .label(move || {
                                    review.with(|item| {
                                        item.rating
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
                        review.with(|item| item.published_on.is_some() || item.source.is_some())
                    },
                    move || {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_baseline()
                            .gap_1()
                            .child(when(
                                move || review.with(|item| item.published_on.is_some()),
                                move || {
                                    text(move || {
                                        review.with(|item| {
                                            item.published_on
                                                .clone()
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
                                        item.published_on.is_some() && item.source.is_some()
                                    })
                                },
                                || {
                                    text("·")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground)
                                },
                            ))
                            .child(when(
                                move || review.with(|item| item.source.is_some()),
                                move || {
                                    let label = move || {
                                        review.with(|item| {
                                            SharedString::from(format!(
                                                "via {}",
                                                item.source.as_deref().unwrap_or_default()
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
        .child(
            text(move || {
                if !is_long.get() || expanded_ids.with(|set| set.contains(&id_for_text)) {
                    review.with(|item| SharedString::from(item.text.clone()))
                } else {
                    collapsed_text.get()
                }
            })
            .select_text()
            .text_sm(),
        )
        .child(when(is_long, move || {
            let toggle_id = id_for_toggle.clone();
            let label_id = review_id.clone();
            let a11y_id = review_id.clone();
            ui::ghost_button(
                move || {
                    if expanded_ids.with(|set| set.contains(&label_id)) {
                        SharedString::from("Show less")
                    } else {
                        SharedString::from("Read more")
                    }
                },
                move || {
                    let id = toggle_id.clone();
                    expanded_ids.update(|set| {
                        if !set.remove(&id) {
                            set.insert(id);
                        }
                    });
                },
            )
            .accessibility_label(move || {
                let verb = if expanded_ids.with(|set| set.contains(&a11y_id)) {
                    "Show less"
                } else {
                    "Read more"
                };
                review.with(|item| Some(SharedString::from(format!("{verb} of review by {}", item.author))))
            })
            .self_start()
        }))
        .child(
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
                            text(move || {
                                SharedString::from(format!(
                                    "↑ {}",
                                    review.with(|item| item.positive_votes)
                                ))
                            })
                            .label(move || {
                                format_vote_a11y(
                                    review.with(|item| item.positive_votes),
                                    "upvote",
                                    "upvotes",
                                )
                            })
                            .tabular_nums()
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || {
                                SharedString::from(format!(
                                    "↓ {}",
                                    review.with(|item| item.negative_votes)
                                ))
                            })
                            .label(move || {
                                format_vote_a11y(
                                    review.with(|item| item.negative_votes),
                                    "downvote",
                                    "downvotes",
                                )
                            })
                            .tabular_nums()
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(when(
                    move || review.with(|item| item.positive_votes + item.negative_votes > 0),
                    move || {
                        text(move || {
                            review.with(|item| {
                                let up = item.positive_votes;
                                let total_votes = up + item.negative_votes;
                                format!("{up} of {total_votes} found this review helpful")
                            })
                        })
                        .tabular_nums()
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                    },
                )),
        )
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
    use std::time::{Duration, SystemTime};

    use nsh_core::platform::Os;
    use nsh_engine::{Clock, EngineConfig, Environment, Root};
    use nsh_testing::Headless;

    use super::*;

    fn macos_environment() -> Environment {
        Environment {
            os: Os::MacOs,
            ..Environment::default()
        }
    }

    #[component]
    fn ReviewsPreview() -> impl IntoElement {
        let long_body = format!(
            "{}TAIL_MARKER_VISIBLE_WHEN_EXPANDED",
            "Atmospheric synth layers and crisp production define this record. ".repeat(8)
        );
        let loader: ReviewLoader = Arc::new(move |sort, _limit, offset| {
            let long_body = long_body.clone();
            Box::pin(async move {
                let reviews = match (sort, offset) {
                    (ReviewSort::Popularity, 0) => vec![ReviewItem {
                        id: "rev-pop-1".into(),
                        author: "Jenny Nelson".into(),
                        rating: Some(5),
                        published_on: Some("10 Aug 2010".into()),
                        text: long_body,
                        source: Some("BBC".into()),
                        source_url: Some("http://www.bbc.co.uk/music/reviews/vh54".into()),
                        positive_votes: 4,
                        negative_votes: 1,
                    }],
                    (ReviewSort::Popularity, _) => vec![ReviewItem {
                        id: "rev-pop-2".into(),
                        author: "Alex Rivera".into(),
                        rating: Some(4),
                        published_on: Some("12 Sep 2012".into()),
                        text: "Second page review loaded on demand.".into(),
                        source: Some("Archive".into()),
                        source_url: None,
                        positive_votes: 0,
                        negative_votes: 0,
                    }],
                    (ReviewSort::PublishedOn, _) => vec![ReviewItem {
                        id: "rev-new-1".into(),
                        author: "Recent Critic".into(),
                        rating: Some(5),
                        published_on: Some("01 May 2024".into()),
                        text: "Fresh retrospective review.".into(),
                        source: None,
                        source_url: None,
                        positive_votes: 2,
                        negative_votes: 0,
                    }],
                };
                Ok(ReviewsResponse {
                    count: if sort == ReviewSort::Popularity { 2 } else { 1 },
                    limit: REVIEWS_PAGE_SIZE,
                    offset,
                    average_rating: Some(AverageRating {
                        rating: 4.5,
                        count: 2,
                    }),
                    reviews,
                })
            })
        });
        reviews_section_with_loader(loader)
    }

    #[component]
    fn DelayedReviewsPreview() -> impl IntoElement {
        let loader: ReviewLoader = Arc::new(move |sort, _limit, offset| {
            Box::pin(async move {
                let delay_ms = match (sort, offset) {
                    (ReviewSort::Popularity, 0) => 20,
                    (ReviewSort::Popularity, _) => 100,
                    (ReviewSort::PublishedOn, _) => 150,
                };
                timer(Duration::from_millis(delay_ms)).await;
                let reviews = match (sort, offset) {
                    (ReviewSort::Popularity, 0) => vec![ReviewItem {
                        id: "rev-delay-pop-1".into(),
                        author: "Popular First".into(),
                        rating: Some(5),
                        published_on: Some("10 Aug 2010".into()),
                        text: "Initial popular review.".into(),
                        source: None,
                        source_url: None,
                        positive_votes: 3,
                        negative_votes: 0,
                    }],
                    (ReviewSort::Popularity, _) => vec![ReviewItem {
                        id: "rev-delay-pop-2".into(),
                        author: "Popular Second".into(),
                        rating: Some(4),
                        published_on: Some("11 Aug 2010".into()),
                        text: "Paginated popular review.".into(),
                        source: None,
                        source_url: None,
                        positive_votes: 1,
                        negative_votes: 0,
                    }],
                    (ReviewSort::PublishedOn, _) => vec![ReviewItem {
                        id: "rev-delay-new-1".into(),
                        author: "Newest First".into(),
                        rating: Some(4),
                        published_on: Some("01 May 2024".into()),
                        text: "Fresh newest review.".into(),
                        source: None,
                        source_url: None,
                        positive_votes: 0,
                        negative_votes: 0,
                    }],
                };
                Ok(ReviewsResponse {
                    count: if sort == ReviewSort::Popularity { 2 } else { 1 },
                    limit: REVIEWS_PAGE_SIZE,
                    offset,
                    average_rating: Some(AverageRating {
                        rating: 4.5,
                        count: 2,
                    }),
                    reviews,
                })
            })
        });
        reviews_section_with_loader(loader)
    }

    #[test]
    fn reviews_support_read_more_load_more_links_and_sort_tabs() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            ..EngineConfig::new(Root::of::<ReviewsPreview>())
        })
        .unwrap();
        app.wait_for("2 Reviews").unwrap();
        assert!(!app.screen().shows("★ 4.5"));
        app.wait_for("Jenny Nelson").unwrap();
        app.wait_for("↑ 4").unwrap();
        app.wait_for("↓ 1").unwrap();
        app.wait_for("4 of 5 found this review helpful").unwrap();
        assert!(app.screen().selected("role:tab[Most popular]").unwrap());
        assert!(!app.screen().selected("role:tab[Newest]").unwrap());
        app.wait_for_gone(
            "text:/TAIL_MARKER_VISIBLE_WHEN_EXPANDED/",
            Duration::from_millis(100),
        )
        .unwrap();

        // Source attribution with source_url renders as a link and opens the URL
        app.press("role:link[via BBC]").unwrap();
        assert_eq!(
            app.screen().opened_urls(),
            ["http://www.bbc.co.uk/music/reviews/vh54"]
        );

        // Expand and collapse long review
        app.press("Read more").unwrap();
        app.wait_for("Show less").unwrap();
        app.wait_for("text:/TAIL_MARKER_VISIBLE_WHEN_EXPANDED/")
            .unwrap();
        app.press("Show less").unwrap();
        app.wait_for("Read more").unwrap();
        app.wait_for_gone(
            "text:/TAIL_MARKER_VISIBLE_WHEN_EXPANDED/",
            Duration::from_millis(100),
        )
        .unwrap();

        // Paginate with Load more and verify plain-text fallback when source_url is absent
        app.press("Load more reviews").unwrap();
        app.wait_for("Alex Rivera").unwrap();
        app.wait_for("Second page review loaded on demand.").unwrap();
        app.wait_for("↑ 0").unwrap();
        app.wait_for("↓ 0").unwrap();
        app.wait_for("via Archive").unwrap();
        assert_eq!(app.screen().count("role:link[via Archive]").unwrap(), 0);

        // Switch sort to Newest via Tabs
        app.press("role:tab[Newest]").unwrap();
        app.wait_for("1 Review").unwrap();
        app.wait_for("Recent Critic").unwrap();
        app.wait_for("Fresh retrospective review.").unwrap();
        assert!(app.screen().selected("role:tab[Newest]").unwrap());
        assert!(!app.screen().selected("role:tab[Most popular]").unwrap());

        // Keyboard roving focus: Tab into tablist (lands on selected "Newest"), Left arrow switches back
        app.press_key("tab").unwrap();
        app.press_key("left").unwrap();
        app.wait_for("Jenny Nelson").unwrap();
        assert!(app.screen().selected("role:tab[Most popular]").unwrap());
        assert!(!app.screen().selected("role:tab[Newest]").unwrap());
    }

    #[test]
    fn reviews_preserve_list_during_sort_refresh_disable_load_more_and_drop_stale_responses() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<DelayedReviewsPreview>())
        })
        .unwrap();

        app.wait_for("Loading reviews…").unwrap();
        app.run_for(Duration::from_millis(30)).unwrap();
        app.wait_for("Popular First").unwrap();
        assert!(app.screen().enabled("Load more reviews").unwrap());

        // Trigger load more: button disables and shows loading copy immediately
        app.press("Load more reviews").unwrap();
        app.wait_for("Loading more…").unwrap();
        assert!(!app.screen().enabled("Load more reviews").unwrap());
        app.run_for(Duration::from_millis(120)).unwrap();
        app.wait_for("Popular Second").unwrap();

        // Switch sort: existing reviews remain visible while refreshing
        app.press("role:tab[Newest]").unwrap();
        app.wait_for("Updating…").unwrap();
        assert!(app.screen().shows("Popular First"));
        assert!(app.screen().shows("Popular Second"));
        assert!(!app.screen().shows("Loading reviews…"));
        assert!(app.screen().selected("role:tab[Newest]").unwrap());

        // Switch back before Newest settles: stale Newest response must not overwrite Popular
        app.run_for(Duration::from_millis(50)).unwrap();
        app.press("role:tab[Most popular]").unwrap();
        app.run_for(Duration::from_millis(200)).unwrap();
        app.wait_for("Popular First").unwrap();
        assert!(!app.screen().shows("Newest First"));
        assert!(!app.screen().shows("Updating…"));

        // Switch to Newest and let it complete
        app.press("role:tab[Newest]").unwrap();
        app.run_for(Duration::from_millis(200)).unwrap();
        app.wait_for("Newest First").unwrap();
        assert!(!app.screen().shows("Updating…"));
        assert!(!app.screen().shows("Popular First"));
    }

    #[component]
    fn EdgeCasesReviewsPreview() -> impl IntoElement {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let loader: ReviewLoader = Arc::new(move |sort, _limit, offset| {
            let calls = Arc::clone(&calls);
            Box::pin(async move {
                let call = calls.fetch_add(1, Ordering::SeqCst);
                match (sort, offset, call) {
                    // First call fails to test error + Retry
                    (ReviewSort::Popularity, 0, 0) => Err("Reviews could not be loaded.".into()),
                    // Retry returns 1 item while reporting count=5 so Load more appears
                    (ReviewSort::Popularity, 0, _) => Ok(ReviewsResponse {
                        count: 5,
                        limit: REVIEWS_PAGE_SIZE,
                        offset: 0,
                        average_rating: None,
                        reviews: vec![ReviewItem {
                            id: "rev-shared".into(),
                            author: "Shared Reviewer".into(),
                            rating: Some(4),
                            published_on: Some("01 Jan 2020".into()),
                            text: "Review body on popular tab.".into(),
                            source: None,
                            source_url: None,
                            positive_votes: 1,
                            negative_votes: 0,
                        }],
                    }),
                    // Second page returns empty list -> pagination must mark exhausted and hide button
                    (ReviewSort::Popularity, _, _) => Ok(ReviewsResponse {
                        count: 5,
                        limit: REVIEWS_PAGE_SIZE,
                        offset,
                        average_rating: None,
                        reviews: Vec::new(),
                    }),
                    // Newest keeps same id with updated vote count, or empty on second call
                    (ReviewSort::PublishedOn, 0, _) => Ok(ReviewsResponse {
                        count: 1,
                        limit: REVIEWS_PAGE_SIZE,
                        offset: 0,
                        average_rating: None,
                        reviews: vec![ReviewItem {
                            id: "rev-shared".into(),
                            author: "Shared Reviewer".into(),
                            rating: Some(5),
                            published_on: Some("01 Jan 2020".into()),
                            text: "Review body on popular tab.".into(),
                            source: None,
                            source_url: None,
                            positive_votes: 9,
                            negative_votes: 1,
                        }],
                    }),
                    (ReviewSort::PublishedOn, _, _) => Ok(ReviewsResponse {
                        count: 0,
                        limit: REVIEWS_PAGE_SIZE,
                        offset,
                        average_rating: None,
                        reviews: Vec::new(),
                    }),
                }
            })
        });
        reviews_section_with_loader(loader)
    }

    #[test]
    fn reviews_handle_retry_exhausted_pagination_and_kept_id_updates() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(800.0)),
            environment: macos_environment(),
            ..EngineConfig::new(Root::of::<EdgeCasesReviewsPreview>())
        })
        .unwrap();

        app.wait_for("Reviews could not be loaded.").unwrap();
        app.press("Retry").unwrap();
        app.wait_for("Shared Reviewer").unwrap();
        app.wait_for("↑ 1").unwrap();
        app.wait_for("↓ 0").unwrap();
        app.wait_for("1 of 1 found this review helpful").unwrap();

        // Empty page exhausts pagination so Load more disappears instead of looping
        app.press("Load more reviews").unwrap();
        app.wait_for_gone("Load more reviews", Duration::from_millis(100))
            .unwrap();

        // Kept review id updates its fields when Newest returns new vote counts
        app.press("role:tab[Newest]").unwrap();
        app.wait_for("↑ 9").unwrap();
        app.wait_for("↓ 1").unwrap();
        app.wait_for("9 of 10 found this review helpful").unwrap();
    }

}
