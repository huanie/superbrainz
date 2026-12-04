use std::collections::{HashMap, HashSet, VecDeque};

use nsh_base::{nav_page, theme};
use nsh_core::prelude::*;

use crate::{
    features::{
        catalog::{
            self,
            types::{ArtistMember, ArtistResponse, Discography, ReleaseGroupItem},
        },
        ratings,
    },
    nav::{self, Route},
    ui::{
        self,
        discography::{DISCOGRAPHY_VISIBLE_ROWS, ReviewSummaryState, discography_section},
    },
};

// Keep CritiqueBrainz concurrency low to respect its rate limit.
const MAX_CONCURRENT_REVIEW_REQUESTS: usize = 2;
const PREFETCH_BUFFER_ROWS: usize = 3;
const ARTIST_ALIAS_PREVIEW: usize = 6;

#[derive(Clone, Copy)]
struct ReviewSummaryScheduler {
    owner: Owner,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    state: Stored<SchedulerState>,
}

#[derive(Default)]
struct SchedulerState {
    seen: HashSet<String>,
    queue: VecDeque<String>,
    in_flight: usize,
}

impl SchedulerState {
    fn enqueue_range<F>(&mut self, items: &[ReleaseGroupItem], first: usize, last: usize, mut on_new: F)
    where
        F: FnMut(&str),
    {
        if items.is_empty() {
            return;
        }
        let end = last.saturating_add(PREFETCH_BUFFER_ROWS).min(items.len());
        let start = first.min(end);
        for item in &items[start..end] {
            if self.seen.insert(item.id.clone()) {
                self.queue.push_back(item.id.clone());
                on_new(&item.id);
            }
        }
    }

    fn pop_next(&mut self) -> Option<String> {
        if self.in_flight >= MAX_CONCURRENT_REVIEW_REQUESTS {
            return None;
        }
        let id = self.queue.pop_front()?;
        self.in_flight += 1;
        Some(id)
    }

    fn complete(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    fn cancel(&mut self, id: &str) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.seen.remove(id);
    }
}

struct InFlightGuard {
    state: Stored<SchedulerState>,
    id: Option<String>,
}

impl InFlightGuard {
    fn complete(&mut self) -> bool {
        if self.id.take().is_some() {
            self.state.try_with(SchedulerState::complete).is_some()
        } else {
            false
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let _ = self.state.try_with(|state| state.cancel(&id));
        }
    }
}

impl ReviewSummaryScheduler {
    fn new(summaries: Signal<HashMap<String, ReviewSummaryState>>) -> Self {
        Self {
            owner: Owner::current(),
            summaries,
            state: stored(SchedulerState::default()),
        }
    }

    fn schedule_range(&self, items: &[ReleaseGroupItem], first: usize, last: usize) {
        if items.is_empty() {
            return;
        }
        let load_ratings = !ratings::is_synced();
        if self
            .state
            .try_with(|state| {
                state.enqueue_range(items, first, last, |id| {
                    if load_ratings {
                        ratings::ensure_loaded(id.to_owned());
                    }
                });
            })
            .is_none()
        {
            return;
        }
        self.pump();
    }

    fn pump(&self) {
        loop {
            let next_id = self
                .state
                .try_with(SchedulerState::pop_next)
                .flatten();
            let Some(id) = next_id else {
                return;
            };

            let scheduler = *self;
            self.owner.run(move || {
                spawn(async move {
                    let mut guard = InFlightGuard {
                        state: scheduler.state,
                        id: Some(id.clone()),
                    };
                    let result = catalog::release_review_summary(id.clone()).await;
                    if !guard.complete() {
                        return;
                    }
                    scheduler.summaries.update(|map| {
                        map.insert(
                            id,
                            match result {
                                Ok(summary) => ReviewSummaryState::Loaded(summary),
                                Err(_) => ReviewSummaryState::Error,
                            },
                        );
                    });
                    scheduler.pump();
                });
            });
        }
    }
}

pub fn artist(tab_id: SharedString, id: String) -> NavPage {
    let route_id = id.clone();
    let data = resource(
        {
            let id = id.clone();
            move || Some(id.clone())
        },
        |fetch_id, _| async move { catalog::artist(fetch_id).await },
    );
    effect(move || {
        if let Some(name) = data.with(|value| value.map(|a| a.name.clone())) {
            nav::set_route_title(Route::Artist(route_id.clone()), name);
        }
    });
    nav_page().title("Artist").child(ui::page_scroll(
        960.0,
        view()
            .gap_6()
            .child(when(
                move || data.loading(),
                move || ui::body(format!("Loading artist {id}…")),
            ))
            .child(when(
                move || !data.loading() && data.error().is_some(),
                move || {
                    ui::page_error(
                        tab_id.clone(),
                        move || data.error().unwrap_or_default(),
                        "Retry loading artist",
                        move || data.refetch(),
                    )
                },
            ))
            .child(when(
                move || data.with(|value| value.is_some()),
                move || artist_content(untracked(|| data.get().unwrap())),
            )),
    ))
}

fn artist_content(artist: ArtistResponse) -> impl IntoElement {
    ratings::ensure_synced();
    let summaries = signal(HashMap::<String, ReviewSummaryState>::new());
    let scheduler = ReviewSummaryScheduler::new(summaries);
    let last_revs = stored(crate::features::ratings::community_rev_snapshot());
    effect(move || {
        let snapshot = crate::features::ratings::community_rev_snapshot();
        let changed_ids: Vec<String> = last_revs.with(|prev| {
            let mut changed = Vec::new();
            for (rg_id, &rev) in &snapshot {
                let prev_rev = prev.get(rg_id).copied().unwrap_or(0);
                if rev > prev_rev && summaries.with_untracked(|map| map.contains_key(rg_id)) {
                    changed.push(rg_id.clone());
                }
            }
            *prev = snapshot;
            changed
        });
        for rg_id in changed_ids {
            spawn(async move {
                if let Ok(summary) = catalog::release_review_summary(rg_id.clone()).await {
                    summaries.update(|map| {
                        map.insert(rg_id, ReviewSummaryState::Loaded(summary));
                    });
                }
            });
        }
    });
    let life = artist.life_span.as_ref().and_then(|life| {
        match (life.begin.as_deref(), life.end.as_deref()) {
            (Some(begin), Some(end)) => Some(format!("{begin} – {end}")),
            (Some(begin), None) if life.ended => Some(format!("{begin} – unknown")),
            (Some(begin), None) => Some(format!("{begin} – present")),
            (None, Some(end)) => Some(format!("– {end}")),
            _ => None,
        }
    });
    let disambiguation = artist.disambiguation.filter(|s| !s.is_empty());
    let place = artist.area.as_deref().or(artist.country.as_deref());
    let metadata = match (place, life.as_deref()) {
        (Some(place), Some(life)) => Some(format!("{place} · {life}")),
        (Some(value), None) | (None, Some(value)) => Some(value.to_owned()),
        (None, None) => None,
    };

    let aliases = catalog::normalize_aliases(&artist.name, &artist.aliases);

    let hero = view()
        .gap_2()
        .child(
            text(artist.name)
                .select_text()
                .text_3xl()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(disambiguation.map(|value| ui::body(value).select_text()))
        .child(metadata.map(|value| ui::body(value).select_text()))
        .child((!aliases.is_empty()).then(|| aliases_view(aliases)));

    let artist_id = artist.id;
    let discography = signal(artist.discography);
    let loaded_offset = signal(artist.release_groups_loaded);
    let total_rgs = signal(artist.release_groups_total);
    let loading_more = signal(false);
    let exhausted = signal(
        artist.release_groups_loaded == 0
            || artist.release_groups_loaded >= artist.release_groups_total,
    );
    let load_error = signal(None::<String>);

    let load_more_releases = move |force_retry: bool| {
            if loading_more.get_untracked()
                || exhausted.get_untracked()
                || (!force_retry && load_error.with_untracked(Option::is_some))
            {
                return;
            }
            let current_offset = loaded_offset.get_untracked();
            let current_total = total_rgs.get_untracked();
            if current_offset >= current_total || current_offset > usize::from(u16::MAX) {
                exhausted.set(true);
                return;
            }
            batch(|| {
                loading_more.set(true);
                load_error.set(None);
            });
            let fetch_id = artist_id.clone();
            spawn(async move {
                match catalog::artist_release_groups(fetch_id, current_offset).await {
                    Ok(page) => {
                        let page_len = page.items.len();
                        let next_offset = current_offset + page_len;
                        let next_total = page.total.max(next_offset);
                        batch(|| {
                            discography.update(|d| {
                                catalog::merge_discography(d, page.items);
                            });
                            loaded_offset.set(next_offset);
                            total_rgs.set(next_total);
                            if page_len == 0
                                || next_offset >= next_total
                                || next_offset > usize::from(u16::MAX)
                            {
                                exhausted.set(true);
                            }
                            loading_more.set(false);
                            load_error.set(None);
                        });
                    }
                    Err(err) => {
                        batch(|| {
                            load_error.set(Some(err));
                            loading_more.set(false);
                        });
                    }
                }
            });
    };

    type DiscographySlice = fn(&Discography) -> &[ReleaseGroupItem];
    let albums = computed(move || discography.with(|d| d.albums.clone()));
    let eps = computed(move || discography.with(|d| d.eps.clone()));
    let other_specs: [(&'static str, DiscographySlice); 6] = [
        ("Singles", |d| &d.singles),
        ("Live", |d| &d.live),
        ("Compilations", |d| &d.compilations),
        ("Soundtracks", |d| &d.soundtracks),
        ("Remixes", |d| &d.remixes),
        ("Other releases", |d| &d.other),
    ];
    let other_sections: Vec<(&'static str, Memo<Vec<ReleaseGroupItem>>)> = other_specs
        .into_iter()
        .map(|(title, slice_fn)| {
            let memo = computed(move || discography.with(|d| slice_fn(d).to_vec()));
            (title, memo)
        })
        .collect();
    let other_sections_for_count = other_sections.clone();
    let other_total = move || {
        other_sections_for_count
            .iter()
            .map(|(_, memo)| memo.with(Vec::len))
            .sum::<usize>()
    };
    let other_total_for_label = other_total.clone();

    let load_more_retry = load_more_releases.clone();
    let load_more_button = load_more_releases;

    view()
        .gap_6()
        .child(hero)
        .child((!artist.genres.is_empty()).then(|| {
            view().gap_2().child(section_title("Genres")).child(
                view().flex_row().flex_wrap().gap_2().children(
                    artist.genres.into_iter().map(|genre| {
                        view()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().secondary)
                            .child(text(genre).select_text().text_xs())
                    }),
                ),
            )
        }))
        .child(
            (!artist.members.is_empty() || !artist.former_members.is_empty())
                .then(|| members_section(artist.members, artist.former_members)),
        )
        .child(
            (!artist.related_artists.is_empty())
                .then(|| related_section(artist.related_artists, "Related artists")),
        )
        .child(when(
            move || albums.with(|v| !v.is_empty()),
            move || discography_group("Albums", albums, summaries, scheduler, false),
        ))
        .child(when(
            move || eps.with(|v| !v.is_empty()),
            move || discography_group("EPs", eps, summaries, scheduler, false),
        ))
        .child(when(
            move || other_total() > 0,
            move || {
                let open = signal(false);
                let other_total_for_label = other_total_for_label.clone();
                let other_sections = other_sections.clone();
                view()
                    .gap_3()
                    .child(ui::disclosure_button(
                        open,
                        move || {
                            SharedString::from(format!(
                                "Other releases ({})",
                                other_total_for_label()
                            ))
                        },
                        "Show other releases",
                        "Hide other releases",
                    ))
                    .child(when(
                        move || open.get(),
                        move || {
                            view()
                                .gap_5()
                                .children(other_sections.iter().map(|(title, releases)| {
                                    let title = *title;
                                    let releases = *releases;
                                    when(
                                        move || releases.with(|v| !v.is_empty()),
                                        move || {
                                            discography_group(
                                                title,
                                                releases,
                                                summaries,
                                                scheduler,
                                                true,
                                            )
                                        },
                                    )
                                }))
                        },
                    ))
            },
        ))
        .child(when(
            move || !exhausted.get() || loading_more.get() || load_error.with(Option::is_some),
            move || {
                let load_more_retry = load_more_retry.clone();
                let load_more_button = load_more_button.clone();
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(when(
                        move || loading_more.get(),
                        || ui::body("Loading more releases…"),
                    ))
                    .child(when(
                        move || !loading_more.get() && load_error.with(Option::is_some),
                        move || {
                            let load_more_retry = load_more_retry.clone();
                            ui::inline_error(
                                move || load_error.get().unwrap_or_default(),
                                "Retry loading more releases",
                                move || load_more_retry(true),
                            )
                        },
                    ))
                    .child(when(
                        move || {
                            !loading_more.get()
                                && load_error.with(Option::is_none)
                                && !exhausted.get()
                        },
                        move || {
                            let load_more_button = load_more_button.clone();
                            ui::outline_button(
                                move || {
                                    SharedString::from(format!(
                                        "Load more releases ({} of {})",
                                        loaded_offset.get(),
                                        total_rgs.get()
                                    ))
                                },
                                move || load_more_button(false),
                            )
                            .accessibility_label("Load more releases")
                            .h_8()
                            .px_3()
                        },
                    ))
            },
        ))
        .child(
            (!artist.similar_artists.is_empty())
                .then(|| related_section(artist.similar_artists, "Similar artists")),
        )
}

fn discography_group(
    title: &'static str,
    releases: Memo<Vec<ReleaseGroupItem>>,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    scheduler: ReviewSummaryScheduler,
    subheading: bool,
) -> impl IntoElement {
    effect(move || {
        releases.with(|list| {
            let initial_end = list.len().min(DISCOGRAPHY_VISIBLE_ROWS);
            scheduler.schedule_range(list, 0, initial_end);
        });
    });

    discography_section(
        title,
        releases,
        summaries,
        subheading,
        |id, in_new_tab| nav::open_route(Route::ReleaseGroup(id), in_new_tab),
        move |first, last| {
            releases.with_untracked(|list| scheduler.schedule_range(list, first, last));
        },
    )
}

fn aliases_view(aliases: Vec<String>) -> impl IntoElement {
    let total = aliases.len();
    if total <= ARTIST_ALIAS_PREVIEW {
        return view().child(ui::body(format!("Also known as: {}", aliases.join(", "))).select_text());
    }
    let expanded = signal(false);
    let collapsed_text = SharedString::from(format!(
        "Also known as: {}",
        aliases[..ARTIST_ALIAS_PREVIEW].join(", ")
    ));
    let full_text = SharedString::from(format!("Also known as: {}", aliases.join(", ")));
    let more_label = SharedString::from(format!("+{} more", total - ARTIST_ALIAS_PREVIEW));

    view()
        .gap_1()
        .child(
            ui::body(move || {
                if expanded.get() {
                    full_text.clone()
                } else {
                    collapsed_text.clone()
                }
            })
            .select_text(),
        )
        .child(
            ui::ghost_button(
                move || {
                    if expanded.get() {
                        SharedString::from("Show fewer")
                    } else {
                        more_label.clone()
                    }
                },
                move || expanded.update(|open| *open = !*open),
            )
            .self_start()
            .accessibility_label(move || {
                Some(SharedString::from(if expanded.get() {
                    "Show fewer aliases"
                } else {
                    "Show all aliases"
                }))
            }),
        )
}

fn section_title(label: &'static str) -> impl IntoElement {
    text(label).text_lg().font_weight(FontWeight::SEMIBOLD)
}

fn members_section(current: Vec<ArtistMember>, former: Vec<ArtistMember>) -> impl IntoElement {
    let show_former = signal(false);
    let former_count = former.len();
    view()
        .gap_3()
        .child((!current.is_empty()).then(|| {
            view()
                .gap_2()
                .child(section_title("Members"))
                .child(member_list(current))
        }))
        .child((!former.is_empty()).then(|| {
            view()
                .gap_2()
                .child(ui::disclosure_button(
                    show_former,
                    format!("Former members ({former_count})"),
                    "Show former members",
                    "Hide former members",
                ))
                .child(when(
                    move || show_former.get(),
                    move || member_list(former.clone()),
                ))
        }))
}

fn member_list(members: Vec<ArtistMember>) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_3()
        .children(members.into_iter().map(|member| {
            let dates = match (member.begin.as_deref(), member.end.as_deref()) {
                (Some(start), Some(end)) => SharedString::from(format!("{start}–{end}")),
                (Some(start), None) => SharedString::from(format!("{start}–present")),
                (None, Some(end)) => SharedString::from(format!("Unknown–{end}")),
                _ => SharedString::from("Unknown dates"),
            };
            ui::route_link(
                Route::Artist(member.id),
                format!("Open member {}", member.name),
                view()
                    .flex_row()
                    .items_baseline()
                    .gap_2()
                    .rounded_md()
                    .hover(|style| style.bg(move || theme().accent))
                    .px_1()
                    .child(text(member.name).text_sm().font_weight(FontWeight::MEDIUM))
                    .child(ui::body(dates)),
            )
        }))
}

fn related_section(
    artists: Vec<crate::features::catalog::types::RelatedArtist>,
    title: &'static str,
) -> impl IntoElement {
    view()
        .gap_3()
        .child(section_title(title))
        .child(view().flex_row().flex_wrap().gap_2().children(
            artists.into_iter().map(|artist| {
                ui::route_link(
                    Route::Artist(artist.id),
                    artist.name.clone(),
                    view()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|style| style.bg(move || theme().card))
                        .child(text(artist.name).text_sm()),
                )
            }),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduler_cancellation_releases_slots_and_allows_requeue() {
        let mut state = SchedulerState::default();
        let items: Vec<ReleaseGroupItem> = (1..=5)
            .map(|i| ReleaseGroupItem {
                id: format!("rg-{i}"),
                title: String::new(),
                primary_type: None,
                secondary_types: Vec::new(),
                first_release_date: None,
                cover_art_url: String::new(),
            })
            .collect();
        state.enqueue_range(&items, 0, 5, |_| {});

        let first = state.pop_next().unwrap();
        let second = state.pop_next().unwrap();
        assert_eq!(state.in_flight, MAX_CONCURRENT_REVIEW_REQUESTS);
        assert!(state.pop_next().is_none(), "concurrency cap must hold");

        // Cancelling both in-flight tasks must release their slots and allow re-enqueueing them.
        state.cancel(&first);
        state.cancel(&second);
        assert_eq!(state.in_flight, 0);

        let third = state.pop_next().unwrap();
        assert_eq!(third, "rg-3");
        state.complete();
        assert_eq!(state.in_flight, 0);

        // Cancelled IDs can be queued again when the section is re-opened.
        state.enqueue_range(&items[..1], 0, 1, |_| {});
        assert!(state.seen.contains(&first));
    }
}
