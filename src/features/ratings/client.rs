//! CritiqueBrainz HTTP client, request payloads, and response parsers for ratings and reviews.

use nsh_core::prelude::background;
use serde::{Deserialize, Serialize};

use super::UserReleaseRating;
use crate::features::{
    auth::{self, Service},
    catalog, shared_http_agent,
};

const CRITIQUEBRAINZ_REVIEW_URL: &str = "https://critiquebrainz.org/ws/1/review/";
const DEFAULT_LICENSE_CHOICE: &str = "CC BY-SA 3.0";
const DEFAULT_REVIEW_LANGUAGE: &str = "en";
const SYNC_PAGE_SIZE: usize = 50;
const MAX_SYNC_PAGES: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MutationRequest {
    CreateRating {
        entity_id: String,
        rating: u8,
    },
    CreateReview {
        entity_id: String,
        text: String,
        rating: Option<u8>,
    },
    UpdateRating {
        review_id: String,
        rating: Option<u8>,
    },
    UpdateReview {
        review_id: String,
        text: String,
        rating: Option<u8>,
    },
    Delete {
        review_id: String,
    },
}

impl MutationRequest {
    pub(super) fn expects_created_id(&self) -> bool {
        matches!(self, Self::CreateRating { .. } | Self::CreateReview { .. })
    }
}

#[derive(Serialize)]
struct CreateRatingPayload<'a> {
    entity_id: &'a str,
    entity_type: &'static str,
    rating: u8,
    license_choice: &'static str,
    is_draft: bool,
}

#[derive(Serialize)]
struct UpdateRatingPayload {
    // Must always serialize so `None` sends `{"rating": null}` to clear a rating on a written review.
    rating: Option<u8>,
}

#[derive(Serialize)]
struct CreateReviewPayload<'a> {
    entity_id: &'a str,
    entity_type: &'static str,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<u8>,
    license_choice: &'static str,
    language: &'static str,
    is_draft: bool,
}

#[derive(Serialize)]
struct UpdateReviewPayload<'a> {
    text: &'a str,
    // Always serialize so clearing stars sends `{"rating": null}`.
    rating: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct UserReviewsPayload {
    #[serde(default)]
    count: usize,
    #[serde(default)]
    reviews: Vec<RawUserReview>,
}

#[derive(Debug, Deserialize)]
struct RawUserReview {
    id: Option<String>,
    entity_id: Option<String>,
    rating: Option<u64>,
    text: Option<String>,
    published_on: Option<String>,
    created: Option<String>,
    votes: Option<RawUserReviewVotes>,
    votes_positive_count: Option<u64>,
    votes_negative_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawUserReviewVotes {
    positive: Option<u64>,
    negative: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CreateReviewResponse {
    id: Option<String>,
    review: Option<CreatedReviewRef>,
}

#[derive(Debug, Deserialize)]
struct CreatedReviewRef {
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub(super) fn parse_user_reviews_payload(
    body: &str,
) -> Result<(usize, Vec<(String, UserReleaseRating)>), String> {
    let payload: UserReviewsPayload = serde_json::from_str(body)
        .map_err(|error| format!("Invalid CritiqueBrainz response: {error}"))?;
    let items = payload
        .reviews
        .into_iter()
        .filter_map(|item| {
            let review_id = item.id.filter(|id| !id.trim().is_empty())?;
            let entity_id = item.entity_id.filter(|id| !id.trim().is_empty())?;
            let rating = item.rating.and_then(catalog::normalize_star_rating);
            let text = item.text.filter(|t| !t.trim().is_empty());
            let published_on = item
                .published_on
                .or(item.created)
                .map(|raw| raw.trim().to_owned())
                .filter(|raw| !raw.is_empty())
                .map(|raw| catalog::format_review_date(&raw));
            let (positive_votes, negative_votes) = catalog::extract_review_votes(
                item.votes.map(|v| (v.positive, v.negative)),
                item.votes_positive_count,
                item.votes_negative_count,
            );
            Some((
                entity_id,
                UserReleaseRating {
                    review_id,
                    rating,
                    text,
                    published_on,
                    positive_votes,
                    negative_votes,
                },
            ))
        })
        .collect();
    Ok((payload.count, items))
}

pub(super) fn parse_create_review_id(body: &str) -> Result<String, String> {
    let payload: CreateReviewResponse = serde_json::from_str(body)
        .map_err(|error| format!("Invalid CritiqueBrainz response: {error}"))?;
    payload
        .id
        .or_else(|| payload.review.and_then(|r| r.id))
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "CritiqueBrainz did not return a review ID.".to_owned())
}

fn format_api_error_with_fallback(status: u16, body: &str, fallback_action: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(body)
        && let Some(msg) = parsed
            .description
            .or(parsed.message)
            .or(parsed.error)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    {
        if msg.eq_ignore_ascii_case("own") {
            return "You cannot report your own review.".to_owned();
        }
        return msg;
    }
    match status {
        401 => "CritiqueBrainz session expired. Connect again to continue.".to_owned(),
        403 => "CritiqueBrainz denied permission for this action.".to_owned(),
        404 => "Review could not be found.".to_owned(),
        429 => "CritiqueBrainz is rate-limiting requests. Try again shortly.".to_owned(),
        _ => format!("Could not {fallback_action} (HTTP {status})."),
    }
}

fn format_api_error(status: u16, body: &str) -> String {
    format_api_error_with_fallback(status, body, "save rating")
}

fn report_review_url(review_id: &str) -> String {
    format!("{CRITIQUEBRAINZ_REVIEW_URL}{review_id}/report")
}

pub(super) fn fetch_all_user_release_reviews(
    user_id: &str,
) -> Result<(Vec<(String, UserReleaseRating)>, bool), String> {
    let agent = shared_http_agent();
    let mut all = Vec::new();
    let mut offset = 0usize;
    let mut complete = false;
    let limit_str = SYNC_PAGE_SIZE.to_string();

    for _ in 0..MAX_SYNC_PAGES {
        let offset_str = offset.to_string();
        let mut response = agent
            .get(CRITIQUEBRAINZ_REVIEW_URL)
            .query_pairs([
                ("user_id", user_id),
                ("entity_type", "release_group"),
                ("limit", limit_str.as_str()),
                ("offset", offset_str.as_str()),
            ])
            .call()
            .map_err(|error| format!("CritiqueBrainz request failed: {error}"))?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_string().unwrap_or_default();
        if status == 404 {
            complete = true;
            break;
        }
        if !response.status().is_success() {
            return Err(format_api_error(status, &body));
        }

        let (total, page_items) = parse_user_reviews_payload(&body)?;
        let fetched_len = page_items.len();
        all.extend(page_items);
        offset += SYNC_PAGE_SIZE;
        if fetched_len == 0 || offset >= total {
            complete = true;
            break;
        }
    }

    Ok((all, complete))
}

pub(super) fn fetch_single_user_release_review(
    user_id: &str,
    release_group_id: &str,
) -> Result<Option<UserReleaseRating>, String> {
    let agent = shared_http_agent();
    let mut response = agent
        .get(CRITIQUEBRAINZ_REVIEW_URL)
        .query_pairs([
            ("user_id", user_id),
            ("entity_id", release_group_id),
            ("entity_type", "release_group"),
            ("limit", "1"),
        ])
        .call()
        .map_err(|error| format!("CritiqueBrainz request failed: {error}"))?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    if status == 404 {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format_api_error(status, &body));
    }
    let (_total, items) = parse_user_reviews_payload(&body)?;
    Ok(items.into_iter().next().map(|(_, entry)| entry))
}

pub(super) async fn lookup_existing_review(
    release_group_id: &str,
) -> Result<Option<UserReleaseRating>, String> {
    let user_id = auth::critiquebrainz_user_id().await?;
    let rg_id = release_group_id.to_owned();
    background(async move {
        tokio::task::spawn_blocking(move || fetch_single_user_release_review(&user_id, &rg_id))
            .await
            .map_err(|_| "Review lookup task failed.".to_owned())?
    })
    .await
    .map_err(|_| "Review lookup failed.".to_owned())?
}

enum SendError {
    Unauthorized,
    Message(String),
}

async fn run_authenticated_cb_request<T, F>(op: F) -> Result<T, String>
where
    T: Send + 'static,
    F: Fn(&str) -> Result<T, SendError> + Clone + Send + 'static,
{
    let run = move |token: String| {
        let op = op.clone();
        async move {
            background(async move {
                tokio::task::spawn_blocking(move || op(&token))
                    .await
                    .map_err(|_| SendError::Message("CritiqueBrainz task failed.".to_owned()))?
            })
            .await
            .map_err(|_| SendError::Message("CritiqueBrainz request failed.".to_owned()))?
        }
    };

    let token = auth::bearer_token(Service::CritiqueBrainz).await?;
    match run.clone()(token).await {
        Ok(value) => Ok(value),
        Err(SendError::Unauthorized) => {
            let refreshed = auth::force_refresh_token(Service::CritiqueBrainz).await?;
            run(refreshed).await.map_err(|err| match err {
                SendError::Unauthorized => {
                    "CritiqueBrainz session expired. Connect again to continue.".to_owned()
                }
                SendError::Message(msg) => msg,
            })
        }
        Err(SendError::Message(msg)) => Err(msg),
    }
}

pub(super) async fn execute_mutation(request: &MutationRequest) -> Result<Option<String>, String> {
    let req = request.clone();
    run_authenticated_cb_request(move |token| send_mutation_sync(token, &req)).await
}

pub(super) async fn report_review(review_id: &str) -> Result<(), String> {
    let review_id = review_id.to_owned();
    run_authenticated_cb_request(move |token| send_report_sync(token, &review_id)).await
}

fn send_report_sync(access_token: &str, review_id: &str) -> Result<(), SendError> {
    let agent = shared_http_agent();
    let auth_header = format!("Bearer {access_token}");
    let url = report_review_url(review_id);
    let mut response = agent
        .post(&url)
        .header("Authorization", &auth_header)
        .send_empty()
        .map_err(|error| SendError::Message(format!("Could not report review: {error}")))?;

    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    if status == 401 {
        return Err(SendError::Unauthorized);
    }
    if !response.status().is_success() {
        return Err(SendError::Message(format_api_error_with_fallback(
            status,
            &body,
            "report review",
        )));
    }
    Ok(())
}

fn send_mutation_sync(
    access_token: &str,
    request: &MutationRequest,
) -> Result<Option<String>, SendError> {
    let agent = shared_http_agent();
    let auth_header = format!("Bearer {access_token}");
    let mut response = match request {
        MutationRequest::CreateRating { entity_id, rating } => {
            let payload = CreateRatingPayload {
                entity_id,
                entity_type: "release_group",
                rating: *rating,
                license_choice: DEFAULT_LICENSE_CHOICE,
                is_draft: false,
            };
            agent
                .post(CRITIQUEBRAINZ_REVIEW_URL)
                .header("Authorization", &auth_header)
                .send_json(&payload)
                .map_err(|error| SendError::Message(format!("Could not save rating: {error}")))?
        }
        MutationRequest::CreateReview {
            entity_id,
            text,
            rating,
        } => {
            let payload = CreateReviewPayload {
                entity_id,
                entity_type: "release_group",
                text,
                rating: *rating,
                license_choice: DEFAULT_LICENSE_CHOICE,
                language: DEFAULT_REVIEW_LANGUAGE,
                is_draft: false,
            };
            agent
                .post(CRITIQUEBRAINZ_REVIEW_URL)
                .header("Authorization", &auth_header)
                .send_json(&payload)
                .map_err(|error| SendError::Message(format!("Could not publish review: {error}")))?
        }
        MutationRequest::UpdateRating { review_id, rating } => {
            let url = format!("{CRITIQUEBRAINZ_REVIEW_URL}{review_id}");
            let payload = UpdateRatingPayload { rating: *rating };
            agent
                .post(&url)
                .header("Authorization", &auth_header)
                .send_json(&payload)
                .map_err(|error| SendError::Message(format!("Could not update rating: {error}")))?
        }
        MutationRequest::UpdateReview {
            review_id,
            text,
            rating,
        } => {
            let url = format!("{CRITIQUEBRAINZ_REVIEW_URL}{review_id}");
            let payload = UpdateReviewPayload {
                text,
                rating: *rating,
            };
            agent
                .post(&url)
                .header("Authorization", &auth_header)
                .send_json(&payload)
                .map_err(|error| SendError::Message(format!("Could not update review: {error}")))?
        }
        MutationRequest::Delete { review_id } => {
            let url = format!("{CRITIQUEBRAINZ_REVIEW_URL}{review_id}");
            agent
                .delete(&url)
                .header("Authorization", &auth_header)
                .call()
                .map_err(|error| SendError::Message(format!("Could not delete review: {error}")))?
        }
    };

    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    if status == 401 {
        return Err(SendError::Unauthorized);
    }
    if !response.status().is_success() {
        return Err(SendError::Message(format_api_error(status, &body)));
    }
    if request.expects_created_id() {
        parse_create_review_id(&body)
            .map(Some)
            .map_err(SendError::Message)
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_payloads_serialize_expected_critiquebrainz_fields() {
        let create_json = serde_json::to_value(CreateRatingPayload {
            entity_id: "rg-1",
            entity_type: "release_group",
            rating: 5,
            license_choice: DEFAULT_LICENSE_CHOICE,
            is_draft: false,
        })
        .unwrap();
        assert_eq!(
            create_json,
            serde_json::json!({
                "entity_id": "rg-1",
                "entity_type": "release_group",
                "rating": 5,
                "license_choice": "CC BY-SA 3.0",
                "is_draft": false,
            })
        );

        let clear_json = serde_json::to_string(&UpdateRatingPayload { rating: None }).unwrap();
        assert_eq!(clear_json, r#"{"rating":null}"#);

        let update_json = serde_json::to_string(&UpdateRatingPayload { rating: Some(3) }).unwrap();
        assert_eq!(update_json, r#"{"rating":3}"#);

        let create_review_json = serde_json::to_value(CreateReviewPayload {
            entity_id: "rg-1",
            entity_type: "release_group",
            text: "This is a full Markdown review.",
            rating: None,
            license_choice: DEFAULT_LICENSE_CHOICE,
            language: DEFAULT_REVIEW_LANGUAGE,
            is_draft: false,
        })
        .unwrap();
        assert_eq!(
            create_review_json,
            serde_json::json!({
                "entity_id": "rg-1",
                "entity_type": "release_group",
                "text": "This is a full Markdown review.",
                "license_choice": "CC BY-SA 3.0",
                "language": "en",
                "is_draft": false,
            })
        );

        let update_review_json = serde_json::to_string(&UpdateReviewPayload {
            text: "Updated review body here.",
            rating: None,
        })
        .unwrap();
        assert_eq!(
            update_review_json,
            r#"{"text":"Updated review body here.","rating":null}"#
        );
    }

    #[test]
    fn parses_user_reviews_and_create_response_ids() {
        let list_json = r#"{
            "count": 2,
            "reviews": [
                {
                    "id": "rev-a",
                    "entity_id": "rg-1",
                    "rating": 4,
                    "text": null,
                    "created": "2025-11-03T12:00:00Z"
                },
                {
                    "id": "rev-b",
                    "entity_id": "rg-2",
                    "rating": null,
                    "text": "Long written review body.",
                    "published_on": "Tue, 14 Jan 2026 09:30:00 GMT",
                    "votes": { "positive": 7, "negative": 1 }
                }
            ]
        }"#;
        let (count, items) = parse_user_reviews_payload(list_json).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            items,
            vec![
                (
                    "rg-1".to_owned(),
                    UserReleaseRating {
                        review_id: "rev-a".to_owned(),
                        rating: Some(4),
                        text: None,
                        published_on: Some("2025-11-03".to_owned()),
                        positive_votes: 0,
                        negative_votes: 0,
                    }
                ),
                (
                    "rg-2".to_owned(),
                    UserReleaseRating {
                        review_id: "rev-b".to_owned(),
                        rating: None,
                        text: Some("Long written review body.".to_owned()),
                        published_on: Some("14 Jan 2026".to_owned()),
                        positive_votes: 7,
                        negative_votes: 1,
                    }
                ),
            ]
        );

        assert_eq!(
            parse_create_review_id(r#"{"message":"ok","id":"rev-new"}"#).unwrap(),
            "rev-new"
        );
        assert_eq!(
            parse_create_review_id(r#"{"review":{"id":"rev-nested"}}"#).unwrap(),
            "rev-nested"
        );
    }

    #[test]
    fn report_endpoint_url_and_error_formatting_match_critiquebrainz_api() {
        assert_eq!(
            report_review_url("9cb11424-d070-4ac1-8771-a8703ae5cccd"),
            "https://critiquebrainz.org/ws/1/review/9cb11424-d070-4ac1-8771-a8703ae5cccd/report"
        );
        assert_eq!(
            format_api_error_with_fallback(
                400,
                r#"{"description":"own"}"#,
                "report review",
            ),
            "You cannot report your own review."
        );
        assert_eq!(
            format_api_error_with_fallback(
                404,
                r#"{"description":"Review has been hidden."}"#,
                "report review",
            ),
            "Review has been hidden."
        );
        assert_eq!(
            format_api_error_with_fallback(500, "", "report review"),
            "Could not report review (HTTP 500)."
        );
    }
}
