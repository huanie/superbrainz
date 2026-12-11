pub mod auth;
pub mod catalog;
pub mod playlists;
pub mod ratings;

use std::{
    sync::OnceLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const USER_AGENT: &str = "SuperBrainz/0.1.0 (native app)";
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

pub fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub fn is_safe_http_url(raw: &str) -> bool {
    url::Url::parse(raw.trim())
        .is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
}

pub fn shared_http_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .timeout_global(Some(HTTP_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into()
    })
}
