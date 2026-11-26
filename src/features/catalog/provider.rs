use musicbrainz_rs::{
    MusicBrainzClient,
    entity::{artist::Artist, recording::Recording, release::Release, release_group::ReleaseGroup},
    prelude::{Browse, Fetch, Search},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use toasty::Db;

use super::{
    cache,
    lucene::{self, Index},
    transform,
    types::*,
};

const USER_AGENT: &str = "SuperBrainz/0.1.0 (native app)";
const TTL_ARTIST: i64 = 86_400;
const TTL_RELEASE: i64 = 86_400;
const TTL_REVIEWS: i64 = 86_400;
const TTL_SEARCH: i64 = 3_600;
const TTL_SIMILAR_ARTISTS: i64 = 604_800;
const EDITIONS_PAGE_SIZE: u8 = 100;
const CRITIQUEBRAINZ_REVIEWS_URL: &str = "https://critiquebrainz.org/ws/1/review/";
const SIMILAR_ARTISTS_ALGORITHM: &str =
    "session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30";

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("not found")]
    NotFound,
    #[error("rate limited by upstream")]
    RateLimited,
    #[error("invalid search query: {0}")]
    InvalidQuery(String),
    #[error("upstream or cache error: {0}")]
    Upstream(#[from] anyhow::Error),
}

impl From<toasty::Error> for ProviderError {
    fn from(error: toasty::Error) -> Self {
        Self::Upstream(error.into())
    }
}

fn is_mbid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, &byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => matches!(byte, b'1'..=b'5'),
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b' | b'A' | b'B'),
            _ => byte.is_ascii_hexdigit(),
        })
}

fn api_error(error: musicbrainz_rs::ApiEndpointError) -> ProviderError {
    if error
        .as_musicbrainz_error()
        .is_some_and(|error| error.is_not_found())
    {
        ProviderError::NotFound
    } else if std::iter::successors(Some(&error as &dyn std::error::Error), |error| {
        error.source()
    })
    .any(|error| {
        error
            .downcast_ref::<ureq::Error>()
            .is_some_and(|error| matches!(error, ureq::Error::StatusCode(429 | 503)))
    }) {
        ProviderError::RateLimited
    } else {
        ProviderError::Upstream(error.into())
    }
}

#[derive(Debug, Deserialize)]
struct SimilarArtistItem {
    artist_mbid: String,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ArtistCatalogData {
    artist: Artist,
    release_groups: Vec<ReleaseGroup>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReleaseEditionsPageData {
    releases: Vec<Release>,
    total: usize,
}

pub struct MusicBrainzProvider {
    client: MusicBrainzClient,
    http: ureq::Agent,
}

impl MusicBrainzProvider {
    pub fn new() -> Self {
        let http = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            client: MusicBrainzClient::new(USER_AGENT),
            http,
        }
    }

    async fn search_entities<T>(
        &self,
        query: String,
        limit: u8,
        offset: u16,
    ) -> Result<Vec<T>, ProviderError>
    where
        T: Search
            + musicbrainz_rs::entity::search::Searchable
            + musicbrainz_rs::APIPath
            + Clone
            + DeserializeOwned
            + Sync,
    {
        let mut request = T::search(query);
        request.limit(limit).offset(offset);
        request
            .execute_with_client_async(&self.client)
            .await
            .map(|response| response.entities)
            .map_err(api_error)
    }

    async fn fetch_artist(&self, id: &str) -> Result<ArtistCatalogData, ProviderError> {
        let mut query = Artist::fetch();
        query
            .id(id)
            .with_aliases()
            .with_genres()
            .with_artist_relations();
        let artist = query
            .execute_with_client_async(&self.client)
            .await
            .map_err(api_error)?;

        let mut rgs = Vec::new();
        let mut offset = 0_u16;
        loop {
            let mut query = ReleaseGroup::browse();
            query.by_artist(id).limit(100).offset(offset);
            let page = query
                .execute_with_client_async(&self.client)
                .await
                .map_err(api_error)?;
            let count = page.entities.len();
            let total = page.count.max(0) as usize;
            rgs.extend(page.entities);
            if count < 100 || rgs.len() >= total || offset > u16::MAX - 100 {
                break;
            }
            offset += 100;
        }
        Ok(ArtistCatalogData {
            artist,
            release_groups: rgs,
        })
    }

    async fn cached_release_entity(&self, db: &mut Db, id: &str) -> Result<Release, ProviderError> {
        cache::cached(db, &format!("release-entity:{id}"), TTL_RELEASE, || async {
            let mut query = Release::fetch();
            query
                .id(id)
                .with_recordings()
                .with_labels()
                .with_artist_credits()
                .with_release_groups();
            query
                .execute_with_client_async(&self.client)
                .await
                .map_err(api_error)
        })
        .await
    }

    async fn cached_release_group_entity(
        &self,
        db: &mut Db,
        id: &str,
    ) -> Result<ReleaseGroup, ProviderError> {
        cache::cached(db, &format!("rg-entity:{id}"), TTL_RELEASE, || async {
            let mut query = ReleaseGroup::fetch();
            query.id(id);
            query
                .execute_with_client_async(&self.client)
                .await
                .map_err(api_error)
        })
        .await
    }

    async fn cached_release_group_editions_page(
        &self,
        db: &mut Db,
        group_id: &str,
        offset: u16,
    ) -> Result<ReleaseEditionsPageData, ProviderError> {
        cache::cached(
            db,
            &format!("rg-editions:{group_id}:{EDITIONS_PAGE_SIZE}:{offset}"),
            TTL_RELEASE,
            || async {
                let mut query = Release::browse();
                query
                    .by_release_group(group_id)
                    .with_medias()
                    .limit(EDITIONS_PAGE_SIZE)
                    .offset(offset);
                let page = query
                    .execute_with_client_async(&self.client)
                    .await
                    .map_err(api_error)?;
                let total = page.count.max(0) as usize;
                Ok(ReleaseEditionsPageData {
                    releases: page.entities,
                    total,
                })
            },
        )
        .await
    }

    async fn fetch_search(
        &self,
        db: &mut Db,
        request: &SearchRequest,
    ) -> Result<SearchResponse, ProviderError> {
        let target = request.target.unwrap_or_default();
        let limit = request.limit.unwrap_or(20).clamp(1, 20) as u8;
        let offset = u16::try_from(request.offset.unwrap_or_default())
            .map_err(|_| ProviderError::InvalidQuery("offset exceeds 65535".into()))?;
        let indexes: &[Index] = match target {
            Target::All => &[Index::Artist, Index::ReleaseGroup, Index::Recording],
            Target::Artist => &[Index::Artist],
            Target::Release => &[Index::ReleaseGroup],
            Target::Recording => &[Index::Recording],
        };
        let queries = indexes
            .iter()
            .map(|&index| {
                lucene::compile(index, request)
                    .map(|query| (index, query))
                    .map_err(ProviderError::InvalidQuery)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut cache_key = format!("search:{target:?}:{limit}:{offset}:");
        for (index, (_, query)) in queries.iter().enumerate() {
            if index > 0 {
                cache_key.push('|');
            }
            cache_key.push_str(query);
        }

        cache::cached(db, &cache_key, TTL_SEARCH, || async {
            let mut result = SearchResponse::default();
            for (index, query) in queries {
                match index {
                    Index::Artist => {
                        result.artists = self
                            .search_entities::<Artist>(query, limit, offset)
                            .await?
                            .into_iter()
                            .map(transform::artist_hit)
                            .collect()
                    }
                    Index::ReleaseGroup => {
                        result.releases = self
                            .search_entities::<ReleaseGroup>(query, limit, offset)
                            .await?
                            .into_iter()
                            .map(transform::release_group_hit)
                            .collect()
                    }
                    Index::Recording => {
                        result.recordings = self
                            .search_entities::<Recording>(query, limit, offset)
                            .await?
                            .into_iter()
                            .map(transform::recording_hit)
                            .collect()
                    }
                    Index::Release => unreachable!(),
                }
            }
            Ok(result)
        })
        .await
    }

    fn get_json_optional<T: DeserializeOwned>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        allow_not_found: bool,
    ) -> Result<Option<T>, ProviderError> {
        let mut response = self
            .http
            .get(url)
            .query_pairs(query.iter().copied())
            .call()
            .map_err(|error| ProviderError::Upstream(error.into()))?;
        let status = response.status();
        if allow_not_found && status == ureq::http::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == ureq::http::StatusCode::TOO_MANY_REQUESTS
            || status == ureq::http::StatusCode::SERVICE_UNAVAILABLE
        {
            return Err(ProviderError::RateLimited);
        }
        if !status.is_success() {
            return Err(ProviderError::Upstream(anyhow::anyhow!(
                "HTTP status {status} for {url}"
            )));
        }
        let value = response
            .body_mut()
            .read_json::<T>()
            .map_err(|error| ProviderError::Upstream(error.into()))?;
        Ok(Some(value))
    }

    async fn similar_artists(&self, id: &str) -> Result<Vec<RelatedArtist>, ProviderError> {
        let Some(items) = self.get_json_optional::<Vec<SimilarArtistItem>>(
            "https://labs.api.listenbrainz.org/similar-artists/json",
            &[
                ("artist_mbids", id),
                ("algorithm", SIMILAR_ARTISTS_ALGORITHM),
            ],
            false,
        )?
        else {
            return Ok(Vec::new());
        };
        Ok(items
            .into_iter()
            .take(8)
            .map(|item| RelatedArtist {
                id: item.artist_mbid,
                name: item.name,
            })
            .collect())
    }

    async fn fetch_release_reviews(
        &self,
        release_group_id: &str,
        sort: ReviewSort,
        limit: usize,
        offset: usize,
    ) -> Result<ReviewsResponse, ProviderError> {
        let limit_str = limit.to_string();
        let offset_str = offset.to_string();
        let Some(payload) = self.get_json_optional::<transform::CritiqueBrainzReviewsPayload>(
            CRITIQUEBRAINZ_REVIEWS_URL,
            &[
                ("entity_id", release_group_id),
                ("entity_type", "release_group"),
                ("review_type", "review"),
                ("sort", sort.as_api_str()),
                ("limit", limit_str.as_str()),
                ("offset", offset_str.as_str()),
            ],
            true,
        )?
        else {
            return Ok(ReviewsResponse {
                count: 0,
                limit,
                offset,
                average_rating: None,
                reviews: Vec::new(),
            });
        };
        Ok(transform::build_reviews(payload, limit, offset))
    }

    pub async fn artist(&self, db: &mut Db, id: &str) -> Result<ArtistResponse, ProviderError> {
        if !is_mbid(id) {
            return Err(ProviderError::NotFound);
        }
        let data = cache::cached(db, &format!("artist:{id}"), TTL_ARTIST, || {
            self.fetch_artist(id)
        })
        .await?;
        let mut artist = transform::build_artist(data.artist, data.release_groups);
        artist.similar_artists = cache::cached(
            db,
            &format!("listenbrainz-similar-artists:{id}"),
            TTL_SIMILAR_ARTISTS,
            || self.similar_artists(id),
        )
        .await
        .unwrap_or_default();
        Ok(artist)
    }

    pub async fn release(&self, db: &mut Db, id: &str) -> Result<ReleaseResponse, ProviderError> {
        if !is_mbid(id) {
            return Err(ProviderError::NotFound);
        }
        let release = self.cached_release_entity(db, id).await?;
        let group_id = release
            .release_group
            .as_ref()
            .map(|group| group.id.clone())
            .ok_or(ProviderError::NotFound)?;
        let group = self.cached_release_group_entity(db, &group_id).await?;
        let editions_page = self
            .cached_release_group_editions_page(db, &group_id, 0)
            .await?;
        let master_id = transform::pick_master(
            &editions_page.releases,
            group.first_release_date.as_ref().map(|d| d.0.as_str()),
        )
        .unwrap_or_else(|| release.id.clone());
        Ok(transform::build_release(
            group,
            editions_page.releases,
            editions_page.total,
            release,
            master_id,
        ))
    }

    pub async fn release_group(
        &self,
        db: &mut Db,
        id: &str,
    ) -> Result<ReleaseResponse, ProviderError> {
        if !is_mbid(id) {
            return Err(ProviderError::NotFound);
        }
        let group = self.cached_release_group_entity(db, id).await?;
        let editions_page = self.cached_release_group_editions_page(db, id, 0).await?;
        let release_id =
            transform::pick_first_release(&editions_page.releases).ok_or(ProviderError::NotFound)?;
        let release = self.cached_release_entity(db, &release_id).await?;
        let master_id = transform::pick_master(
            &editions_page.releases,
            group.first_release_date.as_ref().map(|d| d.0.as_str()),
        )
        .ok_or(ProviderError::NotFound)?;
        Ok(transform::build_release(
            group,
            editions_page.releases,
            editions_page.total,
            release,
            master_id,
        ))
    }

    pub async fn release_editions(
        &self,
        db: &mut Db,
        release_group_id: &str,
        master_release_id: &str,
        offset: usize,
    ) -> Result<EditionsPage, ProviderError> {
        if !is_mbid(release_group_id) {
            return Err(ProviderError::NotFound);
        }
        let offset_u16 = u16::try_from(offset)
            .map_err(|_| ProviderError::InvalidQuery("offset exceeds 65535".into()))?;
        let page = self
            .cached_release_group_editions_page(db, release_group_id, offset_u16)
            .await?;
        Ok(transform::build_editions_page(
            page.releases,
            page.total,
            offset,
            master_release_id,
        ))
    }

    pub async fn release_reviews(
        &self,
        db: &mut Db,
        release_group_id: &str,
        sort: ReviewSort,
        limit: usize,
        offset: usize,
    ) -> Result<ReviewsResponse, ProviderError> {
        if !is_mbid(release_group_id) {
            return Err(ProviderError::NotFound);
        }
        let limit = limit.clamp(1, 50);
        let key = format!(
            "critiquebrainz-reviews:{release_group_id}:{}:{limit}:{offset}",
            sort.as_api_str()
        );
        if let Some(cached) = cache::get_fresh::<ReviewsResponse>(db, &key, TTL_REVIEWS).await? {
            return Ok(cached);
        }
        // If a fresh summary already proved there are zero written reviews, skip the API call.
        let summary_key = format!("critiquebrainz-review-summary:{release_group_id}");
        if let Some(summary) =
            cache::get_fresh::<ReleaseGroupReviewSummary>(db, &summary_key, TTL_REVIEWS).await?
            && summary.count == 0
        {
            return Ok(ReviewsResponse {
                count: 0,
                limit,
                offset,
                average_rating: summary.average_rating,
                reviews: Vec::new(),
            });
        }
        cache::cached(db, &key, TTL_REVIEWS, || {
            self.fetch_release_reviews(release_group_id, sort, limit, offset)
        })
        .await
    }

    pub async fn release_review_summary(
        &self,
        db: &mut Db,
        release_group_id: &str,
    ) -> Result<ReleaseGroupReviewSummary, ProviderError> {
        if !is_mbid(release_group_id) {
            return Err(ProviderError::NotFound);
        }
        let mut full_first_page = None;
        let summary = self
            .release_review_summary_with(db, release_group_id, || async {
                let response = self
                    .fetch_release_reviews(release_group_id, ReviewSort::Popularity, 1, 0)
                    .await?;
                let summary = ReleaseGroupReviewSummary::from(&response);
                if response.count <= 1 {
                    full_first_page = Some(response);
                }
                Ok(summary)
            })
            .await?;
        if let Some(response) = full_first_page {
            let page_key = format!("critiquebrainz-reviews:{release_group_id}:popularity:10:0");
            let _ = cache::put(db, &page_key, &response).await;
        }
        Ok(summary)
    }

    async fn release_review_summary_with<F, Fut>(
        &self,
        db: &mut Db,
        release_group_id: &str,
        fetch: F,
    ) -> Result<ReleaseGroupReviewSummary, ProviderError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<ReleaseGroupReviewSummary, ProviderError>>,
    {
        for sort in [ReviewSort::Popularity, ReviewSort::PublishedOn] {
            let page_key = format!(
                "critiquebrainz-reviews:{release_group_id}:{}:10:0",
                sort.as_api_str()
            );
            if let Some(cached_reviews) =
                cache::get_fresh::<ReviewsResponse>(db, &page_key, TTL_REVIEWS).await?
            {
                return Ok(ReleaseGroupReviewSummary::from(&cached_reviews));
            }
        }

        let summary_key = format!("critiquebrainz-review-summary:{release_group_id}");
        cache::cached(db, &summary_key, TTL_REVIEWS, fetch).await
    }

    pub async fn search(
        &self,
        db: &mut Db,
        request: &SearchRequest,
    ) -> Result<SearchResponse, ProviderError> {
        self.fetch_search(db, request).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{MusicBrainzProvider, ProviderError, is_mbid};
    use crate::features::catalog::{
        cache::{CacheEntry, memory_db},
        types::{AverageRating, ReleaseGroupReviewSummary, ReviewsResponse},
    };

    #[test]
    fn validates_musicbrainz_ids_before_using_them_in_paths() {
        assert!(is_mbid("e77ff388-4caf-4406-b077-1ec22ddfa650"));
        assert!(is_mbid("3f776e51-f094-376f-aa8a-0cf0bd062b4e"));
        assert!(!is_mbid("00000000-0000-0000-0000-000000000000"));
        assert!(!is_mbid("../../release/x?inc=recordings"));
    }

    #[tokio::test]
    async fn release_review_summary_reuses_fresh_release_page_cache_before_fetching() {
        let mut db = memory_db().await;
        let provider = MusicBrainzProvider::new();
        let rg_id = "b1392450-e666-3926-a536-22c65f834433";
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);

        let cached_reviews = ReviewsResponse {
            count: 12,
            limit: 10,
            offset: 0,
            average_rating: Some(AverageRating {
                rating: 4.5,
                count: 10,
            }),
            reviews: vec![],
        };
        CacheEntry::upsert_by_key(format!("critiquebrainz-reviews:{rg_id}:popularity:10:0"))
            .payload(serde_json::to_string(&cached_reviews).unwrap())
            .fetched_at(now)
            .exec(&mut db)
            .await
            .unwrap();

        let summary = provider
            .release_review_summary_with(&mut db, rg_id, || async {
                Err(ProviderError::Upstream(anyhow::anyhow!(
                    "should not fetch when release page cache is fresh"
                )))
            })
            .await
            .unwrap();

        assert_eq!(
            summary,
            ReleaseGroupReviewSummary {
                count: 12,
                average_rating: Some(AverageRating {
                    rating: 4.5,
                    count: 10,
                }),
            }
        );
    }

    #[tokio::test]
    async fn release_review_summary_rejects_invalid_mbid() {
        let mut db = memory_db().await;
        let provider = MusicBrainzProvider::new();
        let err = provider
            .release_review_summary(&mut db, "not-an-mbid")
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::NotFound));
    }

    #[tokio::test]
    async fn release_reviews_short_circuits_when_fresh_summary_has_zero_reviews() {
        let mut db = memory_db().await;
        let provider = MusicBrainzProvider::new();
        let rg_id = "b1392450-e666-3926-a536-22c65f834433";
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);

        let summary = ReleaseGroupReviewSummary {
            count: 0,
            average_rating: Some(AverageRating {
                rating: 4.0,
                count: 3,
            }),
        };
        CacheEntry::upsert_by_key(format!("critiquebrainz-review-summary:{rg_id}"))
            .payload(serde_json::to_string(&summary).unwrap())
            .fetched_at(now)
            .exec(&mut db)
            .await
            .unwrap();

        let response = provider
            .release_reviews(
                &mut db,
                rg_id,
                crate::features::catalog::types::ReviewSort::PublishedOn,
                10,
                0,
            )
            .await
            .unwrap();
        assert_eq!(response.count, 0);
        assert!(response.reviews.is_empty());
        assert_eq!(response.average_rating, summary.average_rating);
    }
}
