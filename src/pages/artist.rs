use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::Arc,
};

use nsh_base::{nav_page, theme};
use nsh_core::{element::Screen, prelude::*};

use crate::{
    features::catalog::{
        self,
        types::{ArtistMember, ArtistResponse, ReleaseGroupItem, ReleaseGroupReviewSummary},
    },
    nav::{self, Route},
    ui::{
        self,
        discography::{DISCOGRAPHY_VISIBLE_ROWS, ReviewSummaryState, discography_section},
    },
};

const MAX_CONCURRENT_REVIEW_REQUESTS: usize = 4;
const PREFETCH_BUFFER_ROWS: usize = 3;
const ARTIST_ALIAS_PREVIEW: usize = 6;

type ReviewSummaryFuture =
    Pin<Box<dyn Future<Output = Result<ReleaseGroupReviewSummary, String>> + 'static>>;
type ReviewSummaryLoader = Arc<dyn Fn(String) -> ReviewSummaryFuture + Send + Sync + 'static>;

#[derive(Clone)]
struct ReviewSummaryScheduler {
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    state: Stored<SchedulerState>,
    loader: ReviewSummaryLoader,
}

#[derive(Default)]
struct SchedulerState {
    seen: HashSet<String>,
    queue: VecDeque<String>,
    in_flight: usize,
}

impl ReviewSummaryScheduler {
    fn new(
        summaries: Signal<HashMap<String, ReviewSummaryState>>,
        loader: ReviewSummaryLoader,
    ) -> Self {
        Self {
            summaries,
            state: stored(SchedulerState::default()),
            loader,
        }
    }

    fn schedule_range(&self, ids: &[String], first: usize, last: usize) {
        if ids.is_empty() {
            return;
        }
        let end = last.saturating_add(PREFETCH_BUFFER_ROWS).min(ids.len());
        let start = first.min(end);
        self.state.with(|state| {
            for id in &ids[start..end] {
                if state.seen.insert(id.clone()) {
                    state.queue.push_back(id.clone());
                }
            }
        });
        self.pump();
    }

    fn pump(&self) {
        loop {
            let next_id = self.state.with(|state| {
                if state.in_flight >= MAX_CONCURRENT_REVIEW_REQUESTS {
                    None
                } else if let Some(id) = state.queue.pop_front() {
                    state.in_flight += 1;
                    Some(id)
                } else {
                    None
                }
            });
            let Some(id) = next_id else {
                return;
            };

            let scheduler = self.clone();
            let loader = Arc::clone(&self.loader);
            spawn(async move {
                let result = loader(id.clone()).await;
                let _ = scheduler.state.try_with(|state| {
                    state.in_flight = state.in_flight.saturating_sub(1);
                });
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
        }
    }
}

fn default_review_summary_loader() -> ReviewSummaryLoader {
    Arc::new(|release_group_id: String| Box::pin(catalog::release_review_summary(release_group_id)))
}

pub fn artist(id: String) -> Screen {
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
    nav_page().title("Artist").child(ui::page_scroll_with_viewport(
        960.0,
        move |viewport| {
            view()
                .gap_6()
                .child(when(
                    move || data.loading(),
                    move || ui::body(format!("Loading artist {id}…")),
                ))
                .child(when(
                    move || data.error().is_some(),
                    move || ui::error_text(move || data.error().unwrap_or_default()),
                ))
                .child(when(
                    move || data.with(|value| value.is_some()),
                    move || artist_content(untracked(|| data.get().unwrap()), Some(viewport)),
                ))
        },
    ))
}

fn artist_content(
    artist: ArtistResponse,
    viewport: Option<ui::ScrollViewport>,
) -> impl IntoElement {
    artist_content_with_loader(artist, default_review_summary_loader(), viewport)
}

fn artist_content_with_loader(
    artist: ArtistResponse,
    loader: ReviewSummaryLoader,
    viewport: Option<ui::ScrollViewport>,
) -> impl IntoElement {
    let summaries = signal(HashMap::<String, ReviewSummaryState>::new());
    let scheduler = ReviewSummaryScheduler::new(summaries, loader);
    let content_top = signal(None::<f32>);
    let content_vp = viewport.map(|vp| vp.child_at(content_top));
    let life = artist.life_span.as_ref().and_then(|life| {
        match (life.begin.as_deref(), life.end.as_deref()) {
            (Some(begin), Some(end)) => Some(format!("{begin} – {end}")),
            (Some(begin), None) => Some(format!("{begin} – present")),
            (None, Some(end)) => Some(format!("– {end}")),
            _ => None,
        }
    });
    let disambiguation = artist
        .disambiguation
        .filter(|s| !s.is_empty());
    let place = artist.area.as_deref().or(artist.country.as_deref());
    let metadata = match (place, life.as_deref()) {
        (Some(place), Some(life)) => Some(format!("{place} · {life}")),
        (Some(value), None) | (None, Some(value)) => Some(value.to_owned()),
        (None, None) => None,
    };

    let aliases = catalog::normalize_aliases(&artist.name, &artist.aliases);

    let hero = view()
        .gap_2()
        .child(text(artist.name).text_3xl().font_weight(FontWeight::SEMIBOLD))
        .child(disambiguation.map(ui::body))
        .child(metadata.map(ui::body))
        .child((!aliases.is_empty()).then(|| aliases_view(aliases)));

    let other: Vec<(&'static str, Vec<ReleaseGroupItem>)> = [
        ("Singles", artist.discography.singles),
        ("Live", artist.discography.live),
        ("Compilations", artist.discography.compilations),
        ("Soundtracks", artist.discography.soundtracks),
        ("Remixes", artist.discography.remixes),
        ("Other releases", artist.discography.other),
    ]
    .into_iter()
    .filter(|(_, releases)| !releases.is_empty())
    .collect();

    view()
        .gap_6()
        .on_layout(move |bounds: &Bounds<Points>| {
            content_top.set(Some(bounds.origin.y.0));
        })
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
                            .child(text(genre).text_xs())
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
        .child((!artist.discography.albums.is_empty()).then(|| {
            discography_group(
                "Albums",
                artist.discography.albums,
                summaries,
                scheduler.clone(),
                false,
                content_vp,
            )
        }))
        .child((!artist.discography.eps.is_empty()).then(|| {
            discography_group(
                "EPs",
                artist.discography.eps,
                summaries,
                scheduler.clone(),
                false,
                content_vp,
            )
        }))
        .child((!other.is_empty()).then(|| {
            let open = signal(false);
            let other_total: usize = other.iter().map(|(_, releases)| releases.len()).sum();
            let other_top = signal(None::<f32>);
            let other_vp = content_vp.map(|vp| vp.child_at(other_top));
            view()
                .gap_3()
                .on_layout(move |bounds: &Bounds<Points>| {
                    other_top.set(Some(bounds.origin.y.0));
                })
                .child(ui::disclosure_button(
                    open,
                    format!("Other releases ({other_total})"),
                    "Show other releases",
                    "Hide other releases",
                ))
                .child(when(
                    move || open.get(),
                    move || {
                        let list_top = signal(None::<f32>);
                        let list_vp = other_vp.map(|vp| vp.child_at(list_top));
                        view()
                            .gap_5()
                            .on_layout(move |bounds: &Bounds<Points>| {
                                list_top.set(Some(bounds.origin.y.0));
                            })
                            .children(other.iter().map(|(title, releases)| {
                                discography_group(
                                    title,
                                    releases.clone(),
                                    summaries,
                                    scheduler.clone(),
                                    true,
                                    list_vp,
                                )
                            }))
                    },
                ))
        }))
        .child(
            (!artist.similar_artists.is_empty())
                .then(|| related_section(artist.similar_artists, "Similar artists")),
        )
}

fn discography_group(
    title: &'static str,
    releases: Vec<ReleaseGroupItem>,
    summaries: Signal<HashMap<String, ReviewSummaryState>>,
    scheduler: ReviewSummaryScheduler,
    subheading: bool,
    outer_viewport: Option<ui::ScrollViewport>,
) -> impl IntoElement {
    let ids: Vec<String> = releases.iter().map(|release| release.id.clone()).collect();
    let initial_end = DISCOGRAPHY_VISIBLE_ROWS.min(ids.len());
    scheduler.schedule_range(&ids, 0, initial_end);

    discography_section(
        title,
        releases,
        summaries,
        subheading,
        outer_viewport,
        |id, in_new_tab| nav::open_route(Route::ReleaseGroup(id), in_new_tab),
        move |first, last| scheduler.schedule_range(&ids, first, last),
    )
}

fn aliases_view(aliases: Vec<String>) -> impl IntoElement {
    let total = aliases.len();
    if total <= ARTIST_ALIAS_PREVIEW {
        return view().child(ui::body(format!("Also known as: {}", aliases.join(", "))));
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
        .child(ui::body(move || {
            if expanded.get() {
                full_text.clone()
            } else {
                collapsed_text.clone()
            }
        }))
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
    use std::{
        sync::Mutex,
        time::{Duration, SystemTime},
    };

    use super::*;
    use crate::features::catalog::types::{AverageRating, Discography};
    use nsh_core::platform::Os;
    use nsh_engine::{Clock, EngineConfig, Environment, Root};
    use nsh_testing::Headless;

    fn macos_environment() -> Environment {
        Environment {
            os: Os::MacOs,
            ..Environment::default()
        }
    }

    fn release_item(id: &str, title: &str, date: Option<&str>) -> ReleaseGroupItem {
        ReleaseGroupItem {
            id: id.into(),
            title: title.into(),
            primary_type: Some("Album".into()),
            secondary_types: vec![],
            first_release_date: date.map(str::to_owned),
            cover_art_url: String::new(),
        }
    }

    #[component]
    fn MemberPreview() -> impl IntoElement {
        members_section(
            vec![ArtistMember {
                id: "current".into(),
                name: "Current Artist".into(),
                aliases: vec![],
                begin: None,
                end: None,
            }],
            vec![ArtistMember {
                id: "former".into(),
                name: "Former Artist".into(),
                aliases: vec![],
                begin: None,
                end: Some("2000".into()),
            }],
        )
    }

    #[test]
    fn former_members_appear_when_disclosed() {
        let mut app = Headless::start(EngineConfig::new(Root::of::<MemberPreview>())).unwrap();
        app.wait_for("Current Artist").unwrap();
        app.wait_for_gone("Former Artist", std::time::Duration::from_millis(100))
            .unwrap();
        app.press("Show former members").unwrap();
        app.wait_for("Former Artist").unwrap();
    }

    #[derive(Default)]
    struct LoaderStats {
        requested: Vec<String>,
        in_flight: usize,
        max_in_flight: usize,
    }

    fn sample_artist() -> ArtistResponse {
        let albums = (1..=12)
            .map(|i| {
                release_item(
                    &format!("album-{i}"),
                    &format!("Album {i}"),
                    if i == 4 { None } else { Some("2020-01-01") },
                )
            })
            .collect();
        let eps = (1..=2)
            .map(|i| release_item(&format!("ep-{i}"), &format!("EP {i}"), Some("2019-05-01")))
            .collect();
        let singles = (1..=3)
            .map(|i| {
                release_item(
                    &format!("single-{i}"),
                    &format!("Single {i}"),
                    Some("2018-03-01"),
                )
            })
            .collect();
        let live = vec![release_item("live-1", "Live 1", Some("2017-11-01"))];

        ArtistResponse {
            id: "artist-1".into(),
            name: "Test Artist".into(),
            sort_name: "Artist, Test".into(),
            aliases: vec![],
            disambiguation: None,
            artist_type: Some("Group".into()),
            country: Some("GB".into()),
            area: None,
            life_span: None,
            genres: vec![],
            related_artists: vec![],
            similar_artists: vec![],
            members: vec![],
            former_members: vec![],
            discography: Discography {
                albums,
                eps,
                singles,
                live,
                compilations: vec![],
                soundtracks: vec![],
                remixes: vec![],
                other: vec![],
            },
        }
    }

    static TEST_STATS: Mutex<Option<Arc<Mutex<LoaderStats>>>> = Mutex::new(None);

    #[component]
    fn DiscographyPreview() -> impl IntoElement {
        let stats = TEST_STATS
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Arc::new(Mutex::new(LoaderStats::default())));

        let loader: ReviewSummaryLoader = Arc::new(move |rg_id: String| {
            let stats = stats.clone();
            Box::pin(async move {
                {
                    let mut guard = stats.lock().unwrap();
                    guard.requested.push(rg_id.clone());
                    guard.in_flight += 1;
                    if guard.in_flight > guard.max_in_flight {
                        guard.max_in_flight = guard.in_flight;
                    }
                }
                timer(Duration::from_millis(20)).await;
                {
                    let mut guard = stats.lock().unwrap();
                    guard.in_flight = guard.in_flight.saturating_sub(1);
                }
                match rg_id.as_str() {
                    "album-1" => Ok(ReleaseGroupReviewSummary {
                        count: 12,
                        average_rating: Some(AverageRating {
                            rating: 4.5,
                            count: 10,
                        }),
                    }),
                    "album-2" => Ok(ReleaseGroupReviewSummary {
                        count: 1,
                        average_rating: Some(AverageRating {
                            rating: 5.0,
                            count: 1,
                        }),
                    }),
                    "album-3" => Ok(ReleaseGroupReviewSummary {
                        count: 3,
                        average_rating: None,
                    }),
                    "album-4" => Ok(ReleaseGroupReviewSummary {
                        count: 0,
                        average_rating: None,
                    }),
                    "album-5" => Err("rate limited".into()),
                    "single-1" => Ok(ReleaseGroupReviewSummary {
                        count: 7,
                        average_rating: Some(AverageRating {
                            rating: 3.8,
                            count: 5,
                        }),
                    }),
                    _ => Ok(ReleaseGroupReviewSummary {
                        count: 2,
                        average_rating: Some(AverageRating {
                            rating: 4.0,
                            count: 2,
                        }),
                    }),
                }
            })
        });

        scroll().flex_1().child(
            view()
                .max_w(px(960.0))
                .w_full()
                .p_6()
                .child(artist_content_with_loader(sample_artist(), loader, None)),
        )
    }

    #[test]
    fn discography_schedules_lazily_handles_states_and_expands_other_releases() {
        let stats = Arc::new(Mutex::new(LoaderStats::default()));
        *TEST_STATS.lock().unwrap() = Some(stats.clone());

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(900.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<DiscographyPreview>())
        })
        .unwrap();

        // Section headings with counts & loading placeholders appear immediately.
        app.wait_for("Albums (12)").unwrap();
        app.wait_for("EPs (2)").unwrap();
        app.wait_for("Other releases (4)").unwrap();
        app.wait_for("Date unknown").unwrap();
        app.wait_for("…").unwrap();

        // Before advancing time, only the first 4 concurrent requests are in-flight
        // (queued from albums 1..=8 and eps 1..=2; albums 9..=12 and Other releases are not queued).
        {
            let guard = stats.lock().unwrap();
            assert_eq!(guard.in_flight, 4);
            assert!(guard.requested.contains(&"album-1".to_owned()));
            assert!(guard.requested.contains(&"album-4".to_owned()));
            assert!(!guard.requested.contains(&"album-9".to_owned()));
            assert!(!guard.requested.contains(&"single-1".to_owned()));
            assert!(!guard.requested.contains(&"live-1".to_owned()));
        }

        // Advance manual clock to resolve the queued batches (max 4 concurrent).
        app.run_for(Duration::from_millis(80)).unwrap();

        {
            let requested = stats.lock().unwrap().requested.clone();
            assert!(requested.contains(&"album-8".to_owned()));
            assert!(requested.contains(&"ep-1".to_owned()));
            assert!(requested.contains(&"ep-2".to_owned()));
            assert!(!requested.contains(&"album-9".to_owned()));
            assert!(!requested.contains(&"single-1".to_owned()));
            assert!(!requested.contains(&"live-1".to_owned()));
        }

        // Verify all fallback and resolved states.
        app.wait_for("★ 4.5").unwrap();
        app.wait_for("10 ratings").unwrap();
        app.wait_for("12 reviews").unwrap();
        app.wait_for("Average rating 4.5 out of 5").unwrap();
        app.wait_for("★ 5.0").unwrap();
        app.wait_for("1 rating").unwrap();
        app.wait_for("1 review").unwrap();
        app.wait_for("3 reviews").unwrap();
        app.wait_for("0 ratings").unwrap();
        app.wait_for("0 reviews").unwrap();
        assert!(app.screen().count("text:/—/").unwrap() >= 5);

        let max_in_flight = stats.lock().unwrap().max_in_flight;
        assert!(
            max_in_flight <= MAX_CONCURRENT_REVIEW_REQUESTS,
            "expected max_in_flight <= 4, got {max_in_flight}"
        );
        assert!(max_in_flight >= 2, "expected concurrent batching, got {max_in_flight}");

        // Scroll Albums list to reveal later rows and trigger lazy fetching for album-9..=12.
        app.scroll("Albums list", px(500.0)).unwrap();
        app.run_for(Duration::from_millis(60)).unwrap();
        {
            let requested = stats.lock().unwrap().requested.clone();
            assert!(requested.contains(&"album-9".to_owned()));
            assert!(requested.contains(&"album-12".to_owned()));
        }

        // Expand Other releases and verify Singles (3) + Live (1) mount and fetch.
        app.press("Show other releases").unwrap();
        app.wait_for("Singles (3)").unwrap();
        app.wait_for("Live (1)").unwrap();
        app.run_for(Duration::from_millis(60)).unwrap();
        app.wait_for("★ 3.8").unwrap();
        app.wait_for("5 ratings").unwrap();
        app.wait_for("7 reviews").unwrap();
        {
            let requested = stats.lock().unwrap().requested.clone();
            assert!(requested.contains(&"single-1".to_owned()));
            assert!(requested.contains(&"live-1".to_owned()));
        }

        // Verify keyboard reachability of discography row buttons.
        assert!(app.screen().count("role:button[Open Album 1]").unwrap() == 1);
        app.press_key("tab").unwrap();
    }

    fn release_item_with_cover(id: &str, title: &str, date: Option<&str>) -> ReleaseGroupItem {
        ReleaseGroupItem {
            id: id.into(),
            title: title.into(),
            primary_type: Some("Album".into()),
            secondary_types: vec![],
            first_release_date: date.map(str::to_owned),
            cover_art_url: format!("https://coverartarchive.org/release-group/{id}/front-250"),
        }
    }

    #[component]
    fn LazyCoversArtistPreview() -> impl IntoElement {
        let loader: ReviewSummaryLoader = Arc::new(|_| {
            Box::pin(async {
                Ok(ReleaseGroupReviewSummary {
                    count: 0,
                    average_rating: None,
                })
            })
        });
        let artist = ArtistResponse {
            id: "artist-1".into(),
            name: "Cover Test Artist".into(),
            sort_name: "Cover Test Artist".into(),
            artist_type: None,
            disambiguation: None,
            area: None,
            country: None,
            life_span: None,
            aliases: vec![],
            genres: vec![],
            members: vec![],
            former_members: vec![],
            related_artists: vec![],
            similar_artists: vec![],
            discography: Discography {
                albums: (1..=12)
                    .map(|i| {
                        release_item_with_cover(
                            &format!("album-{i}"),
                            &format!("Album {i}"),
                            Some("2020"),
                        )
                    })
                    .collect(),
                eps: (1..=4)
                    .map(|i| {
                        release_item_with_cover(
                            &format!("ep-{i}"),
                            &format!("EP {i}"),
                            Some("2021"),
                        )
                    })
                    .collect(),
                singles: vec![],
                live: vec![],
                compilations: vec![],
                soundtracks: vec![],
                remixes: vec![],
                other: vec![],
            },
        };
        ui::page_scroll_with_viewport(960.0, move |viewport| {
            artist_content_with_loader(artist, loader, Some(viewport))
        })
    }

    #[test]
    fn discography_covers_load_lazily_on_inner_and_outer_scroll() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(340.0)),
            environment: macos_environment(),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(Root::of::<LazyCoversArtistPreview>())
        })
        .unwrap();

        app.wait_for("Albums (12)").unwrap();
        app.settle();

        // Visible Albums (1..=5) + 2 prefetch rows (6..=7) mount their cover images.
        assert_eq!(app.screen().count("Cover art for Album 1").unwrap(), 1);
        assert_eq!(app.screen().count("Cover art for Album 7").unwrap(), 1);
        // Off-screen Albums (8..=12) do not mount cover images yet.
        assert_eq!(app.screen().count("Cover art for Album 8").unwrap(), 0);
        assert_eq!(app.screen().count("Cover art for Album 12").unwrap(), 0);
        // EPs section is below the fold of the outer page scroll, so its covers stay unmounted.
        assert_eq!(app.screen().count("Cover art for EP 1").unwrap(), 0);

        // Scrolling the Albums list reveals later album covers without unmounting earlier ones.
        app.scroll("Albums list", px(500.0)).unwrap();
        app.settle();
        assert_eq!(app.screen().count("Cover art for Album 1").unwrap(), 1);
        assert_eq!(app.screen().count("Cover art for Album 12").unwrap(), 1);
        assert_eq!(app.screen().count("Cover art for EP 1").unwrap(), 0);

        // Scrolling the outer page reveals the EPs section and mounts its cover images.
        app.scroll("Page content", px(500.0)).unwrap();
        app.settle();
        assert_eq!(app.screen().count("Cover art for EP 1").unwrap(), 1);
    }

    #[component]
    fn ArtistAliasesPreview() -> impl IntoElement {
        let loader: ReviewSummaryLoader = Arc::new(|_| {
            Box::pin(async {
                Ok(ReleaseGroupReviewSummary {
                    count: 0,
                    average_rating: None,
                })
            })
        });
        let artist = ArtistResponse {
            id: "artist-aliases".into(),
            name: "MF DOOM".into(),
            sort_name: "MF DOOM".into(),
            aliases: vec![
                "MF DOOM".into(),
                "Daniel Dumile".into(),
                "Viktor Vaughn".into(),
                "King Geedorah".into(),
                "Metal Fingers".into(),
                "Zev Love X".into(),
                "DOOM".into(),
                "Metal Face".into(),
                "Supervillain".into(),
            ],
            disambiguation: None,
            artist_type: Some("Person".into()),
            country: Some("US".into()),
            area: None,
            life_span: None,
            genres: vec![],
            related_artists: vec![],
            similar_artists: vec![],
            members: vec![],
            former_members: vec![],
            discography: Discography::default(),
        };
        artist_content_with_loader(artist, loader, None)
    }

    #[test]
    fn artist_page_shows_aliases_and_expands_overflow() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(720.0)),
            environment: macos_environment(),
            ..EngineConfig::new(Root::of::<ArtistAliasesPreview>())
        })
        .unwrap();

        app.wait_for(
            "Also known as: Daniel Dumile, Viktor Vaughn, King Geedorah, Metal Fingers, Zev Love X, DOOM",
        )
        .unwrap();
        app.wait_for("+2 more").unwrap();
        app.wait_for_gone("Metal Face", Duration::from_millis(100))
            .unwrap();

        app.press("Show all aliases").unwrap();
        app.wait_for(
            "Also known as: Daniel Dumile, Viktor Vaughn, King Geedorah, Metal Fingers, Zev Love X, DOOM, Metal Face, Supervillain",
        )
        .unwrap();
        app.wait_for("Show fewer").unwrap();

        app.press("Show fewer aliases").unwrap();
        app.wait_for("+2 more").unwrap();
    }
}
