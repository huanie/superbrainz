//! Pure transforms from MusicBrainz entities into the app's response types.
//!
//! Kept free of I/O so the grouping and master-selection heuristics can be
//! tested directly.

use musicbrainz_rs::entity::{
    artist::Artist,
    artist_credit::ArtistCredit as MbArtistCredit,
    recording::Recording,
    relations::RelationContent,
    release::{Release, ReleaseStatus},
    release_group::ReleaseGroup,
};
use serde::Deserialize;

use super::types::*;

const CAA_RG: &str = "https://coverartarchive.org/release-group/";
const CAA_RELEASE: &str = "https://coverartarchive.org/release/";

pub fn normalize_aliases<I, S>(primary_name: &str, aliases: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut seen = std::collections::HashSet::new();
    let primary_key = primary_name.trim().to_lowercase();
    if !primary_key.is_empty() {
        seen.insert(primary_key);
    }
    let mut out = Vec::new();
    for alias in aliases {
        let trimmed = alias.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_lowercase()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub fn build_artist(
    artist: Artist,
    rgs: Vec<ReleaseGroup>,
    release_groups_total: usize,
) -> ArtistResponse {
    let id = artist.id;
    let aliases = normalize_aliases(
        &artist.name,
        artist.aliases.into_iter().flatten().map(|alias| alias.name),
    );

    let mut related = std::collections::BTreeMap::new();
    let mut members = std::collections::BTreeMap::new();
    let mut former_members = std::collections::BTreeMap::new();
    for relation in artist.relations.into_iter().flatten() {
        if relation.relation_type != "member of band" {
            continue;
        }
        let RelationContent::Artist(target) = relation.content else {
            continue;
        };
        if relation.direction == "forward" && target.id != id {
            related.insert(target.id, target.name);
        } else if relation.direction == "backward" {
            let member = ArtistMember {
                id: target.id,
                name: target.name,
                begin: relation.begin.map(|date| date.0),
                end: relation.end.map(|date| date.0),
            };
            let key = member.id.clone();
            if relation.ended.unwrap_or(false) || member.end.is_some() {
                if !members.contains_key(&key) {
                    former_members.insert(key, member);
                }
            } else {
                former_members.remove(&key);
                members.insert(key, member);
            }
        }
    }

    let release_groups_loaded = rgs.len();
    let release_groups_total = release_groups_total.max(release_groups_loaded);

    ArtistResponse {
        id,
        name: artist.name,
        aliases,
        disambiguation: non_empty_owned(artist.disambiguation),
        country: artist.country,
        area: artist.area.map(|area| area.name),
        life_span: artist.life_span.map(|life| LifeSpan {
            begin: life.begin.map(|date| date.0),
            end: life.end.map(|date| date.0),
            ended: life.ended.unwrap_or(false),
        }),
        genres: artist
            .genres
            .into_iter()
            .flatten()
            .map(|genre| genre.name)
            .collect(),
        related_artists: related
            .into_iter()
            .map(|(id, name)| RelatedArtist { id, name })
            .collect(),
        similar_artists: Vec::new(),
        members: members.into_values().collect(),
        former_members: former_members.into_values().collect(),
        discography: group_discography(rgs),
        release_groups_loaded,
        release_groups_total,
    }
}

fn sort_release_groups(items: &mut [ReleaseGroupItem]) {
    // Newest first, undated items last, ties broken for determinism.
    items.sort_by(|a, b| {
        a.first_release_date
            .is_none()
            .cmp(&b.first_release_date.is_none())
            .then_with(|| b.first_release_date.cmp(&a.first_release_date))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn section_vec_mut(discography: &mut Discography, section: Section) -> &mut Vec<ReleaseGroupItem> {
    match section {
        Section::Albums => &mut discography.albums,
        Section::Eps => &mut discography.eps,
        Section::Singles => &mut discography.singles,
        Section::Live => &mut discography.live,
        Section::Compilations => &mut discography.compilations,
        Section::Soundtracks => &mut discography.soundtracks,
        Section::Remixes => &mut discography.remixes,
        Section::Other => &mut discography.other,
    }
}

pub fn group_discography(rgs: Vec<ReleaseGroup>) -> Discography {
    let mut items: Vec<ReleaseGroupItem> = rgs.into_iter().map(release_group_item).collect();
    sort_release_groups(&mut items);

    items
        .into_iter()
        .fold(Discography::default(), |mut out, item| {
            let section = section_of(&item);
            section_vec_mut(&mut out, section).push(item);
            out
        })
}

pub fn build_artist_release_groups_page(
    rgs: Vec<ReleaseGroup>,
    total: usize,
    offset: usize,
) -> ArtistReleaseGroupsPage {
    let items: Vec<ReleaseGroupItem> = rgs.into_iter().map(release_group_item).collect();
    ArtistReleaseGroupsPage {
        total: total.max(offset + items.len()),
        items,
        offset,
    }
}

pub fn merge_discography(discography: &mut Discography, new_items: Vec<ReleaseGroupItem>) -> usize {
    let mut seen: std::collections::HashSet<String> = [
        &discography.albums,
        &discography.eps,
        &discography.singles,
        &discography.live,
        &discography.compilations,
        &discography.soundtracks,
        &discography.remixes,
        &discography.other,
    ]
    .into_iter()
    .flat_map(|list| list.iter().map(|item| item.id.clone()))
    .collect();

    let mut dirty = [false; 8];
    let mut added = 0;
    for item in new_items {
        if !seen.insert(item.id.clone()) {
            continue;
        }
        let section = section_of(&item);
        dirty[section as usize] = true;
        section_vec_mut(discography, section).push(item);
        added += 1;
    }

    const ALL_SECTIONS: [Section; 8] = [
        Section::Albums,
        Section::Eps,
        Section::Singles,
        Section::Live,
        Section::Compilations,
        Section::Soundtracks,
        Section::Remixes,
        Section::Other,
    ];
    for (idx, section) in ALL_SECTIONS.into_iter().enumerate() {
        if dirty[idx] {
            sort_release_groups(section_vec_mut(discography, section));
        }
    }
    added
}

pub fn release_group_item(rg: ReleaseGroup) -> ReleaseGroupItem {
    let cover_art_url = format!("{CAA_RG}{}/front-250", rg.id);
    ReleaseGroupItem {
        cover_art_url,
        id: rg.id,
        title: rg.title,
        primary_type: rg.primary_type.as_ref().and_then(enum_string),
        secondary_types: rg.secondary_types.iter().filter_map(enum_string).collect(),
        first_release_date: rg.first_release_date.map(|date| date.0),
    }
}

/// Sections the discography is split into, in response field order.
#[derive(Clone, Copy)]
enum Section {
    Albums = 0,
    Eps = 1,
    Singles = 2,
    Live = 3,
    Compilations = 4,
    Soundtracks = 5,
    Remixes = 6,
    Other = 7,
}

/// Any secondary type moves the item out of the studio sections; known
/// secondaries get their own section, everything else lands in `other`.
fn section_of(rg: &ReleaseGroupItem) -> Section {
    if !rg.secondary_types.is_empty() {
        return rg
            .secondary_types
            .iter()
            .find_map(|st| match st.as_str() {
                "Live" => Some(Section::Live),
                "Compilation" => Some(Section::Compilations),
                "Soundtrack" => Some(Section::Soundtracks),
                "Remix" => Some(Section::Remixes),
                _ => None,
            })
            .unwrap_or(Section::Other);
    }
    match rg.primary_type.as_deref() {
        Some("Album") => Section::Albums,
        Some("EP") => Section::Eps,
        Some("Single") => Section::Singles,
        _ => Section::Other,
    }
}

pub fn edition_from_release(release: Release) -> Edition {
    Edition {
        date: release.date.map(|date| date.0),
        id: release.id,
        title: release.title,
        country: release.country,
        format: release
            .media
            .into_iter()
            .flatten()
            .next()
            .and_then(|media| media.format),
    }
}

pub fn build_editions_page(
    releases: Vec<Release>,
    total: usize,
    offset: usize,
) -> EditionsPage {
    let mut editions: Vec<Edition> = releases
        .into_iter()
        .map(edition_from_release)
        .collect();
    editions.sort_by(|a, b| {
        (a.date.is_none(), &a.date, &a.id).cmp(&(b.date.is_none(), &b.date, &b.id))
    });
    EditionsPage {
        total: total.max(offset + editions.len()),
        editions,
        offset,
    }
}

pub fn build_release(
    rg: ReleaseGroup,
    editions: Vec<Release>,
    editions_total: usize,
    chosen: Release,
) -> ReleaseResponse {
    let release_group = ReleaseGroupSummary {
        id: rg.id,
        primary_type: rg.primary_type.as_ref().and_then(enum_string),
        secondary_types: rg.secondary_types.iter().filter_map(enum_string).collect(),
        first_release_date: rg.first_release_date.map(|date| date.0),
    };

    let mut editions: Vec<Edition> = editions
        .into_iter()
        .map(edition_from_release)
        .collect();
    editions.sort_by(|a, b| {
        (a.date.is_none(), &a.date, &a.id).cmp(&(b.date.is_none(), &b.date, &b.id))
    });
    let editions_total = editions_total.max(editions.len());

    let release_id = chosen.id;
    let artist_credit = typed_credit(chosen.artist_credit.as_deref());
    let release = ReleaseDetails {
        cover_art_url: format!("{CAA_RELEASE}{release_id}/front-500"),
        id: release_id,
        title: chosen.title,
        status: chosen.status.as_ref().and_then(enum_string),
        date: chosen.date.map(|date| date.0),
        country: chosen.country,
        barcode: chosen.barcode.and_then(non_empty_owned),
        labels: chosen
            .label_info
            .into_iter()
            .flatten()
            .filter_map(|info| info.label.map(|label| label.name))
            .collect(),
        artist_credit,
        artists: chosen
            .artist_credit
            .into_iter()
            .flatten()
            .map(|credit| ArtistCredit {
                id: credit.artist.id,
                name: credit.name,
                joinphrase: credit.joinphrase.unwrap_or_default(),
            })
            .collect(),
        discs: chosen
            .media
            .into_iter()
            .flatten()
            .map(|media| Disc {
                position: media.position.map(u64::from),
                title: media.title,
                format: media.format,
                tracks: media
                    .tracks
                    .into_iter()
                    .flatten()
                    .map(|track| Track {
                        recording_id: track.recording.as_ref().map(|r| r.id.clone()),
                        number: Some(track.number),
                        title: track.title,
                        length: track.length.map(u64::from).or_else(|| {
                            track
                                .recording
                                .as_ref()
                                .and_then(|r| r.length.map(u64::from))
                        }),
                    })
                    .collect(),
            })
            .collect(),
    };

    ReleaseResponse {
        release,
        release_group,
        editions,
        editions_total,
    }
}

/// Deterministic master-release pick: official status first, then date
/// proximity to the release group's first release date, then CD/Digital
/// Media formats, then earliest date, then id.
pub fn pick_master(
    editions: &[Release],
    rg_first_release_date: Option<&str>,
) -> Option<String> {
    let rg_days = rg_first_release_date.and_then(to_days);
    editions
        .iter()
        .min_by_key(|edition| {
            let date = edition.date.as_ref().map(|date| date.0.as_str());
            let dist = match (date.and_then(to_days), rg_days) {
                (Some(d), Some(r)) => (d - r).abs(),
                (_, None) => 0,
                (None, Some(_)) => i64::MAX / 4,
            };
            let status_rank = i64::from(edition.status != Some(ReleaseStatus::Official));
            let fmt_rank = i64::from(
                !edition
                    .media
                    .iter()
                    .flatten()
                    .any(|media| matches!(media.format.as_deref(), Some("CD" | "Digital Media"))),
            );
            (
                status_rank,
                dist,
                fmt_rank,
                date.is_none(),
                date.unwrap_or(""),
                edition.id.as_str(),
            )
        })
        .map(|edition| edition.id.clone())
}

/// Approximate day number; good enough for comparing dates by distance.
fn to_days(s: &str) -> Option<i64> {
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(1);
    let d: i64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(1);
    Some(y * 372 + m * 31 + d)
}

pub fn artist_hit(v: Artist) -> ArtistHit {
    let aliases = normalize_aliases(
        &v.name,
        v.aliases.into_iter().flatten().map(|alias| alias.name),
    );
    ArtistHit {
        id: v.id,
        name: v.name,
        aliases,
        disambiguation: non_empty(&v.disambiguation),
        country: v.country,
    }
}

pub fn release_group_hit(v: ReleaseGroup) -> ReleaseGroupHit {
    let id = v.id;
    ReleaseGroupHit {
        cover_art_url: format!("{CAA_RG}{id}/front-250"),
        id,
        title: v.title,
        artist_credit: typed_credit(v.artist_credit.as_deref()),
        first_release_date: v.first_release_date.map(|date| date.0),
    }
}

pub fn recording_hit(v: Recording) -> RecordingHit {
    let (release_id, release_group_id, release_title) = v
        .releases
        .and_then(|releases| releases.into_iter().next())
        .map(|release| {
            (
                Some(release.id),
                release.release_group.map(|group| group.id),
                Some(release.title),
            )
        })
        .unwrap_or_default();
    RecordingHit {
        id: v.id,
        title: v.title,
        artist_credit: typed_credit(v.artist_credit.as_deref()),
        length: v.length.map(u64::from),
        cover_art_url: release_id
            .as_ref()
            .map(|id| format!("{CAA_RELEASE}{id}/front-250"))
            .or_else(|| {
                release_group_id
                    .as_ref()
                    .map(|id| format!("{CAA_RG}{id}/front-250"))
            }),
        release_id,
        release_group_id,
        release_title,
    }
}

fn typed_credit(credits: Option<&[MbArtistCredit]>) -> String {
    let credits = credits.unwrap_or_default();
    let capacity: usize = credits
        .iter()
        .map(|c| c.name.len() + c.joinphrase.as_deref().map_or(0, str::len))
        .sum();
    let mut out = String::with_capacity(capacity);
    for credit in credits {
        out.push_str(&credit.name);
        if let Some(join) = credit.joinphrase.as_deref() {
            out.push_str(join);
        }
    }
    let trimmed = out.trim();
    if trimmed.len() == out.len() {
        out
    } else {
        trimmed.to_owned()
    }
}

fn enum_string<T: serde::Serialize>(value: &T) -> Option<String> {
    let serialized = serde_json::to_string(value).ok()?;
    serialized
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .map(str::to_owned)
}

fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_owned())
}

fn non_empty_owned(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

#[derive(Debug, Deserialize)]
pub struct CritiqueBrainzReviewsPayload {
    pub count: Option<usize>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub average_rating: Option<RawAverageRating>,
    #[serde(default)]
    pub reviews: Vec<RawReview>,
}

#[derive(Debug, Deserialize)]
pub struct RawAverageRating {
    pub rating: Option<f64>,
    #[serde(default)]
    pub count: usize,
}

#[derive(Debug, Deserialize)]
pub struct RawReview {
    pub id: Option<String>,
    pub text: Option<String>,
    pub user: Option<RawReviewUser>,
    pub rating: Option<u64>,
    pub published_on: Option<String>,
    pub created: Option<String>,
    pub source: Option<String>,
    pub source_url: Option<String>,
    pub votes: Option<RawReviewVotes>,
    pub votes_positive_count: Option<u64>,
    pub votes_negative_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct RawReviewUser {
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RawReviewVotes {
    pub positive: Option<u64>,
    pub negative: Option<u64>,
}

pub(crate) fn normalize_star_rating(raw: u64) -> Option<u8> {
    match raw {
        1..=5 => Some(raw as u8),
        6..=100 => Some(((raw as f64) / 20.0).round().clamp(1.0, 5.0) as u8),
        _ => None,
    }
}

pub(crate) fn extract_review_votes(
    votes: Option<(Option<u64>, Option<u64>)>,
    positive_fallback: Option<u64>,
    negative_fallback: Option<u64>,
) -> (u64, u64) {
    match votes {
        Some((pos, neg)) => (
            pos.or(positive_fallback).unwrap_or(0),
            neg.or(negative_fallback).unwrap_or(0),
        ),
        None => (
            positive_fallback.unwrap_or(0),
            negative_fallback.unwrap_or(0),
        ),
    }
}

pub fn build_reviews(
    payload: CritiqueBrainzReviewsPayload,
    default_limit: usize,
    default_offset: usize,
) -> ReviewsResponse {
    let count = payload.count.unwrap_or(0);
    let limit = payload.limit.unwrap_or(default_limit);
    let offset = payload.offset.unwrap_or(default_offset);
    let average_rating = payload.average_rating.and_then(|avg| {
        if avg.count == 0 {
            return None;
        }
        let raw_rating = avg.rating?;
        let rating = if raw_rating > 5.0 && raw_rating <= 100.0 {
            raw_rating / 20.0
        } else {
            raw_rating
        };
        Some(AverageRating {
            rating,
            count: avg.count,
        })
    });

    let reviews = payload
        .reviews
        .into_iter()
        .filter_map(|item| {
            let id = item.id?;
            let text = item.text.and_then(non_empty_owned)?;
            let author = item
                .user
                .and_then(|u| u.display_name)
                .and_then(non_empty_owned)
                .unwrap_or_else(|| "Anonymous".into());
            let rating = item.rating.and_then(normalize_star_rating);
            let published_on = item
                .published_on
                .or(item.created)
                .and_then(|raw| non_empty_owned(raw).map(|s| format_review_date(&s)));
            let source = item.source.and_then(non_empty_owned);
            let source_url = item.source_url.and_then(non_empty_owned);
            let (positive_votes, negative_votes) = extract_review_votes(
                item.votes.map(|v| (v.positive, v.negative)),
                item.votes_positive_count,
                item.votes_negative_count,
            );

            Some(ReviewItem {
                id,
                author,
                rating,
                published_on,
                text,
                source,
                source_url,
                positive_votes,
                negative_votes,
            })
        })
        .collect();

    ReviewsResponse {
        count,
        limit,
        offset,
        average_rating,
        reviews,
    }
}

pub(crate) fn format_review_date(raw: &str) -> String {
    let trimmed = raw.trim();
    let after_weekday = trimmed.split_once(", ").map_or(trimmed, |(_, rest)| rest);
    let mut parts = after_weekday.split_whitespace();
    if let (Some(day), Some(month), Some(year)) = (parts.next(), parts.next(), parts.next())
        && year.len() == 4
        && year.bytes().all(|b| b.is_ascii_digit())
        && day.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("{day} {month} {year}");
    }
    if let Some(prefix) = trimmed.get(..10) {
        let bytes = prefix.as_bytes();
        if bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes[0..4].iter().all(u8::is_ascii_digit)
            && bytes[5..7].iter().all(u8::is_ascii_digit)
            && bytes[8..10].iter().all(u8::is_ascii_digit)
        {
            return prefix.to_owned();
        }
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rg(
        id: &str,
        title: &str,
        primary: Option<&str>,
        secondary: &[&str],
        date: Option<&str>,
    ) -> ReleaseGroup {
        serde_json::from_value(json!({
            "id": id,
            "title": title,
            "primary-type": primary,
            "secondary-types": secondary,
            "first-release-date": date,
        }))
        .unwrap()
    }

    fn ids(items: &[ReleaseGroupItem]) -> Vec<&str> {
        items.iter().map(|item| item.id.as_str()).collect()
    }

    #[test]
    fn discography_sections_and_newest_first_order() {
        let rgs = vec![
            rg("3", "Old", Some("Album"), &[], Some("1999")),
            rg("2", "New", Some("Album"), &[], Some("2010")),
            rg("1", "Undated", Some("Album"), &[], None),
            rg("4", "Live", Some("Album"), &["Live"], Some("2005")),
            rg("5", "DJ", Some("Album"), &["DJ-mix"], Some("2006")),
            rg("6", "Comp", Some("Album"), &["Compilation"], Some("2003")),
            rg(
                "7",
                "Soundtrack",
                Some("Other"),
                &["Soundtrack"],
                Some("2004"),
            ),
            rg("8", "Remix", Some("Single"), &["Remix"], Some("2002")),
            rg("9", "S", Some("Single"), &[], Some("2001")),
            rg("10", "E", Some("EP"), &[], Some("2000")),
            rg("11", "O", Some("Other"), &[], None),
        ];

        let d = group_discography(rgs);
        assert_eq!(ids(&d.albums), vec!["2", "3", "1"]);
        assert_eq!(ids(&d.eps), vec!["10"]);
        assert_eq!(ids(&d.singles), vec!["9"]);
        assert_eq!(ids(&d.live), vec!["4"]);
        assert_eq!(ids(&d.compilations), vec!["6"]);
        assert_eq!(ids(&d.soundtracks), vec!["7"]);
        assert_eq!(ids(&d.remixes), vec!["8"]);
        assert_eq!(ids(&d.other), vec!["5", "11"]);
    }

    #[test]
    fn cover_art_urls_are_deterministic() {
        let d = group_discography(vec![rg("abc", "T", Some("Album"), &[], None)]);
        assert_eq!(
            d.albums[0].cover_art_url,
            "https://coverartarchive.org/release-group/abc/front-250"
        );
    }

    #[test]
    fn artist_reads_life_span_genres_and_band_relations() {
        use musicbrainz_rs::entity::{
            date_string::DateString,
            genre::Genre,
            lifespan::LifeSpan as MbLifeSpan,
            relations::{Relation, RelationContent},
        };

        let target = |id: &str, name: &str| Artist {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        let relation = |target: Artist,
                        kind: &str,
                        direction: &str,
                        begin: Option<&str>,
                        end: Option<&str>| Relation {
            end: end.map(DateString::from),
            attributes: None,
            content: RelationContent::Artist(Box::new(target)),
            attribute_values: None,
            attribute_ids: None,
            target_type: Some("artist".into()),
            target_credit: None,
            source_credit: None,
            ended: Some(false),
            type_id: String::new(),
            begin: begin.map(DateString::from),
            direction: direction.into(),
            relation_type: kind.into(),
            ordering_key: None,
        };
        let mut artist = Artist {
            id: "person".into(),
            name: "Penny McCleery".into(),
            country: Some("GB".into()),
            life_span: Some(MbLifeSpan {
                begin: Some(DateString::from("1970")),
                end: None,
                ended: Some(false),
            }),
            genres: Some(vec![Genre {
                id: None,
                count: None,
                name: "electronic".into(),
                disambiguation: None,
            }]),
            ..Default::default()
        };
        artist.relations = Some(vec![
            relation(target("b", "Zed"), "member of band", "forward", None, None),
            relation(
                target("a", "Alpha"),
                "member of band",
                "forward",
                None,
                None,
            ),
            relation(
                target("a", "Alpha"),
                "member of band",
                "forward",
                None,
                None,
            ),
            relation(
                target("c", "Members"),
                "member of band",
                "backward",
                Some("1998"),
                Some("2002"),
            ),
            relation(
                target("e", "Current"),
                "member of band",
                "backward",
                Some("2010"),
                None,
            ),
            relation(target("d", "Founded"), "founded", "forward", None, None),
        ]);
        let a = build_artist(artist, Vec::new(), 0);
        assert_eq!(a.life_span.unwrap().begin.as_deref(), Some("1970"));
        assert_eq!(a.genres, ["electronic"]);
        assert_eq!(
            a.related_artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Zed"]
        );
        assert_eq!(
            a.former_members
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>(),
            ["Members"]
        );
        assert_eq!(a.former_members[0].begin.as_deref(), Some("1998"));
        assert_eq!(a.former_members[0].end.as_deref(), Some("2002"));
        assert_eq!(
            a.members
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>(),
            ["Current"]
        );
    }

    fn release(id: &str, status: &str, date: Option<&str>, format: Option<&str>) -> Release {
        serde_json::from_value(json!({
            "id": id,
            "title": id,
            "status": status,
            "date": date,
            "media": [{ "id": "medium", "format": format, "track-count": 0 }],
        }))
        .unwrap()
    }

    #[test]
    fn master_prefers_official_over_promotion() {
        let eds = vec![
            release("promo", "Promotion", Some("2001-02-26"), Some("CD")),
            release("official", "Official", Some("2001-03-05"), Some("CD")),
        ];
        assert_eq!(
            pick_master(&eds, Some("2001-02-26")).as_deref(),
            Some("official")
        );
    }

    #[test]
    fn master_prefers_date_match_over_format() {
        let eds = vec![
            release("cd", "Official", Some("2001-03-05"), Some("CD")),
            release("tape", "Official", Some("2001-02-26"), Some("Cassette")),
        ];
        assert_eq!(
            pick_master(&eds, Some("2001-02-26")).as_deref(),
            Some("tape")
        );
    }

    #[test]
    fn master_prefers_cd_on_date_tie() {
        let eds = vec![
            release("tape", "Official", Some("2001-02-26"), Some("Cassette")),
            release("cd", "Official", Some("2001-02-26"), Some("CD")),
        ];
        assert_eq!(pick_master(&eds, Some("2001-02-26")).as_deref(), Some("cd"));
    }

    #[test]
    fn master_of_no_editions_is_none() {
        assert_eq!(pick_master(&[], Some("2001-02-26")), None);
    }

    #[test]
    fn recording_hit_carries_release_navigation_ids() {
        let v: Recording = serde_json::from_value(json!({
            "id": "r1",
            "title": "One More Time",
            "length": 320000,
            "artist-credit": [{
                "name": "Daft Punk",
                "joinphrase": "",
                "artist": { "id": "a1", "name": "Daft Punk" }
            }],
            "releases": [{
                "id": "rel1",
                "title": "Discovery",
                "release-group": { "id": "rg1" }
            }]
        }))
        .unwrap();
        let hit = recording_hit(v);
        assert_eq!(hit.artist_credit, "Daft Punk");
        assert_eq!(hit.release_id.as_deref(), Some("rel1"));
        assert_eq!(hit.release_group_id.as_deref(), Some("rg1"));
        assert_eq!(hit.release_title.as_deref(), Some("Discovery"));
        assert_eq!(
            hit.cover_art_url.as_deref(),
            Some("https://coverartarchive.org/release/rel1/front-250")
        );
    }

    #[test]
    fn recording_hit_without_releases_still_builds() {
        let v: Recording =
            serde_json::from_value(json!({ "id": "r1", "title": "T", "artist-credit": [] }))
                .unwrap();
        let hit = recording_hit(v);
        assert!(hit.release_id.is_none());
        assert!(hit.release_group_id.is_none());
        assert!(hit.cover_art_url.is_none());
    }

    #[test]
    fn critiquebrainz_reviews_parse_average_rating_and_review_fields() {
        let payload = json!({
            "count": 2,
            "limit": 10,
            "offset": 0,
            "average_rating": {
                "rating": 4.5,
                "count": 2
            },
            "reviews": [
                {
                    "id": "rev-1",
                    "created": "Tue, 10 Aug 2010 00:00:00 GMT",
                    "rating": 5,
                    "source": "BBC",
                    "source_url": "http://www.bbc.co.uk/music/reviews/vh54",
                    "text": "Landmark electronic album.",
                    "user": {
                        "display_name": "Jenny Nelson"
                    },
                    "votes": {
                        "positive": 4,
                        "negative": 1
                    }
                },
                {
                    "id": "rev-2",
                    "published_on": "2020-05-01T12:00:00Z",
                    "rating": 80,
                    "text": "Still holds up decades later.",
                    "user": {},
                    "votes_positive_count": 2,
                    "votes_negative_count": 0
                }
            ]
        });

        let response = build_reviews(serde_json::from_value(payload).unwrap(), 10, 0);
        assert_eq!(response.count, 2);
        assert_eq!(response.limit, 10);
        assert_eq!(response.offset, 0);
        assert_eq!(
            response.average_rating,
            Some(AverageRating {
                rating: 4.5,
                count: 2
            })
        );
        assert_eq!(response.reviews.len(), 2);
        assert_eq!(response.reviews[0].author, "Jenny Nelson");
        assert_eq!(response.reviews[0].rating, Some(5));
        assert_eq!(
            response.reviews[0].published_on.as_deref(),
            Some("10 Aug 2010")
        );
        assert_eq!(response.reviews[0].source.as_deref(), Some("BBC"));
        assert_eq!(response.reviews[0].positive_votes, 4);
        assert_eq!(response.reviews[0].negative_votes, 1);

        assert_eq!(response.reviews[1].author, "Anonymous");
        assert_eq!(response.reviews[1].rating, Some(4));
        assert_eq!(
            response.reviews[1].published_on.as_deref(),
            Some("2020-05-01")
        );
        assert_eq!(response.reviews[1].positive_votes, 2);
    }

    #[test]
    fn build_reviews_treats_zero_count_average_rating_as_none() {
        let payload = serde_json::json!({
            "count": 0,
            "limit": 10,
            "offset": 0,
            "average_rating": { "rating": 0.0, "count": 0 },
            "reviews": []
        });

        let response = build_reviews(serde_json::from_value(payload).unwrap(), 10, 0);
        assert_eq!(response.average_rating, None);
    }

    #[test]
    fn normalize_aliases_dedupes_trims_and_excludes_primary_name() {
        let cleaned = normalize_aliases(
            "Radiohead",
            [
                "  ",
                "radiohead",
                " On a Friday ",
                "レディオヘッド",
                "on a friday",
                "RADIOHEAD",
            ],
        );
        assert_eq!(cleaned, vec!["On a Friday", "レディオヘッド"]);
    }

    #[test]
    fn rejoining_band_member_only_appears_in_current_members() {
        use musicbrainz_rs::entity::{
            date_string::DateString,
            relations::{Relation, RelationContent},
        };

        let make_rel = |ended: bool, begin: &str, end: Option<&str>| Relation {
            end: end.map(DateString::from),
            attributes: None,
            content: RelationContent::Artist(Box::new(Artist {
                id: "m1".into(),
                name: "Returning Member".into(),
                ..Default::default()
            })),
            attribute_values: None,
            attribute_ids: None,
            target_type: Some("artist".into()),
            target_credit: None,
            source_credit: None,
            ended: Some(ended),
            type_id: String::new(),
            begin: Some(DateString::from(begin)),
            direction: "backward".into(),
            relation_type: "member of band".into(),
            ordering_key: None,
        };

        // Active stint returned BEFORE earlier ended stint.
        let artist = Artist {
            id: "band-1".into(),
            name: "The Band".into(),
            relations: Some(vec![
                make_rel(false, "2020", None),
                make_rel(true, "2001", Some("2005")),
            ]),
            ..Default::default()
        };

        let built = build_artist(artist, Vec::new(), 0);
        assert_eq!(built.members.len(), 1);
        assert_eq!(built.members[0].id, "m1");
        assert!(built.former_members.is_empty());
    }

    #[test]
    fn format_review_date_handles_multibyte_utf8_without_panicking() {
        assert_eq!(format_review_date("2024-01-0é"), "2024-01-0é");
        assert_eq!(format_review_date("2024-01-05T12:00:00Z"), "2024-01-05");
    }

    #[test]
    fn merge_discography_dedups_and_resorts_sections() {
        let mut disco = group_discography(vec![rg("1", "Debut", Some("Album"), &[], Some("2001"))]);
        let added = merge_discography(
            &mut disco,
            vec![
                release_group_item(rg("1", "Debut", Some("Album"), &[], Some("2001"))),
                release_group_item(rg("2", "Follow-up", Some("Album"), &[], Some("2010"))),
                release_group_item(rg("3", "New Single", Some("Single"), &[], Some("2012"))),
            ],
        );
        assert_eq!(added, 2);
        assert_eq!(ids(&disco.albums), vec!["2", "1"]);
        assert_eq!(ids(&disco.singles), vec!["3"]);
    }
}
