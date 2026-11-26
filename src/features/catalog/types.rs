//! Request and response types shared by the search compiler, the provider and
//! the pages.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    All,
    Artist,
    Release,
    Recording,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct DateFilter {
    pub exact: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct Filters {
    pub artist: Option<String>,
    pub release: Option<String>,
    pub recording: Option<String>,
    #[serde(rename = "type")]
    pub r#type: Option<String>,
    pub status: Option<String>,
    pub country: Option<String>,
    pub date: Option<DateFilter>,
    pub label: Option<String>,
    pub isrc: Option<String>,
    pub barcode: Option<String>,
    pub tag: Option<String>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.artist.is_none()
            && self.release.is_none()
            && self.recording.is_none()
            && self.r#type.is_none()
            && self.status.is_none()
            && self.country.is_none()
            && self.date.is_none()
            && self.label.is_none()
            && self.isrc.is_none()
            && self.barcode.is_none()
            && self.tag.is_none()
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SearchRequest {
    pub query: Option<String>,
    pub target: Option<Target>,
    pub filters: Option<Filters>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelatedArtist {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistMember {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub begin: Option<String>,
    pub end: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LifeSpan {
    pub begin: Option<String>,
    pub end: Option<String>,
    pub ended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseGroupItem {
    pub id: String,
    pub title: String,
    pub primary_type: Option<String>,
    pub secondary_types: Vec<String>,
    pub first_release_date: Option<String>,
    pub cover_art_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Discography {
    pub albums: Vec<ReleaseGroupItem>,
    pub eps: Vec<ReleaseGroupItem>,
    pub singles: Vec<ReleaseGroupItem>,
    pub live: Vec<ReleaseGroupItem>,
    pub compilations: Vec<ReleaseGroupItem>,
    pub soundtracks: Vec<ReleaseGroupItem>,
    pub remixes: Vec<ReleaseGroupItem>,
    pub other: Vec<ReleaseGroupItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistResponse {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub disambiguation: Option<String>,
    pub artist_type: Option<String>,
    pub country: Option<String>,
    pub area: Option<String>,
    pub life_span: Option<LifeSpan>,
    pub genres: Vec<String>,
    #[serde(default)]
    pub related_artists: Vec<RelatedArtist>,
    #[serde(default)]
    pub similar_artists: Vec<RelatedArtist>,
    #[serde(default)]
    pub members: Vec<ArtistMember>,
    #[serde(default)]
    pub former_members: Vec<ArtistMember>,
    pub discography: Discography,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub recording_id: String,
    pub position: Option<u64>,
    pub number: Option<String>,
    pub title: String,
    pub length: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Disc {
    pub position: Option<u64>,
    pub title: Option<String>,
    pub format: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseDetails {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub date: Option<String>,
    pub country: Option<String>,
    pub barcode: Option<String>,
    pub labels: Vec<String>,
    pub artist_credit: String,
    #[serde(default)]
    pub artists: Vec<ArtistCredit>,
    pub discs: Vec<Disc>,
    pub cover_art_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistCredit {
    pub id: String,
    pub name: String,
    pub joinphrase: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseGroupSummary {
    pub id: String,
    pub title: String,
    pub primary_type: Option<String>,
    pub secondary_types: Vec<String>,
    pub first_release_date: Option<String>,
    pub cover_art_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Edition {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub date: Option<String>,
    pub country: Option<String>,
    pub format: Option<String>,
    pub is_master: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseResponse {
    pub release: ReleaseDetails,
    pub release_group: ReleaseGroupSummary,
    pub editions: Vec<Edition>,
    #[serde(default)]
    pub editions_total: usize,
    pub master_release_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditionsPage {
    pub editions: Vec<Edition>,
    pub total: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub enum ReviewSort {
    #[default]
    #[serde(rename = "popularity")]
    Popularity,
    #[serde(rename = "published_on")]
    PublishedOn,
}

impl ReviewSort {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Popularity => "popularity",
            Self::PublishedOn => "published_on",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AverageRating {
    pub rating: f64,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewItem {
    pub id: String,
    pub author: String,
    pub rating: Option<u8>,
    pub published_on: Option<String>,
    pub text: String,
    pub source: Option<String>,
    pub source_url: Option<String>,
    pub positive_votes: u64,
    pub negative_votes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReviewsResponse {
    pub count: usize,
    pub limit: usize,
    pub offset: usize,
    pub average_rating: Option<AverageRating>,
    pub reviews: Vec<ReviewItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReleaseGroupReviewSummary {
    pub count: usize,
    pub average_rating: Option<AverageRating>,
}

impl From<&ReviewsResponse> for ReleaseGroupReviewSummary {
    fn from(response: &ReviewsResponse) -> Self {
        Self {
            count: response.count,
            average_rating: response.average_rating.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistHit {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub disambiguation: Option<String>,
    pub country: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseGroupHit {
    pub id: String,
    #[serde(default)]
    pub release_group_id: Option<String>,
    pub title: String,
    pub artist_credit: String,
    pub primary_type: Option<String>,
    pub first_release_date: Option<String>,
    pub cover_art_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordingHit {
    pub id: String,
    pub title: String,
    pub artist_credit: String,
    pub length: Option<u64>,
    pub release_id: Option<String>,
    pub release_group_id: Option<String>,
    pub release_title: Option<String>,
    #[serde(default)]
    pub cover_art_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchResponse {
    pub artists: Vec<ArtistHit>,
    pub releases: Vec<ReleaseGroupHit>,
    pub recordings: Vec<RecordingHit>,
}
