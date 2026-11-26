use nsh_base::{nav_page, theme};
use nsh_core::{element::Screen, prelude::*};

use crate::{
    features::catalog::{self, countries, types::*},
    nav::Route,
    ui,
};

pub fn search(query: String, target: Target, filters: Filters) -> Screen {
    let country_label = filters
        .country
        .as_deref()
        .map(|country| countries::label(country).to_owned());
    let results = resource(
        {
            let query = query.clone();
            move || Some((query.clone(), target, filters.clone()))
        },
        |(query, target, filters), _| async move { catalog::search(query, target, filters).await },
    );
    let title = if query.trim().is_empty() {
        "Filtered results".to_owned()
    } else {
        format!("Search: {query}")
    };
    nav_page().title(title).child(ui::page_scroll_with_viewport(
        960.0,
        move |viewport| {
            view()
                .gap_5()
                .child(ui::heading(if query.trim().is_empty() {
                    "Filtered results".to_owned()
                } else {
                    format!("Results for “{query}”")
                }))
                .child(country_label.map(|label| ui::body(format!("Country: {label}"))))
                .child(when(
                    move || results.loading(),
                    || ui::body("Searching MusicBrainz…"),
                ))
                .child(when(
                    move || results.error().is_some(),
                    move || ui::error_text(move || results.error().unwrap_or_default()),
                ))
                .child(when(
                    move || results.with(|value| value.is_some()),
                    move || {
                        search_results(
                            untracked(|| results.get().unwrap_or_default()),
                            Some(viewport),
                        )
                    },
                ))
        },
    ))
}

fn search_results(data: SearchResponse, viewport: Option<ui::ScrollViewport>) -> impl IntoElement {
    let total = data.artists.len() + data.releases.len() + data.recordings.len();
    let summary = if total == 0 {
        SharedString::from("No matches. Try another search.")
    } else {
        SharedString::from(format!("{total} results"))
    };
    let results_top = signal(None::<f32>);
    let results_vp = viewport.map(|vp| vp.child_at(results_top));

    view()
        .gap_6()
        .on_layout(move |bounds: &Bounds<Points>| {
            results_top.set(Some(bounds.origin.y.0));
        })
        .child(ui::body(summary))
        .child(
            (!data.artists.is_empty()).then(|| {
                result_section(
                    "Artists",
                    data.artists.len(),
                    data.artists.into_iter().map(artist_row),
                )
            }),
        )
        .child((!data.releases.is_empty()).then(|| {
            let section_top = signal(None::<f32>);
            let section_vp = results_vp.map(|vp| vp.child_at(section_top));
            result_section(
                "Releases",
                data.releases.len(),
                data.releases
                    .into_iter()
                    .map(move |release| release_row(release, section_vp)),
            )
            .on_layout(move |bounds: &Bounds<Points>| {
                section_top.set(Some(bounds.origin.y.0));
            })
        }))
        .child(
            (!data.recordings.is_empty()).then(|| {
                result_section(
                    "Tracks",
                    data.recordings.len(),
                    data.recordings.into_iter().map(recording_row),
                )
            }),
        )
}

fn result_section<E: IntoElement>(
    title: &'static str,
    count: usize,
    rows: impl IntoIterator<Item = E>,
) -> View {
    view()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .pt_4()
        .child(text(format!("{title} ({count})")).font_weight(FontWeight::SEMIBOLD))
        .children(rows)
}

fn interactive_row() -> View {
    view()
        .flex_row()
        .items_center()
        .w_full()
        .px_3()
        .py_3()
        .rounded_md()
        .border_b_1()
        .border_color(move || theme().border)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().muted))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
}

const SEARCH_ALIAS_LIMIT: usize = 4;

fn format_artist_aliases(name: &str, aliases: &[String]) -> Option<String> {
    let cleaned = catalog::normalize_aliases(name, aliases);
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.len() <= SEARCH_ALIAS_LIMIT {
        Some(format!("Also known as: {}", cleaned.join(", ")))
    } else {
        let shown = cleaned[..SEARCH_ALIAS_LIMIT].join(", ");
        let extra = cleaned.len() - SEARCH_ALIAS_LIMIT;
        Some(format!("Also known as: {shown} (+{extra} more)"))
    }
}

fn artist_row(artist: ArtistHit) -> impl IntoElement {
    let aliases = format_artist_aliases(&artist.name, &artist.aliases);
    let subtitle = artist
        .disambiguation
        .or(artist.country)
        .filter(|value| !value.is_empty());
    ui::route_link(
        Route::Artist(artist.id),
        artist.name.clone(),
        interactive_row()
            .justify_between()
            .gap_4()
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1()
                    .child(text(artist.name).text_sm().font_weight(FontWeight::MEDIUM))
                    .child(aliases.map(|line| {
                        text(line)
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    }))
                    .child(subtitle.map(|value| {
                        text(value)
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    })),
            )
            .child(text("›").text_color(move || theme().muted_foreground)),
    )
}

fn release_row(
    release: ReleaseGroupHit,
    viewport: Option<ui::ScrollViewport>,
) -> impl IntoElement {
    let date = release
        .first_release_date
        .map(SharedString::from)
        .unwrap_or_else(|| SharedString::from("Date unknown"));
    let row_bounds = signal(None::<(f32, f32)>);
    view()
        .w_full()
        .on_layout(move |bounds: &Bounds<Points>| {
            row_bounds.set(Some((bounds.origin.y.0, bounds.size.height.0)));
        })
        .child(ui::route_link(
            Route::ReleaseGroup(release.id),
            release.title.clone(),
            interactive_row()
                .gap_3()
                .child(ui::lazy_cover(
                    release.cover_art_url,
                    release.title.clone(),
                    48.0,
                    move || {
                        viewport.map_or(true, |vp| {
                            vp.is_visible(row_bounds.get(), ui::COVER_PREFETCH_MARGIN)
                        })
                    },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(text(release.title).text_sm().font_weight(FontWeight::MEDIUM))
                        .child(
                            text(release.artist_credit)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(date)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        ))
}

fn recording_row(recording: RecordingHit) -> impl IntoElement {
    view()
        .flex_row()
        .justify_between()
        .gap_3()
        .px_2()
        .py_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .gap_1()
                .child(text(recording.title).text_sm().font_weight(FontWeight::MEDIUM))
                .child(
                    text(recording.artist_credit)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(text("›").text_color(move || theme().muted_foreground))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Environment, Root};
    use nsh_testing::Headless;

    #[component]
    fn LazySearchResultsPreview() -> impl IntoElement {
        let data = SearchResponse {
            artists: (1..=15)
                .map(|i| ArtistHit {
                    id: format!("artist-{i}"),
                    name: format!("Artist {i}"),
                    disambiguation: None,
                    country: Some("US".into()),
                    aliases: vec![],
                    tags: vec![],
                })
                .collect(),
            releases: (1..=12)
                .map(|i| ReleaseGroupHit {
                    id: format!("release-{i}"),
                    release_group_id: Some(format!("release-{i}")),
                    title: format!("Release {i}"),
                    artist_credit: "Artist 1".into(),
                    first_release_date: Some("2020".into()),
                    primary_type: Some("Album".into()),
                    cover_art_url: format!(
                        "https://coverartarchive.org/release-group/release-{i}/front-250"
                    ),
                })
                .collect(),
            recordings: vec![],
        };
        ui::page_scroll_with_viewport(960.0, move |viewport| {
            view()
                .gap_5()
                .child(ui::heading("Results for “test”"))
                .child(search_results(data, Some(viewport)))
        })
    }

    #[test]
    fn search_release_covers_load_only_when_scrolled_near_viewport() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(500.0)),
            environment: Environment {
                os: Os::MacOs,
                ..Environment::default()
            },
            ..EngineConfig::new(Root::of::<LazySearchResultsPreview>())
        })
        .unwrap();

        app.wait_for("Results for “test”").unwrap();
        app.settle();

        // 15 Artists push Releases completely below the fold: no release covers load initially.
        assert_eq!(app.screen().count("Cover art for Release 1").unwrap(), 0);
        assert_eq!(app.screen().count("Cover art for Release 12").unwrap(), 0);

        // Scroll down to bring the top of Releases into view: early covers mount, bottom ones stay deferred.
        app.scroll("Page content", px(850.0)).unwrap();
        app.settle();
        assert_eq!(app.screen().count("Cover art for Release 1").unwrap(), 1);
        assert_eq!(app.screen().count("Cover art for Release 12").unwrap(), 0);

        // Scroll to the bottom of Releases: remaining covers mount and earlier ones remain mounted.
        app.scroll("Page content", px(1200.0)).unwrap();
        app.settle();
        assert_eq!(app.screen().count("Cover art for Release 1").unwrap(), 1);
        assert_eq!(app.screen().count("Cover art for Release 12").unwrap(), 1);
    }

    #[component]
    fn ArtistAliasesSearchPreview() -> impl IntoElement {
        let data = SearchResponse {
            artists: vec![
                ArtistHit {
                    id: "artist-1".into(),
                    name: "Radiohead".into(),
                    aliases: vec![
                        "radiohead".into(),
                        "On a Friday".into(),
                        "レディオヘッド".into(),
                    ],
                    disambiguation: Some("UK rock band".into()),
                    country: Some("GB".into()),
                    tags: vec![],
                },
                ArtistHit {
                    id: "artist-2".into(),
                    name: "MF DOOM".into(),
                    aliases: vec![
                        "Daniel Dumile".into(),
                        "Viktor Vaughn".into(),
                        "King Geedorah".into(),
                        "Metal Fingers".into(),
                        "Zev Love X".into(),
                        "DOOM".into(),
                    ],
                    disambiguation: None,
                    country: Some("US".into()),
                    tags: vec![],
                },
                ArtistHit {
                    id: "artist-3".into(),
                    name: "Solo".into(),
                    aliases: vec!["Solo".into()],
                    disambiguation: None,
                    country: Some("US".into()),
                    tags: vec![],
                },
            ],
            releases: vec![],
            recordings: vec![],
        };
        search_results(data, None)
    }

    #[test]
    fn search_results_show_artist_aliases_and_truncate_overflow() {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1280.0), px(720.0)),
            environment: Environment {
                os: Os::MacOs,
                ..Environment::default()
            },
            ..EngineConfig::new(Root::of::<ArtistAliasesSearchPreview>())
        })
        .unwrap();

        app.wait_for("Also known as: On a Friday, レディオヘッド")
            .unwrap();
        app.wait_for(
            "Also known as: Daniel Dumile, Viktor Vaughn, King Geedorah, Metal Fingers (+2 more)",
        )
        .unwrap();
        app.wait_for("Solo").unwrap();
        assert_eq!(app.screen().count("text:/Also known as:/").unwrap(), 2);
    }
}
