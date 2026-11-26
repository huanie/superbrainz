pub mod cache;
pub mod countries;
pub mod genres;
mod lucene;
pub mod provider;
mod transform;
pub mod types;

pub use transform::normalize_aliases;

use std::{future::Future, sync::OnceLock};

use nsh_core::prelude::background;
use toasty::Db;

use self::{
    provider::{MusicBrainzProvider, ProviderError},
    types::{
        ArtistResponse, EditionsPage, Filters, ReleaseGroupReviewSummary, ReleaseResponse,
        ReviewSort, ReviewsResponse, SearchRequest, SearchResponse, Target,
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
        let database = crate::db::connect()
            .await
            .map_err(|_| "Local cache is unavailable".to_owned())?;
        f(shared_provider(), database).await
    })
    .await
    .map_err(|_| "Catalog request failed.".to_owned())?
}

/// Fetches artist details and discography off the UI engine thread.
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
    master_release_id: String,
    offset: usize,
) -> Result<EditionsPage, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .release_editions(&mut database, &release_group_id, &master_release_id, offset)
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

/// Searches the catalog off the UI engine thread.
pub async fn search(
    query: String,
    target: Target,
    filters: Filters,
) -> Result<SearchResponse, String> {
    run_catalog(move |provider, mut database| async move {
        provider
            .search(
                &mut database,
                &SearchRequest {
                    query: Some(query),
                    target: Some(target),
                    filters: Some(filters),
                    ..Default::default()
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
