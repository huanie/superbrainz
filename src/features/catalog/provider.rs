use std::time::Duration;

use musicbrainz_rs::{
    MusicBrainzClient,
    api_bindium::{ApiClient, ApiRequestError},
    entity::{artist::Artist, recording::Recording, release::Release, release_group::ReleaseGroup},
    prelude::{Browse, Fetch, Search},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use toasty::Db;

use super::{
    cache,
    lucene::{self, CompileError, Index},
    transform,
    types::*,
};
use crate::features::{USER_AGENT, shared_http_agent};

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
// `api_bindium` 0.5.x increments `tries` in both `increment_retry` and `send_async`,
// so a cap of 3 yields 2 total attempts (1 initial + 1 retry) and stays bounded at 3
// if upstream fixes the double increment.
const MUSICBRAINZ_MAX_RETRIES: u32 = 3;
const TTL_ARTIST: i64 = 86_400;
const TTL_RELEASE: i64 = 86_400;
const TTL_REVIEWS: i64 = 86_400;
const TTL_SEARCH: i64 = 3_600;
const TTL_SIMILAR_ARTISTS: i64 = 604_800;
const ARTIST_RG_PAGE_SIZE: u8 = 100;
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
    } else if matches!(
        error,
        musicbrainz_rs::ApiEndpointError::ApiRequestError {
            source: ApiRequestError::MaxRetriesExceeded { .. },
            ..
        }
    ) || std::iter::successors(Some(&error as &dyn std::error::Error), |error| {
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
struct ArtistReleaseGroupsPageData {
    release_groups: Vec<ReleaseGroup>,
    total: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReleaseEditionsPageData {
    releases: Vec<Release>,
    total: usize,
}

fn compile_search_queries(
    target: Target,
    request: &SearchRequest,
) -> Result<Vec<(Index, String)>, ProviderError> {
    let has_country_filter = target == Target::All
        && request
            .query
            .as_deref()
            .is_none_or(|q| q.trim().is_empty())
        && request
            .filters
            .as_ref()
            .and_then(|f| f.country.as_deref())
            .is_some_and(|c| !c.trim().is_empty());
    let indexes: &[Index] = match target {
        Target::All => &[Index::Artist, Index::ReleaseGroup, Index::Recording],
        Target::Artist => &[Index::Artist],
        Target::Release => &[Index::ReleaseGroup],
        Target::Recording => &[Index::Recording],
    };
    let mut queries = Vec::with_capacity(indexes.len());
    for &index in indexes {
        if has_country_filter && index == Index::ReleaseGroup {
            continue;
        }
        match lucene::compile(index, request) {
            Ok(query) => queries.push((index, query)),
            Err(CompileError::Empty) if target == Target::All => continue,
            Err(err) => return Err(ProviderError::InvalidQuery(err.into_message())),
        }
    }
    if queries.is_empty() {
        return Err(ProviderError::InvalidQuery("search query is empty".into()));
    }
    Ok(queries)
}

fn build_musicbrainz_client(timeout: Duration, max_retries: u32) -> MusicBrainzClient {
    let agent_config = MusicBrainzClient::default_agent_config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(timeout))
        .build();
    let agent = musicbrainz_rs::api_bindium::ureq::Agent::new_with_config(agent_config);
    MusicBrainzClient::builder()
        .api_client(
            ApiClient::builder()
                .agent(agent)
                .max_retries(max_retries)
                .build(),
        )
        .build()
}

pub struct MusicBrainzProvider {
    client: MusicBrainzClient,
}

impl MusicBrainzProvider {
    pub fn new() -> Self {
        Self {
            client: build_musicbrainz_client(HTTP_TIMEOUT, MUSICBRAINZ_MAX_RETRIES),
        }
    }

    async fn search_mapped<T, H>(
        &self,
        query: String,
        limit: u8,
        offset: u16,
        map: impl FnMut(T) -> H,
    ) -> Result<(Vec<H>, usize), ProviderError>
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
        let response = request
            .execute_with_client_async(&self.client)
            .await
            .map_err(api_error)?;
        let hits: Vec<H> = response.entities.into_iter().map(map).collect();
        let total = (response.count.max(0) as usize).max(usize::from(offset) + hits.len());
        Ok((hits, total))
    }

    async fn cached_artist_entity(&self, db: &mut Db, id: &str) -> Result<Artist, ProviderError> {
        cache::cached(db, &format!("artist-entity:{id}"), TTL_ARTIST, || async {
            let mut query = Artist::fetch();
            query
                .id(id)
                .with_aliases()
                .with_genres()
                .with_artist_relations();
            query
                .execute_with_client_async(&self.client)
                .await
                .map_err(api_error)
        })
        .await
    }

    async fn cached_artist_release_groups_page(
        &self,
        db: &mut Db,
        artist_id: &str,
        offset: u16,
    ) -> Result<ArtistReleaseGroupsPageData, ProviderError> {
        cache::cached(
            db,
            &format!("artist-rgs:{artist_id}:{ARTIST_RG_PAGE_SIZE}:{offset}"),
            TTL_ARTIST,
            || async {
                let mut query = ReleaseGroup::browse();
                query
                    .by_artist(artist_id)
                    .limit(ARTIST_RG_PAGE_SIZE)
                    .offset(offset);
                let page = query
                    .execute_with_client_async(&self.client)
                    .await
                    .map_err(api_error)?;
                let total = page.count.max(0) as usize;
                Ok(ArtistReleaseGroupsPageData {
                    release_groups: page.entities,
                    total,
                })
            },
        )
        .await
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

    pub async fn search(
        &self,
        db: &mut Db,
        request: &SearchRequest,
    ) -> Result<SearchResponse, ProviderError> {
        let target = request.target.unwrap_or_default();
        let limit = request.limit.unwrap_or(20).clamp(1, 100) as u8;
        let offset = u16::try_from(request.offset.unwrap_or_default())
            .map_err(|_| ProviderError::InvalidQuery("offset exceeds 65535".into()))?;
        let queries = compile_search_queries(target, request)?;
        let mut cache_key = format!("search-v2:{target:?}:{limit}:{offset}:");
        for (index, (idx, query)) in queries.iter().enumerate() {
            if index > 0 {
                cache_key.push('|');
            }
            use std::fmt::Write;
            let _ = write!(cache_key, "{idx:?}={query}");
        }

        cache::cached(db, &cache_key, TTL_SEARCH, || async {
            let mut result = SearchResponse::default();
            for (index, query) in queries {
                match index {
                    Index::Artist => {
                        (result.artists, result.artists_total) = self
                            .search_mapped::<Artist, _>(query, limit, offset, transform::artist_hit)
                            .await?;
                    }
                    Index::ReleaseGroup => {
                        (result.releases, result.releases_total) = self
                            .search_mapped::<ReleaseGroup, _>(
                                query,
                                limit,
                                offset,
                                transform::release_group_hit,
                            )
                            .await?;
                    }
                    Index::Recording => {
                        (result.recordings, result.recordings_total) = self
                            .search_mapped::<Recording, _>(
                                query,
                                limit,
                                offset,
                                transform::recording_hit,
                            )
                            .await?;
                    }
                }
            }
            Ok(result)
        })
        .await
    }

    async fn get_json_optional<T: DeserializeOwned + Send + 'static>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        allow_not_found: bool,
    ) -> Result<Option<T>, ProviderError> {
        let url = url.to_owned();
        let query: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();

        tokio::task::spawn_blocking(move || {
            let mut response = shared_http_agent()
                .get(&url)
                .query_pairs(query.iter().map(|(k, v)| (k.as_str(), v.as_str())))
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
        })
        .await
        .map_err(|error| ProviderError::Upstream(error.into()))?
    }

    async fn similar_artists(&self, id: &str) -> Result<Vec<RelatedArtist>, ProviderError> {
        let Some(items) = self
            .get_json_optional::<Vec<SimilarArtistItem>>(
                "https://labs.api.listenbrainz.org/similar-artists/json",
                &[
                    ("artist_mbids", id),
                    ("algorithm", SIMILAR_ARTISTS_ALGORITHM),
                ],
                false,
            )
            .await?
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
        let Some(payload) = self
            .get_json_optional::<transform::CritiqueBrainzReviewsPayload>(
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
            )
            .await?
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
        let mut similar_db = db.clone();
        let similar_key = format!("listenbrainz-similar-artists:{id}");
        let fetch_artist_first_page = async {
            let artist = self.cached_artist_entity(db, id).await?;
            let first_page = self.cached_artist_release_groups_page(db, id, 0).await?;
            Ok::<_, ProviderError>((artist, first_page))
        };
        // MusicBrainz and ListenBrainz Labs are independent APIs, so querying them in parallel
        // avoids back-to-back latency without increasing request rate against either host.
        let (artist_res, similar_res) = tokio::join!(
            fetch_artist_first_page,
            cache::cached(
                &mut similar_db,
                &similar_key,
                TTL_SIMILAR_ARTISTS,
                || self.similar_artists(id),
            ),
        );
        let (artist_entity, first_page) = artist_res?;
        let mut artist = transform::build_artist(
            artist_entity,
            first_page.release_groups,
            first_page.total,
        );
        artist.similar_artists = similar_res.unwrap_or_default();
        Ok(artist)
    }

    pub async fn artist_release_groups(
        &self,
        db: &mut Db,
        artist_id: &str,
        offset: usize,
    ) -> Result<ArtistReleaseGroupsPage, ProviderError> {
        if !is_mbid(artist_id) {
            return Err(ProviderError::NotFound);
        }
        let offset_u16 = u16::try_from(offset)
            .map_err(|_| ProviderError::InvalidQuery("offset exceeds 65535".into()))?;
        let page = self
            .cached_artist_release_groups_page(db, artist_id, offset_u16)
            .await?;
        Ok(transform::build_artist_release_groups_page(
            page.release_groups,
            page.total,
            offset,
        ))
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
        Ok(transform::build_release(
            group,
            editions_page.releases,
            editions_page.total,
            release,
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
        let master_id = transform::pick_master(
            &editions_page.releases,
            group.first_release_date.as_ref().map(|d| d.0.as_str()),
        )
        .ok_or(ProviderError::NotFound)?;
        let release = self.cached_release_entity(db, &master_id).await?;
        Ok(transform::build_release(
            group,
            editions_page.releases,
            editions_page.total,
            release,
        ))
    }

    pub async fn release_editions(
        &self,
        db: &mut Db,
        release_group_id: &str,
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
        if let Some(mut response) = full_first_page {
            response.limit = 10;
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
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use musicbrainz_rs::{entity::artist::Artist, prelude::Search};

    use super::{
        HTTP_TIMEOUT, MUSICBRAINZ_MAX_RETRIES, MusicBrainzProvider, ProviderError, api_error,
        build_musicbrainz_client, is_mbid,
    };
    use crate::features::catalog::{
        cache::{CacheEntry, memory_db},
        types::{
            AverageRating, DateFilter, Filters, ReleaseGroupReviewSummary, ReviewsResponse,
            SearchRequest, Target,
        },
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

    #[test]
    fn musicbrainz_client_sets_timeout_and_retry_cap() {
        let provider = MusicBrainzProvider::new();
        assert_eq!(
            provider.client.api_client.agent.config().timeouts().global,
            Some(HTTP_TIMEOUT)
        );
        assert_eq!(
            provider.client.api_client.max_retries,
            MUSICBRAINZ_MAX_RETRIES
        );
        assert!(provider.client.api_client.rate_limit.is_some());
    }

    #[tokio::test]
    async fn musicbrainz_client_times_out_stalled_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut held = None;
            while !stop_thread.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((stream, _)) => {
                        held = Some(stream);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            while !stop_thread.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(held);
        });

        let mut client = build_musicbrainz_client(Duration::from_millis(150), 2);
        client.musicbrainz_use_https = false;
        client.musicbrainz_authority = addr.to_string();

        let result = tokio::time::timeout(
            Duration::from_secs(2),
            Artist::search("radiohead".to_owned())
                .limit(1)
                .execute_with_client_async(&client),
        )
        .await
        .expect("stalled MusicBrainz request should time out quickly");

        stop.store(true, Ordering::SeqCst);
        let _ = handle.join();

        let err = api_error(result.unwrap_err());
        assert!(matches!(err, ProviderError::RateLimited));
    }

    #[tokio::test]
    async fn musicbrainz_client_caps_503_retries_and_maps_to_rate_limited() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_thread = Arc::clone(&attempts);

        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while attempts_thread.load(Ordering::SeqCst) < 2
                && std::time::Instant::now() < deadline
            {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        attempts_thread.fetch_add(1, Ordering::SeqCst);
                        let mut buf = [0_u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Temporarily Unavailable\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let mut client = build_musicbrainz_client(Duration::from_secs(2), MUSICBRAINZ_MAX_RETRIES);
        client.musicbrainz_use_https = false;
        client.musicbrainz_authority = addr.to_string();

        let result = Artist::search("radiohead".to_owned())
            .limit(1)
            .execute_with_client_async(&client)
            .await;

        let _ = handle.join();

        let err = api_error(result.unwrap_err());
        assert!(matches!(err, ProviderError::RateLimited));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn target_all_filter_only_skips_unsupported_indexes() {
        let country_only = SearchRequest {
            target: Some(Target::All),
            filters: Some(Filters {
                country: Some("GB".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let compiled = super::compile_search_queries(Target::All, &country_only).unwrap();
        assert_eq!(compiled.len(), 2);
        assert!(compiled.iter().all(|(idx, q)| {
            matches!(
                idx,
                super::Index::Artist | super::Index::Recording
            ) && q == "country:\"GB\""
        }));

        let bad_date = SearchRequest {
            target: Some(Target::All),
            filters: Some(Filters {
                date: Some(DateFilter {
                    from: Some("2020/01".into()),
                    to: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(matches!(
            super::compile_search_queries(Target::All, &bad_date),
            Err(ProviderError::InvalidQuery(_))
        ));

        assert!(matches!(
            super::compile_search_queries(Target::All, &SearchRequest::default()),
            Err(ProviderError::InvalidQuery(_))
        ));

        let country_and_type = SearchRequest {
            target: Some(Target::All),
            filters: Some(Filters {
                country: Some("JP".into()),
                r#type: Some("album".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let compiled_jp = super::compile_search_queries(Target::All, &country_and_type).unwrap();
        assert!(
            compiled_jp
                .iter()
                .all(|(idx, _)| !matches!(idx, super::Index::ReleaseGroup)),
            "query-less country search must skip ReleaseGroup so non-matching countries are not returned"
        );
    }
}
