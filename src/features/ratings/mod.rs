//! Global store and CritiqueBrainz client for 1–5 star ratings and written reviews.

mod client;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use nsh_core::prelude::*;

use self::client::MutationRequest;
use crate::features::{
    auth::{self, Service, ServiceStatus},
    catalog,
};

const SYNC_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

pub const REVIEW_MIN_CHARS: usize = 25;
pub const REVIEW_MAX_CHARS: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserReleaseRating {
    pub review_id: String,
    pub rating: Option<u8>,
    pub text: Option<String>,
    pub published_on: Option<String>,
    pub positive_votes: u64,
    pub negative_votes: u64,
}

impl UserReleaseRating {
    pub fn has_text(&self) -> bool {
        self.text.as_deref().is_some_and(|t| !t.trim().is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReviewOp {
    Save { text: String, rating: Option<u8> },
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct QueuedReviewJob {
    op: ReviewOp,
    callback_id: u64,
}

type ReviewCallback = Box<dyn FnOnce(Result<(), String>)>;

thread_local! {
    static NEXT_CALLBACK_ID: RefCell<u64> = const { RefCell::new(1) };
    static REVIEW_CALLBACKS: RefCell<HashMap<u64, ReviewCallback>> =
        RefCell::new(HashMap::new());
}

fn register_review_callback(cb: impl FnOnce(Result<(), String>) + 'static) -> u64 {
    let id = NEXT_CALLBACK_ID.with(|next| {
        let id = *next.borrow();
        *next.borrow_mut() = id.wrapping_add(1).max(1);
        id
    });
    REVIEW_CALLBACKS.with(|map| {
        map.borrow_mut().insert(id, Box::new(cb));
    });
    id
}

fn invoke_review_callback(id: u64, outcome: Result<(), String>) {
    if let Some(cb) = REVIEW_CALLBACKS.with(|map| map.borrow_mut().remove(&id)) {
        cb(outcome);
    }
}

fn clear_review_callbacks() {
    REVIEW_CALLBACKS.with(|map| map.borrow_mut().clear());
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RatingsState {
    entries: HashMap<String, UserReleaseRating>,
    checked: HashSet<String>,
    checking: HashSet<String>,
    synced: bool,
    sync_in_flight: bool,
    sync_attempted: bool,
    last_sync_error_at: Option<Instant>,
    sync_gen: u64,
    errors: HashMap<String, String>,
    in_flight_ratings: HashSet<String>,
    queued_ratings: HashMap<String, Option<u8>>,
    queued_reviews: HashMap<String, QueuedReviewJob>,
    saving_reviews: HashSet<String>,
    review_errors: HashMap<String, String>,
    reporting_reviews: HashSet<String>,
    reported_reviews: HashSet<String>,
    report_errors: HashMap<String, String>,
    versions: HashMap<String, u64>,
    community_rev: HashMap<String, u64>,
}

impl RatingsState {
    fn bump_version(&mut self, release_group_id: &str) -> u64 {
        let next = self
            .versions
            .get(release_group_id)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.versions.insert(release_group_id.to_owned(), next);
        next
    }

    fn bump_community_rev(&mut self, release_group_id: &str) {
        let rev = self
            .community_rev
            .get(release_group_id)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.community_rev.insert(release_group_id.to_owned(), rev);
    }

    fn begin_mutation(
        &mut self,
        release_group_id: &str,
        next_rating: Option<u8>,
    ) -> (Option<UserReleaseRating>, u64) {
        let previous = self.entries.get(release_group_id).cloned();
        let next_version = self.bump_version(release_group_id);
        self.errors.remove(release_group_id);

        match (previous.as_ref(), next_rating) {
            (None, Some(rating)) => {
                self.entries.insert(
                    release_group_id.to_owned(),
                    UserReleaseRating {
                        review_id: String::new(),
                        rating: Some(rating),
                        text: None,
                        published_on: None,
                        positive_votes: 0,
                        negative_votes: 0,
                    },
                );
            }
            (None, None) => {}
            (Some(prev), Some(rating)) => {
                self.entries.insert(
                    release_group_id.to_owned(),
                    UserReleaseRating {
                        rating: Some(rating),
                        ..prev.clone()
                    },
                );
            }
            (Some(prev), None) if prev.has_text() => {
                self.entries.insert(
                    release_group_id.to_owned(),
                    UserReleaseRating {
                        rating: None,
                        ..prev.clone()
                    },
                );
            }
            (Some(_), None) => {
                self.entries.remove(release_group_id);
            }
        }

        (previous, next_version)
    }

    fn finish_mutation_ok(
        &mut self,
        release_group_id: &str,
        expected_version: u64,
        final_entry: Option<UserReleaseRating>,
    ) -> bool {
        if self.versions.get(release_group_id).copied().unwrap_or(0) != expected_version {
            return false;
        }
        self.checked.insert(release_group_id.to_owned());
        self.errors.remove(release_group_id);
        match final_entry {
            Some(entry) => {
                self.entries.insert(release_group_id.to_owned(), entry);
            }
            None => {
                self.entries.remove(release_group_id);
            }
        }
        self.bump_community_rev(release_group_id);
        true
    }

    fn finish_mutation_err(
        &mut self,
        release_group_id: &str,
        expected_version: u64,
        previous: Option<UserReleaseRating>,
        error: String,
    ) -> bool {
        if self.versions.get(release_group_id).copied().unwrap_or(0) != expected_version {
            return false;
        }
        match previous {
            Some(entry) => {
                self.entries.insert(release_group_id.to_owned(), entry);
            }
            None => {
                self.entries.remove(release_group_id);
            }
        }
        self.errors.insert(release_group_id.to_owned(), error);
        true
    }

    fn apply_synced_entries(&mut self, items: Vec<(String, UserReleaseRating)>, complete: bool) {
        for (rg_id, entry) in items {
            self.checked.insert(rg_id.clone());
            if self.versions.get(&rg_id).copied().unwrap_or(0) == 0 {
                self.entries.insert(rg_id, entry);
            }
        }
        self.synced = complete;
        self.sync_in_flight = false;
        self.last_sync_error_at = None;
    }

    fn begin_report(&mut self, review_id: &str) -> Result<u64, Option<&'static str>> {
        if self.reporting_reviews.contains(review_id) || self.reported_reviews.contains(review_id) {
            return Err(None);
        }
        if self
            .entries
            .values()
            .any(|entry| entry.review_id == review_id)
        {
            self.report_errors.insert(
                review_id.to_owned(),
                "You cannot report your own review.".to_owned(),
            );
            return Err(Some("You cannot report your own review."));
        }
        self.report_errors.remove(review_id);
        self.reporting_reviews.insert(review_id.to_owned());
        Ok(self.sync_gen)
    }

    fn finish_report_ok(&mut self, review_id: &str, sync_gen: u64) {
        if self.sync_gen != sync_gen {
            return;
        }
        self.reporting_reviews.remove(review_id);
        self.report_errors.remove(review_id);
        self.reported_reviews.insert(review_id.to_owned());
    }

    fn finish_report_err(&mut self, review_id: &str, sync_gen: u64, error: String) {
        if self.sync_gen != sync_gen {
            return;
        }
        self.reporting_reviews.remove(review_id);
        self.report_errors.insert(review_id.to_owned(), error);
    }

    fn clear_for_disconnect(&mut self) {
        self.sync_gen = self.sync_gen.saturating_add(1);
        self.entries.clear();
        self.checked.clear();
        self.checking.clear();
        self.synced = false;
        self.sync_in_flight = false;
        self.sync_attempted = false;
        self.last_sync_error_at = None;
        self.errors.clear();
        self.in_flight_ratings.clear();
        self.queued_ratings.clear();
        self.queued_reviews.clear();
        self.saving_reviews.clear();
        self.review_errors.clear();
        self.reporting_reviews.clear();
        self.reported_reviews.clear();
        self.report_errors.clear();
        self.versions.clear();
    }
}

fn state() -> Signal<RatingsState> {
    global::<RatingsState>()
}

/// Whether the initial CritiqueBrainz user reviews sync has completed.
pub fn is_synced() -> bool {
    state().with(|s| s.synced)
}

/// Current authenticated user's star rating (`1..=5`) for `release_group_id`.
pub fn rating_for(release_group_id: &str) -> Option<u8> {
    state().with(|s| {
        s.entries
            .get(release_group_id)
            .and_then(|entry| entry.rating)
    })
}

/// Whether the authenticated user already has written review text on `release_group_id`.
pub fn has_written_review(release_group_id: &str) -> bool {
    state().with(|s| {
        s.entries
            .get(release_group_id)
            .is_some_and(UserReleaseRating::has_text)
    })
}

/// Current authenticated user's written review Markdown for `release_group_id`.
pub fn review_text_for(release_group_id: &str) -> Option<String> {
    state().with(|s| {
        s.entries
            .get(release_group_id)
            .and_then(|entry| entry.text.clone())
    })
}

/// Current authenticated user's full written review entry for `release_group_id`, if any.
pub fn written_review_for(release_group_id: &str) -> Option<UserReleaseRating> {
    state().with(|s| {
        s.entries
            .get(release_group_id)
            .filter(|entry| entry.has_text())
            .cloned()
    })
}

/// Whether a written review save or delete is currently in flight for `release_group_id`.
pub fn is_saving_review(release_group_id: &str) -> bool {
    state().with(|s| s.saving_reviews.contains(release_group_id))
}

/// Latest failed written review mutation error for `release_group_id`, if any.
pub fn review_error_for(release_group_id: &str) -> Option<String> {
    state().with(|s| s.review_errors.get(release_group_id).cloned())
}

/// Whether a spam report request is currently in flight for `review_id`.
pub fn is_reporting_review(review_id: &str) -> bool {
    state().with(|s| s.reporting_reviews.contains(review_id))
}

/// Whether `review_id` was already reported as spam in the current session.
pub fn is_review_reported(review_id: &str) -> bool {
    state().with(|s| s.reported_reviews.contains(review_id))
}

/// Latest failed spam report error for `review_id`, if any.
pub fn report_error_for(review_id: &str) -> Option<String> {
    state().with(|s| s.report_errors.get(review_id).cloned())
}

/// Validates and trims review Markdown against CritiqueBrainz's 25–5,000 character rule.
pub fn validate_review_text(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len < REVIEW_MIN_CHARS {
        return Err("Review must be at least 25 characters.");
    }
    if len > REVIEW_MAX_CHARS {
        return Err("Review must be 5,000 characters or fewer.");
    }
    Ok(trimmed.to_owned())
}

/// Latest failed rating mutation error for `release_group_id`, if any.
pub fn error_for(release_group_id: &str) -> Option<String> {
    state().with(|s| s.errors.get(release_group_id).cloned())
}

/// Monotonic revision bumped after a rating write invalidates cached community stats for `release_group_id`.
pub fn community_rev(release_group_id: &str) -> u64 {
    state().with(|s| s.community_rev.get(release_group_id).copied().unwrap_or(0))
}

/// Reactive snapshot of all release-group community invalidation revisions.
pub fn community_rev_snapshot() -> HashMap<String, u64> {
    state().with(|s| s.community_rev.clone())
}

/// Retries the initial CritiqueBrainz sync when signed in and past the retry cooldown.
pub fn ensure_synced() {
    if !auth::is_connected(Service::CritiqueBrainz) {
        return;
    }
    let should_retry = state().with_untracked(|s| {
        !s.synced
            && !s.sync_in_flight
            && !s.sync_attempted
            && s.last_sync_error_at
                .is_none_or(|at| at.elapsed() >= SYNC_RETRY_COOLDOWN)
    });
    if should_retry {
        sync_with_auth();
    }
}

/// Keeps the global ratings store synchronized with CritiqueBrainz authentication state.
pub fn sync_with_auth() {
    let connected = matches!(
        auth::status(Service::CritiqueBrainz),
        ServiceStatus::Connected { .. }
    );
    if !connected {
        let needs_clear = state().with_untracked(|s| {
            s.synced
                || s.sync_in_flight
                || s.sync_attempted
                || s.last_sync_error_at.is_some()
                || !s.entries.is_empty()
                || !s.checked.is_empty()
                || !s.checking.is_empty()
                || !s.errors.is_empty()
                || !s.in_flight_ratings.is_empty()
                || !s.queued_ratings.is_empty()
                || !s.queued_reviews.is_empty()
                || !s.saving_reviews.is_empty()
                || !s.review_errors.is_empty()
                || !s.reporting_reviews.is_empty()
                || !s.reported_reviews.is_empty()
                || !s.report_errors.is_empty()
                || !s.versions.is_empty()
        });
        if needs_clear {
            clear_review_callbacks();
            state().update(RatingsState::clear_for_disconnect);
        }
        return;
    }

    let should_start =
        state().with_untracked(|s| !s.synced && !s.sync_in_flight && !s.sync_attempted);
    if !should_start {
        return;
    }

    let sync_gen = state().with_untracked(|s| s.sync_gen);
    state().update(|s| {
        s.sync_in_flight = true;
        s.sync_attempted = true;
    });

    Owner::detached().run(|| {
        spawn(async move {
            let user_id = match auth::critiquebrainz_user_id().await {
                Ok(id) => id,
                Err(error) => {
                    log::warn!("could not resolve CritiqueBrainz user id for ratings sync: {error}");
                    state().update(|s| {
                        if s.sync_gen == sync_gen {
                            s.sync_in_flight = false;
                            s.sync_attempted = false;
                            s.last_sync_error_at = Some(Instant::now());
                        }
                    });
                    return;
                }
            };

            let fetched = background(async move {
                tokio::task::spawn_blocking(move || client::fetch_all_user_release_reviews(&user_id))
                    .await
                    .map_err(|_| "Ratings sync task failed.".to_owned())?
            })
            .await
            .map_err(|_| "Ratings sync failed.".to_owned())
            .and_then(|res| res);

            state().update(|s| {
                if s.sync_gen != sync_gen {
                    return;
                }
                match fetched {
                    Ok((items, complete)) => s.apply_synced_entries(items, complete),
                    Err(error) => {
                        log::warn!("CritiqueBrainz ratings sync failed: {error}");
                        s.sync_in_flight = false;
                        s.sync_attempted = false;
                        s.last_sync_error_at = Some(Instant::now());
                    }
                }
            });
        });
    });
}

/// Fetches the signed-in user's rating for `release_group_id` on demand if not covered by initial sync.
pub fn ensure_loaded(release_group_id: String) {
    if release_group_id.is_empty() || !auth::is_connected(Service::CritiqueBrainz) {
        return;
    }
    ensure_synced();
    let (skip, sync_gen) = state().with_untracked(|s| {
        let already = s.synced
            || s.entries.contains_key(&release_group_id)
            || s.checked.contains(&release_group_id)
            || s.checking.contains(&release_group_id);
        (already, s.sync_gen)
    });
    if skip {
        return;
    }
    state().update(|s| {
        if s.sync_gen == sync_gen {
            s.checking.insert(release_group_id.clone());
        }
    });

    Owner::detached().run(|| {
        spawn(async move {
            let Ok(user_id) = auth::critiquebrainz_user_id().await else {
                state().update(|s| {
                    if s.sync_gen == sync_gen {
                        s.checking.remove(&release_group_id);
                    }
                });
                return;
            };
            let rg_id = release_group_id.clone();
            let fetched = background(async move {
                tokio::task::spawn_blocking(move || {
                    client::fetch_single_user_release_review(&user_id, &rg_id)
                })
                .await
                .map_err(|_| "Rating lookup task failed.".to_owned())?
            })
            .await
            .map_err(|_| "Rating lookup failed.".to_owned())
            .and_then(|res| res);

            state().update(|s| {
                if s.sync_gen == sync_gen {
                    s.checking.remove(&release_group_id);
                    if let Ok(found) = fetched {
                        s.checked.insert(release_group_id.clone());
                        if let Some(entry) = found
                            && s.versions.get(&release_group_id).copied().unwrap_or(0) == 0
                        {
                            s.entries.insert(release_group_id, entry);
                        }
                    }
                }
            });
        });
    });
}

/// Sets (`Some(1..=5)`) or removes (`None`) the user's star rating on `release_group_id`.
pub fn set_rating(release_group_id: String, next_rating: Option<u8>) {
    if let Some(value) = next_rating
        && !(1..=5).contains(&value)
    {
        return;
    }
    if release_group_id.is_empty() || !auth::is_connected(Service::CritiqueBrainz) {
        return;
    }

    let mut previous = None;
    let mut version = 0;
    let mut was_known = false;
    let mut sync_gen = 0;
    let mut should_spawn = false;

    state().update(|s| {
        sync_gen = s.sync_gen;
        was_known = s.synced
            || s.entries.contains_key(&release_group_id)
            || s.checked.contains(&release_group_id);
        (previous, version) = s.begin_mutation(&release_group_id, next_rating);
        if s.in_flight_ratings.contains(&release_group_id)
            || s.saving_reviews.contains(&release_group_id)
        {
            s.queued_ratings.insert(release_group_id.clone(), next_rating);
        } else {
            s.in_flight_ratings.insert(release_group_id.clone());
            should_spawn = true;
        }
    });

    if should_spawn {
        spawn_rating_worker(
            release_group_id,
            previous,
            next_rating,
            version,
            sync_gen,
            was_known,
        );
    }
}

enum RatingStepOutcome {
    Review {
        job: QueuedReviewJob,
        previous: Option<UserReleaseRating>,
        version: u64,
    },
    Rating {
        target: Option<u8>,
        version: u64,
    },
    Done,
}

fn drain_rating_step(
    release_group_id: &str,
    version: u64,
    sync_gen: u64,
    next_previous: &Option<UserReleaseRating>,
    mark_checked: bool,
    error: Option<String>,
) -> RatingStepOutcome {
    let mut outcome = RatingStepOutcome::Done;
    state().update(|s| {
        if s.sync_gen != sync_gen {
            return;
        }
        if mark_checked {
            s.checked.insert(release_group_id.to_owned());
        }
        if let Some(job) = s.queued_reviews.remove(release_group_id) {
            s.in_flight_ratings.remove(release_group_id);
            outcome = RatingStepOutcome::Review {
                job,
                previous: next_previous.clone(),
                version: s.versions.get(release_group_id).copied().unwrap_or(version),
            };
        } else if let Some(target) = s.queued_ratings.remove(release_group_id) {
            let next_version = s.versions.get(release_group_id).copied().unwrap_or(version);
            if mark_checked
                && let Some(entry) = next_previous.as_ref()
                && let Some(cur) = s.entries.get_mut(release_group_id)
            {
                cur.review_id = entry.review_id.clone();
            }
            outcome = RatingStepOutcome::Rating {
                target,
                version: next_version,
            };
        } else {
            s.in_flight_ratings.remove(release_group_id);
            match error {
                Some(err) => {
                    s.finish_mutation_err(release_group_id, version, next_previous.clone(), err);
                }
                None => {
                    s.finish_mutation_ok(release_group_id, version, next_previous.clone());
                }
            }
        }
    });
    outcome
}

fn spawn_rating_worker(
    release_group_id: String,
    initial_previous: Option<UserReleaseRating>,
    initial_target: Option<u8>,
    initial_version: u64,
    sync_gen: u64,
    initial_was_known: bool,
) {
    Owner::detached().run(|| {
        spawn(async move {
            let mut effective_previous = initial_previous;
            let mut target_rating = initial_target;
            let mut version = initial_version;
            let mut was_known = initial_was_known;

            loop {
                let needs_lookup = !was_known
                    && effective_previous
                        .as_ref()
                        .is_none_or(|entry| entry.review_id.trim().is_empty());
                if needs_lookup {
                    match client::lookup_existing_review(&release_group_id).await {
                        Ok(found) => {
                            effective_previous = found;
                            was_known = true;
                        }
                        Err(error) => {
                            match drain_rating_step(
                                &release_group_id,
                                version,
                                sync_gen,
                                &effective_previous,
                                false,
                                Some(error),
                            ) {
                                RatingStepOutcome::Review { job, previous, version } => {
                                    spawn_review_worker(
                                        release_group_id,
                                        job,
                                        previous,
                                        version,
                                        sync_gen,
                                        was_known,
                                    );
                                    return;
                                }
                                RatingStepOutcome::Rating { target, version: next_ver } => {
                                    version = next_ver;
                                    target_rating = target;
                                    continue;
                                }
                                RatingStepOutcome::Done => return,
                            }
                        }
                    }
                }

                let Some(request) = plan_rating_mutation(
                    effective_previous.as_ref(),
                    &release_group_id,
                    target_rating,
                ) else {
                    match drain_rating_step(
                        &release_group_id,
                        version,
                        sync_gen,
                        &effective_previous,
                        false,
                        None,
                    ) {
                        RatingStepOutcome::Review { job, previous, version } => {
                            spawn_review_worker(
                                release_group_id,
                                job,
                                previous,
                                version,
                                sync_gen,
                                was_known,
                            );
                            return;
                        }
                        RatingStepOutcome::Rating { target, version: next_ver } => {
                            version = next_ver;
                            target_rating = target;
                            continue;
                        }
                        RatingStepOutcome::Done => return,
                    }
                };

                match client::execute_mutation(&request).await {
                    Ok(created_id) => {
                        let confirmed_entry = match &request {
                            MutationRequest::CreateRating { rating, .. } => {
                                Some(UserReleaseRating {
                                    review_id: created_id.unwrap_or_default(),
                                    rating: Some(*rating),
                                    text: None,
                                    published_on: None,
                                    positive_votes: 0,
                                    negative_votes: 0,
                                })
                            }
                            MutationRequest::UpdateRating { rating, .. } => {
                                effective_previous.clone().map(|prev| UserReleaseRating {
                                    rating: *rating,
                                    ..prev
                                })
                            }
                            MutationRequest::Delete { .. } => None,
                            MutationRequest::CreateReview { .. }
                            | MutationRequest::UpdateReview { .. } => effective_previous.clone(),
                        };

                        catalog::invalidate_release_reviews(release_group_id.clone()).await;

                        match drain_rating_step(
                            &release_group_id,
                            version,
                            sync_gen,
                            &confirmed_entry,
                            true,
                            None,
                        ) {
                            RatingStepOutcome::Review { job, previous, version } => {
                                spawn_review_worker(
                                    release_group_id,
                                    job,
                                    previous,
                                    version,
                                    sync_gen,
                                    true,
                                );
                                return;
                            }
                            RatingStepOutcome::Rating { target, version: next_ver } => {
                                version = next_ver;
                                effective_previous = confirmed_entry;
                                target_rating = target;
                                was_known = true;
                                continue;
                            }
                            RatingStepOutcome::Done => return,
                        }
                    }
                    Err(error) => {
                        match drain_rating_step(
                            &release_group_id,
                            version,
                            sync_gen,
                            &effective_previous,
                            false,
                            Some(error),
                        ) {
                            RatingStepOutcome::Review { job, previous, version } => {
                                spawn_review_worker(
                                    release_group_id,
                                    job,
                                    previous,
                                    version,
                                    sync_gen,
                                    was_known,
                                );
                                return;
                            }
                            RatingStepOutcome::Rating { target, version: next_ver } => {
                                version = next_ver;
                                target_rating = target;
                                continue;
                            }
                            RatingStepOutcome::Done => return,
                        }
                    }
                }
            }
        });
    });
}

/// Publishes or updates a written review (and optional 1–5 star rating) on `release_group_id`.
pub fn save_review(
    release_group_id: String,
    raw_text: String,
    rating: Option<u8>,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    if let Some(value) = rating
        && !(1..=5).contains(&value)
    {
        on_done(Err("Star rating must be between 1 and 5.".to_owned()));
        return;
    }
    if release_group_id.is_empty() || !auth::is_connected(Service::CritiqueBrainz) {
        on_done(Err("Connect CritiqueBrainz to publish a review.".to_owned()));
        return;
    }
    let validated_text = match validate_review_text(&raw_text) {
        Ok(text) => text,
        Err(message) => {
            on_done(Err(message.to_owned()));
            return;
        }
    };
    run_review_mutation(
        release_group_id,
        ReviewOp::Save {
            text: validated_text,
            rating,
        },
        on_done,
    );
}

/// Deletes the authenticated user's review (and associated rating) for `release_group_id`.
pub fn delete_review(
    release_group_id: String,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    if release_group_id.is_empty() || !auth::is_connected(Service::CritiqueBrainz) {
        on_done(Err("Connect CritiqueBrainz to delete a review.".to_owned()));
        return;
    }
    run_review_mutation(release_group_id, ReviewOp::Delete, on_done);
}

/// Submits a CritiqueBrainz spam report for `review_id`.
pub fn report_review(review_id: String) {
    let review_id = review_id.trim().to_owned();
    if review_id.is_empty() {
        return;
    }
    if !auth::is_connected(Service::CritiqueBrainz) {
        state().update(|s| {
            s.report_errors.insert(
                review_id.clone(),
                "Connect CritiqueBrainz to report a review.".to_owned(),
            );
        });
        return;
    }

    let mut started_gen = None;
    state().update(|s| {
        if let Ok(sync_gen) = s.begin_report(&review_id) {
            started_gen = Some(sync_gen);
        }
    });

    let Some(sync_gen) = started_gen else {
        return;
    };

    Owner::detached().run(|| {
        spawn(async move {
            let outcome = client::report_review(&review_id).await;
            state().update(|s| match outcome {
                Ok(()) => s.finish_report_ok(&review_id, sync_gen),
                Err(error) => s.finish_report_err(&review_id, sync_gen, error),
            });
        });
    });
}

fn run_review_mutation(
    release_group_id: String,
    op: ReviewOp,
    on_done: impl FnOnce(Result<(), String>) + 'static,
) {
    let already_saving = state().with_untracked(|s| s.saving_reviews.contains(&release_group_id));
    if already_saving {
        return;
    }

    let callback_id = register_review_callback(on_done);
    let job = QueuedReviewJob { op, callback_id };

    let mut previous = None;
    let mut was_known = false;
    let mut sync_gen = 0;
    let mut expected_version = 0;
    let mut queued_behind_rating = false;

    state().update(|s| {
        previous = s.entries.get(&release_group_id).cloned();
        was_known = s.synced || previous.is_some() || s.checked.contains(&release_group_id);
        sync_gen = s.sync_gen;
        s.saving_reviews.insert(release_group_id.clone());
        s.review_errors.remove(&release_group_id);
        s.queued_ratings.remove(&release_group_id);
        expected_version = s.bump_version(&release_group_id);

        if s.in_flight_ratings.contains(&release_group_id) {
            s.queued_reviews.insert(release_group_id.clone(), job.clone());
            queued_behind_rating = true;
        }
    });

    if !queued_behind_rating {
        spawn_review_worker(
            release_group_id,
            job,
            previous,
            expected_version,
            sync_gen,
            was_known,
        );
    }
}

fn spawn_review_worker(
    release_group_id: String,
    job: QueuedReviewJob,
    previous: Option<UserReleaseRating>,
    expected_version: u64,
    sync_gen: u64,
    was_known: bool,
) {
    Owner::detached().run(|| {
        spawn(async move {
            let mut effective_previous = previous;
            if effective_previous
                .as_ref()
                .is_none_or(|p| p.review_id.trim().is_empty())
                && (!was_known || effective_previous.is_some())
            {
                match client::lookup_existing_review(&release_group_id).await {
                    Ok(found) => {
                        if let Some(found) = found {
                            effective_previous = Some(found);
                        }
                    }
                    Err(error) => {
                        finish_review_error(&release_group_id, sync_gen, error.clone());
                        invoke_review_callback(job.callback_id, Err(error));
                        return;
                    }
                }
            }

            let request = match &job.op {
                ReviewOp::Save { text, rating } => Some(plan_review_save(
                    effective_previous.as_ref(),
                    &release_group_id,
                    text.clone(),
                    *rating,
                )),
                ReviewOp::Delete => plan_review_delete(effective_previous.as_ref()),
            };

            let Some(request) = request else {
                state().update(|s| {
                    if s.sync_gen == sync_gen {
                        s.saving_reviews.remove(&release_group_id);
                        if s.versions.get(&release_group_id).copied().unwrap_or(0)
                            == expected_version
                        {
                            s.entries.remove(&release_group_id);
                        }
                    }
                });
                invoke_review_callback(job.callback_id, Ok(()));
                return;
            };

            match client::execute_mutation(&request).await {
                Ok(created_id) => {
                    let confirmed_entry = match (&job.op, &request) {
                        (ReviewOp::Save { text, rating }, MutationRequest::CreateReview { .. }) => {
                            Some(UserReleaseRating {
                                review_id: created_id.unwrap_or_default(),
                                rating: *rating,
                                text: Some(text.clone()),
                                published_on: None,
                                positive_votes: 0,
                                negative_votes: 0,
                            })
                        }
                        (
                            ReviewOp::Save { text, rating },
                            MutationRequest::UpdateReview { review_id, .. },
                        ) => Some(UserReleaseRating {
                            review_id: review_id.clone(),
                            rating: *rating,
                            text: Some(text.clone()),
                            published_on: effective_previous
                                .as_ref()
                                .and_then(|prev| prev.published_on.clone()),
                            positive_votes: effective_previous
                                .as_ref()
                                .map_or(0, |prev| prev.positive_votes),
                            negative_votes: effective_previous
                                .as_ref()
                                .map_or(0, |prev| prev.negative_votes),
                        }),
                        _ => None,
                    };

                    catalog::invalidate_release_reviews(release_group_id.clone()).await;

                    let mut follow_up = None;
                    state().update(|s| {
                        if s.sync_gen != sync_gen {
                            return;
                        }
                        s.saving_reviews.remove(&release_group_id);
                        s.review_errors.remove(&release_group_id);
                        s.checked.insert(release_group_id.clone());
                        s.bump_community_rev(&release_group_id);

                        if let Some(queued_rating) = s.queued_ratings.remove(&release_group_id)
                            && !s.in_flight_ratings.contains(&release_group_id)
                        {
                            match confirmed_entry.as_ref() {
                                Some(entry) => {
                                    let mut optimistic = entry.clone();
                                    optimistic.rating = queued_rating;
                                    s.entries.insert(release_group_id.clone(), optimistic);
                                }
                                None => {
                                    s.entries.remove(&release_group_id);
                                }
                            }
                            s.in_flight_ratings.insert(release_group_id.clone());
                            let latest_ver = s
                                .versions
                                .get(&release_group_id)
                                .copied()
                                .unwrap_or(expected_version);
                            follow_up = Some((confirmed_entry, queued_rating, latest_ver));
                        } else if s.versions.get(&release_group_id).copied().unwrap_or(0)
                            == expected_version
                        {
                            match confirmed_entry {
                                Some(entry) => {
                                    s.entries.insert(release_group_id.clone(), entry);
                                }
                                None => {
                                    s.entries.remove(&release_group_id);
                                }
                            }
                        }
                    });

                    if let Some((saved_entry, queued_rating, latest_ver)) = follow_up {
                        spawn_rating_worker(
                            release_group_id,
                            saved_entry,
                            queued_rating,
                            latest_ver,
                            sync_gen,
                            true,
                        );
                    }
                    invoke_review_callback(job.callback_id, Ok(()));
                }
                Err(error) => {
                    finish_review_error(&release_group_id, sync_gen, error.clone());
                    invoke_review_callback(job.callback_id, Err(error));
                }
            }
        });
    });
}

fn finish_review_error(release_group_id: &str, sync_gen: u64, error: String) {
    state().update(|s| {
        if s.sync_gen == sync_gen {
            s.saving_reviews.remove(release_group_id);
            s.review_errors
                .insert(release_group_id.to_owned(), error);
        }
    });
}

fn plan_rating_mutation(
    existing: Option<&UserReleaseRating>,
    entity_id: &str,
    next_rating: Option<u8>,
) -> Option<MutationRequest> {
    match (existing, next_rating) {
        (None, Some(rating)) => Some(MutationRequest::CreateRating {
            entity_id: entity_id.to_owned(),
            rating,
        }),
        (None, None) => None,
        (Some(entry), Some(rating)) if entry.review_id.trim().is_empty() => {
            Some(MutationRequest::CreateRating {
                entity_id: entity_id.to_owned(),
                rating,
            })
        }
        (Some(entry), Some(rating)) if entry.rating == Some(rating) => None,
        (Some(entry), Some(rating)) => Some(MutationRequest::UpdateRating {
            review_id: entry.review_id.clone(),
            rating: Some(rating),
        }),
        (Some(entry), None) if entry.review_id.trim().is_empty() => None,
        (Some(entry), None) if entry.rating.is_none() => None,
        (Some(entry), None) if entry.has_text() => Some(MutationRequest::UpdateRating {
            review_id: entry.review_id.clone(),
            rating: None,
        }),
        (Some(entry), None) => Some(MutationRequest::Delete {
            review_id: entry.review_id.clone(),
        }),
    }
}

fn plan_review_save(
    existing: Option<&UserReleaseRating>,
    entity_id: &str,
    text: String,
    rating: Option<u8>,
) -> MutationRequest {
    match existing {
        Some(entry) if !entry.review_id.trim().is_empty() => MutationRequest::UpdateReview {
            review_id: entry.review_id.clone(),
            text,
            rating,
        },
        _ => MutationRequest::CreateReview {
            entity_id: entity_id.to_owned(),
            text,
            rating,
        },
    }
}

fn plan_review_delete(existing: Option<&UserReleaseRating>) -> Option<MutationRequest> {
    existing
        .filter(|entry| !entry.review_id.trim().is_empty())
        .map(|entry| MutationRequest::Delete {
            review_id: entry.review_id.clone(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_entry(review_id: &str, rating: Option<u8>, text: Option<&str>) -> UserReleaseRating {
        UserReleaseRating {
            review_id: review_id.to_owned(),
            rating,
            text: text.map(str::to_owned),
            published_on: None,
            positive_votes: 0,
            negative_votes: 0,
        }
    }

    #[test]
    fn plan_rating_mutation_covers_all_transitions_and_protects_written_reviews() {
        let rg = "b1392450-e666-3926-a536-22c65f834433";

        assert_eq!(
            plan_rating_mutation(None, rg, Some(4)),
            Some(MutationRequest::CreateRating {
                entity_id: rg.to_owned(),
                rating: 4,
            })
        );
        assert_eq!(plan_rating_mutation(None, rg, None), None);

        let rating_only = test_entry("rev-1", Some(3), None);
        assert_eq!(plan_rating_mutation(Some(&rating_only), rg, Some(3)), None);
        assert_eq!(
            plan_rating_mutation(Some(&rating_only), rg, Some(5)),
            Some(MutationRequest::UpdateRating {
                review_id: "rev-1".to_owned(),
                rating: Some(5),
            })
        );

        let written_with_rating =
            test_entry("rev-2", Some(4), Some("Great album with standout production."));
        assert_eq!(
            plan_rating_mutation(Some(&written_with_rating), rg, Some(2)),
            Some(MutationRequest::UpdateRating {
                review_id: "rev-2".to_owned(),
                rating: Some(2),
            })
        );
        assert_eq!(
            plan_rating_mutation(Some(&rating_only), rg, None),
            Some(MutationRequest::Delete {
                review_id: "rev-1".to_owned(),
            })
        );

        let clear_written = plan_rating_mutation(Some(&written_with_rating), rg, None);
        assert_eq!(
            clear_written,
            Some(MutationRequest::UpdateRating {
                review_id: "rev-2".to_owned(),
                rating: None,
            })
        );
        assert!(!matches!(clear_written, Some(MutationRequest::Delete { .. })));

        let written_no_rating = test_entry("rev-3", None, Some("Detailed notes on the album."));
        assert_eq!(
            plan_rating_mutation(Some(&written_no_rating), rg, None),
            None
        );
    }

    #[test]
    fn validate_review_text_enforces_critiquebrainz_bounds() {
        assert!(validate_review_text("").is_err());
        assert!(validate_review_text("                        ").is_err());
        assert!(validate_review_text(&"a".repeat(24)).is_err());
        assert_eq!(
            validate_review_text(&format!("  {}  ", "a".repeat(25))).unwrap(),
            "a".repeat(25)
        );
        assert_eq!(
            validate_review_text(&"b".repeat(5_000)).unwrap().len(),
            5_000
        );
        assert!(validate_review_text(&"b".repeat(5_001)).is_err());
    }

    #[test]
    fn plan_review_save_and_delete_cover_create_update_and_delete() {
        let rg = "b1392450-e666-3926-a536-22c65f834433";
        let body = "A thoughtful review body that passes length checks.".to_owned();

        assert_eq!(
            plan_review_save(None, rg, body.clone(), Some(5)),
            MutationRequest::CreateReview {
                entity_id: rg.to_owned(),
                text: body.clone(),
                rating: Some(5),
            }
        );

        let existing_rating = test_entry("rev-1", Some(4), None);
        assert_eq!(
            plan_review_save(Some(&existing_rating), rg, body.clone(), Some(4)),
            MutationRequest::UpdateReview {
                review_id: "rev-1".to_owned(),
                text: body.clone(),
                rating: Some(4),
            }
        );

        let existing_review = test_entry("rev-2", Some(3), Some("Earlier review text here."));
        assert_eq!(
            plan_review_save(Some(&existing_review), rg, body.clone(), None),
            MutationRequest::UpdateReview {
                review_id: "rev-2".to_owned(),
                text: body,
                rating: None,
            }
        );

        assert_eq!(plan_review_delete(None), None);
        assert_eq!(
            plan_review_delete(Some(&existing_review)),
            Some(MutationRequest::Delete {
                review_id: "rev-2".to_owned(),
            })
        );
    }

    #[test]
    fn optimistic_state_handles_stale_versions_rollback_and_disconnect() {
        let mut s = RatingsState::default();

        let (prev1, v1) = s.begin_mutation("rg-1", Some(3));
        assert_eq!(prev1, None);
        assert_eq!(s.entries.get("rg-1").and_then(|e| e.rating), Some(3));

        let (prev2, v2) = s.begin_mutation("rg-1", Some(5));
        assert_eq!(prev2.as_ref().and_then(|e| e.rating), Some(3));
        assert_eq!(s.entries.get("rg-1").and_then(|e| e.rating), Some(5));

        assert!(!s.finish_mutation_err("rg-1", v1, prev1, "stale error".to_owned()));
        assert_eq!(s.entries.get("rg-1").and_then(|e| e.rating), Some(5));
        assert!(s.errors.is_empty());

        assert!(s.finish_mutation_err("rg-1", v2, prev2, "Network error".to_owned()));
        assert_eq!(s.entries.get("rg-1").and_then(|e| e.rating), Some(3));
        assert_eq!(s.errors.get("rg-1").map(String::as_str), Some("Network error"));

        let (prev3, v3) = s.begin_mutation("rg-1", Some(4));
        assert!(s.finish_mutation_ok(
            "rg-1",
            v3,
            Some(test_entry(
                &prev3.map(|p| p.review_id).unwrap_or_default(),
                Some(4),
                None,
            ))
        ));
        assert_eq!(s.community_rev.get("rg-1").copied(), Some(1));
        assert!(s.errors.is_empty());

        s.sync_attempted = true;
        let gen_before = s.sync_gen;
        s.clear_for_disconnect();
        assert_eq!(s.sync_gen, gen_before + 1);
        assert!(s.entries.is_empty());
        assert!(s.checked.is_empty());
        assert!(!s.synced);
        assert!(!s.sync_attempted);
    }

    #[test]
    fn plan_rating_mutation_ignores_empty_review_id_placeholders() {
        let rg = "b1392450-e666-3926-a536-22c65f834433";
        let placeholder = test_entry("", Some(3), None);

        assert_eq!(
            plan_rating_mutation(Some(&placeholder), rg, Some(5)),
            Some(MutationRequest::CreateRating {
                entity_id: rg.to_owned(),
                rating: 5,
            })
        );
        assert_eq!(plan_rating_mutation(Some(&placeholder), rg, None), None);
    }

    #[test]
    fn truncated_sync_keeps_synced_false_and_preserves_per_release_lookup() {
        let mut s = RatingsState {
            sync_in_flight: true,
            ..Default::default()
        };
        s.apply_synced_entries(
            vec![("rg-1".to_owned(), test_entry("rev-1", Some(4), None))],
            false,
        );
        assert!(!s.synced);
        assert!(!s.sync_in_flight);
        assert!(s.checked.contains("rg-1"));
        assert!(!s.checked.contains("rg-2"));

        s.apply_synced_entries(
            vec![("rg-2".to_owned(), test_entry("rev-2", Some(5), None))],
            true,
        );
        assert!(s.synced);
    }

    #[test]
    fn queued_ratings_and_review_queue_serialize_writes_and_block_stale_results() {
        let mut s = RatingsState::default();
        let (prev1, v1) = s.begin_mutation("rg-1", Some(3));
        s.in_flight_ratings.insert("rg-1".to_owned());
        let (_prev2, v2) = s.begin_mutation("rg-1", Some(5));
        s.queued_ratings.insert("rg-1".to_owned(), Some(5));

        assert!(!s.finish_mutation_err("rg-1", v1, prev1, "stale".to_owned()));
        assert_eq!(s.queued_ratings.remove("rg-1"), Some(Some(5)));
        assert!(s.finish_mutation_ok(
            "rg-1",
            v2,
            Some(test_entry("rev-1", Some(5), None))
        ));

        // Queueing a review save while a rating is in flight bumps version and preserves serialization.
        let v_review = s.bump_version("rg-1");
        s.queued_reviews.insert(
            "rg-1".to_owned(),
            QueuedReviewJob {
                op: ReviewOp::Save {
                    text: "Detailed review body text.".to_owned(),
                    rating: Some(5),
                },
                callback_id: 99,
            },
        );
        assert!(v_review > v2);
        assert!(!s.finish_mutation_ok(
            "rg-1",
            v2,
            Some(test_entry("rev-1", Some(5), None))
        ));
    }

    #[test]
    fn report_state_tracks_in_flight_reported_own_review_and_disconnect() {
        let mut s = RatingsState::default();
        s.entries
            .insert("rg-1".to_owned(), test_entry("own-rev", Some(5), Some("My review.")));

        assert_eq!(
            s.begin_report("own-rev"),
            Err(Some("You cannot report your own review."))
        );
        assert_eq!(
            s.report_errors.get("own-rev").map(String::as_str),
            Some("You cannot report your own review.")
        );

        let gen1 = s.begin_report("other-rev").unwrap();
        assert!(s.reporting_reviews.contains("other-rev"));
        assert_eq!(s.begin_report("other-rev"), Err(None));

        s.finish_report_err("other-rev", gen1, "Rate limited".to_owned());
        assert!(!s.reporting_reviews.contains("other-rev"));
        assert_eq!(
            s.report_errors.get("other-rev").map(String::as_str),
            Some("Rate limited")
        );

        let gen2 = s.begin_report("other-rev").unwrap();
        assert!(!s.report_errors.contains_key("other-rev"));
        s.finish_report_ok("other-rev", gen2);
        assert!(s.reported_reviews.contains("other-rev"));
        assert_eq!(s.begin_report("other-rev"), Err(None));

        let stale_gen = gen2;
        s.clear_for_disconnect();
        assert!(s.reporting_reviews.is_empty());
        assert!(s.reported_reviews.is_empty());
        assert!(s.report_errors.is_empty());

        // Stale completions after disconnect are ignored.
        s.finish_report_ok("other-rev", stale_gen);
        assert!(!s.reported_reviews.contains("other-rev"));
    }
}
