pub mod cache;
pub mod countries;
pub mod genres;
mod lucene;
pub mod provider;
mod transform;
pub mod types;

pub use transform::{merge_discography, normalize_aliases};
pub(crate) use transform::{extract_review_votes, format_review_date, normalize_star_rating};

use std::{future::Future, sync::OnceLock};

use nsh_core::prelude::background;
use toasty::Db;

use self::{
    provider::{MusicBrainzProvider, ProviderError},
    types::{
        ArtistReleaseGroupsPage, ArtistResponse, EditionsPage, Filters, ReleaseGroupReviewSummary,
        ReleaseResponse, ReviewSort, ReviewsResponse, SearchRequest, SearchResponse, Target,
    },
};

fn shared_provider() -> &'static MusicBrainzProvider {
    static PROVIDER: OnceLock<MusicBrainzProvider> = OnceLock::new();
    PROVIDER.get_or_init(MusicBrainzProvider::new)
}

async fn run_catalog<T, F, Fut>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&'static MusicBrainzProvider, Db) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send,
{
    background(async move {
        let database = crate::db::connect().await.map_err(|error| {
            log::error!("local cache init failed: {error:#}");
            "Local cache is unavailable".to_owned()
        })?;
        f(shared_provider(), database).await
    })
    .await
    .map_err(|_| "Catalog request failed.".to_owned())?
}

/// Fetches artist details and initial discography page off the UI engine thread.
pub async fn artist(id: String) -> Result<ArtistResponse, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .artist(&mut database, &id)
            .await
            .map_err(|error| match error {
                ProviderError::NotFound => "Artist not found".into(),
                _ => "Artist details could not be loaded.".into(),
            })
    })
    .await
}

/// Fetches a page of release groups for an artist off the UI engine thread.
pub async fn artist_release_groups(
    artist_id: String,
    offset: usize,
) -> Result<ArtistReleaseGroupsPage, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .artist_release_groups(&mut database, &artist_id, offset)
            .await
            .map_err(|error| match error {
                ProviderError::RateLimited => "MusicBrainz is temporarily rate limited.".into(),
                _ => "More releases could not be loaded.".into(),
            })
    })
    .await
}

/// Fetches a release or release group off the UI engine thread.
pub async fn release(id: String, group: bool) -> Result<ReleaseResponse, String> {
    run_catalog(move |provider, mut database| async move {
        let response = if group {
            provider.release_group(&mut database, &id).await
        } else {
            provider.release(&mut database, &id).await
        };
        response.map_err(|error| match error {
            ProviderError::NotFound => "Release not found".into(),
            _ => "Release details could not be loaded.".into(),
        })
    })
    .await
}

/// Fetches a page of editions for a release group off the UI engine thread.
pub async fn release_editions(
    release_group_id: String,
    offset: usize,
) -> Result<EditionsPage, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .release_editions(&mut database, &release_group_id, offset)
            .await
            .map_err(|error| match error {
                ProviderError::RateLimited => "MusicBrainz is temporarily rate limited.".into(),
                _ => "More editions could not be loaded.".into(),
            })
    })
    .await
}

/// Fetches paginated reviews for a release group off the UI engine thread.
pub async fn release_reviews(
    release_group_id: String,
    sort: ReviewSort,
    limit: usize,
    offset: usize,
) -> Result<ReviewsResponse, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .release_reviews(&mut database, &release_group_id, sort, limit, offset)
            .await
            .map_err(|error| match error {
                ProviderError::RateLimited => "CritiqueBrainz is temporarily rate limited.".into(),
                _ => "Reviews could not be loaded.".into(),
            })
    })
    .await
}

/// Fetches the review summary for a release group off the UI engine thread.
pub async fn release_review_summary(
    release_group_id: String,
) -> Result<ReleaseGroupReviewSummary, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .release_review_summary(&mut database, &release_group_id)
            .await
            .map_err(|_| "Review summary unavailable".to_owned())
    })
    .await
}

/// Evicts cached CritiqueBrainz review summary and all cached review pages for a release group.
pub async fn invalidate_release_reviews(release_group_id: String) {
    let _ = run_catalog(move |_provider, mut database| async move {
        let summary_key = format!("critiquebrainz-review-summary:{release_group_id}");
        let _ = cache::remove(&mut database, &summary_key).await;
        let prefix = format!("critiquebrainz-reviews:{release_group_id}:");
        let _ = cache::remove_prefix(&mut database, &prefix).await;
        Ok(())
    })
    .await;
}

/// Searches a page of the catalog off the UI engine thread.
pub async fn search_page(
    query: String,
    target: Target,
    filters: Filters,
    limit: usize,
    offset: usize,
) -> Result<SearchResponse, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .search(
                &mut database,
                &SearchRequest {
                    query: Some(query),
                    target: Some(target),
                    filters: Some(filters),
                    limit: Some(limit),
                    offset: Some(offset),
                },
            )
            .await
            .map_err(|error| match error {
                ProviderError::InvalidQuery(message) => message,
                ProviderError::RateLimited => "MusicBrainz is rate-limiting searches.".into(),
                _ => "Search could not be completed. Try again shortly.".into(),
            })
    })
    .await
}
