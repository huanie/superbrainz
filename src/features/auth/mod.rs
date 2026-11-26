//! Session-only (in-memory) authentication for MetaBrainz services:
//! MusicBrainz (OAuth 2.0 + PKCE), CritiqueBrainz (OAuth 2.0), and ListenBrainz (User Token).

pub mod loopback;
pub mod pkce;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use nsh_core::prelude::*;
use serde::Deserialize;

use self::{
    loopback::{CallbackListener, CallbackResult, callback_port},
    pkce::{PkcePair, random_state, url_encode},
};

const USER_AGENT: &str = "SuperBrainz/0.1.0 (native app)";
const REFRESH_LEEWAY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    MusicBrainz,
    CritiqueBrainz,
    ListenBrainz,
}

impl Service {
    /// Ordered so signing into MusicBrainz first primes the browser session for CritiqueBrainz and ListenBrainz.
    pub const ALL: [Self; 3] = [Self::MusicBrainz, Self::CritiqueBrainz, Self::ListenBrainz];

    pub const fn name(self) -> &'static str {
        match self {
            Self::MusicBrainz => "MusicBrainz",
            Self::CritiqueBrainz => "CritiqueBrainz",
            Self::ListenBrainz => "ListenBrainz",
        }
    }

    pub const fn capability(self) -> &'static str {
        match self {
            Self::MusicBrainz => "Tags, ratings, collections & submissions",
            Self::CritiqueBrainz => "Write & vote on reviews",
            Self::ListenBrainz => "Scrobbling & listening history",
        }
    }

    pub const fn is_oauth(self) -> bool {
        matches!(self, Self::MusicBrainz | Self::CritiqueBrainz)
    }

    pub const fn setup_url(self) -> &'static str {
        match self {
            Self::MusicBrainz => "https://musicbrainz.org/account/applications/register",
            Self::CritiqueBrainz => "https://critiquebrainz.org/profile/applications/create",
            Self::ListenBrainz => "https://listenbrainz.org/settings/",
        }
    }

    pub const fn setup_link_label(self) -> &'static str {
        match self {
            Self::MusicBrainz => "Register OAuth app on MusicBrainz ↗",
            Self::CritiqueBrainz => "Register OAuth app on CritiqueBrainz ↗",
            Self::ListenBrainz => "Get User Token on ListenBrainz ↗",
        }
    }

    pub const fn env_var_names(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::MusicBrainz => Some(("MB_CLIENT_ID", "MB_CLIENT_SECRET")),
            Self::CritiqueBrainz => Some(("CB_CLIENT_ID", "CB_CLIENT_SECRET")),
            Self::ListenBrainz => None,
        }
    }

    /// Loads OAuth app credentials embedded into the binary at compile time via `option_env!`.
    pub fn oauth_credentials(self) -> Option<OAuthCredentials> {
        let (client_id, client_secret) = match self {
            Self::MusicBrainz => (option_env!("MB_CLIENT_ID")?, option_env!("MB_CLIENT_SECRET")?),
            Self::CritiqueBrainz => (option_env!("CB_CLIENT_ID")?, option_env!("CB_CLIENT_SECRET")?),
            Self::ListenBrainz => return None,
        };
        let creds = OAuthCredentials {
            client_id: client_id.to_owned(),
            client_secret: client_secret.to_owned(),
        };
        creds.is_complete().then_some(creds)
    }

    pub const fn callback_path(self) -> &'static str {
        match self {
            Self::MusicBrainz => "/callback/musicbrainz",
            Self::CritiqueBrainz => "/callback/critiquebrainz",
            Self::ListenBrainz => "",
        }
    }

    pub fn redirect_uri(self) -> String {
        format!("http://127.0.0.1:{}{}", callback_port(), self.callback_path())
    }

    const fn authorize_url(self) -> &'static str {
        match self {
            Self::MusicBrainz => "https://musicbrainz.org/oauth2/authorize",
            Self::CritiqueBrainz => "https://critiquebrainz.org/oauth/authorize",
            Self::ListenBrainz => "",
        }
    }

    const fn token_url(self) -> &'static str {
        match self {
            Self::MusicBrainz => "https://musicbrainz.org/oauth2/token",
            Self::CritiqueBrainz => "https://critiquebrainz.org/ws/1/oauth/token",
            Self::ListenBrainz => "",
        }
    }

    const fn scopes(self) -> &'static str {
        match self {
            Self::MusicBrainz => "profile tag rating collection submit_isrc submit_barcode",
            Self::CritiqueBrainz => "review vote user",
            Self::ListenBrainz => "",
        }
    }
}

/// In-memory OAuth or User Token session. Never persisted to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<Instant>,
    pub username: String,
}

impl SessionToken {
    pub fn is_expiring(&self) -> bool {
        self.expires_at
            .is_some_and(|exp| Instant::now() + REFRESH_LEEWAY >= exp)
    }
}

/// User-supplied OAuth app credentials kept only in memory for the current session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OAuthCredentials {
    pub client_id: String,
    pub client_secret: String,
}

impl OAuthCredentials {
    pub fn is_complete(&self) -> bool {
        !self.client_id.trim().is_empty() && !self.client_secret.trim().is_empty()
    }
}

/// Trait boundary so a future Keychain or SQLite store can replace the in-memory session store.
pub trait TokenStore: Send + Sync {
    fn get(&self, service: Service) -> Option<SessionToken>;
    fn set(&self, service: Service, token: SessionToken);
    fn remove(&self, service: Service);
}

#[derive(Default)]
pub struct InMemoryTokenStore {
    tokens: RwLock<HashMap<Service, SessionToken>>,
}

impl TokenStore for InMemoryTokenStore {
    fn get(&self, service: Service) -> Option<SessionToken> {
        self.tokens.read().ok()?.get(&service).cloned()
    }

    fn set(&self, service: Service, token: SessionToken) {
        if let Ok(mut guard) = self.tokens.write() {
            guard.insert(service, token);
        }
    }

    fn remove(&self, service: Service) {
        if let Ok(mut guard) = self.tokens.write() {
            guard.remove(&service);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceStatus {
    Disconnected,
    WaitingForBrowser,
    Exchanging,
    Connected { username: String },
    Error(String),
}

struct PendingFlow {
    service: Service,
    listener: Option<CallbackListener>,
    task: Option<Spawned<()>>,
}

impl PendingFlow {
    fn cancel(mut self) {
        if let Some(listener) = self.listener.take() {
            listener.cancel();
        }
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }
}

#[derive(Clone)]
pub struct AuthState {
    store: Arc<dyn TokenStore>,
    statuses: HashMap<Service, ServiceStatus>,
    pending: Arc<RwLock<Option<PendingFlow>>>,
}

impl Default for AuthState {
    fn default() -> Self {
        let mut statuses = HashMap::new();
        for service in Service::ALL {
            statuses.insert(service, ServiceStatus::Disconnected);
        }
        Self {
            store: Arc::new(InMemoryTokenStore::default()),
            statuses,
            pending: Arc::new(RwLock::new(None)),
        }
    }
}

pub fn state() -> Signal<AuthState> {
    global::<AuthState>()
}

pub fn status(service: Service) -> ServiceStatus {
    state().with(|s| {
        s.statuses
            .get(&service)
            .cloned()
            .unwrap_or(ServiceStatus::Disconnected)
    })
}

pub fn connected_count() -> usize {
    state().with(|s| {
        s.statuses
            .values()
            .filter(|status| matches!(status, ServiceStatus::Connected { .. }))
            .count()
    })
}

pub fn primary_username() -> Option<String> {
    state().with(|s| {
        for service in Service::ALL {
            if let Some(ServiceStatus::Connected { username }) = s.statuses.get(&service) {
                return Some(username.clone());
            }
        }
        None
    })
}

fn set_status(service: Service, next: ServiceStatus) {
    state().update(|s| {
        s.statuses.insert(service, next);
    });
}

pub fn cancel_pending(service: Service) {
    let pending_lock = state().with_untracked(|s| Arc::clone(&s.pending));
    let mut cancelled = false;
    if let Ok(mut guard) = pending_lock.write() {
        if guard.as_ref().is_some_and(|flow| flow.service == service) {
            if let Some(flow) = guard.take() {
                flow.cancel();
                cancelled = true;
            }
        }
    }
    if cancelled {
        set_status(service, ServiceStatus::Disconnected);
    }
}

pub fn disconnect(service: Service) {
    cancel_pending(service);
    let store = state().with_untracked(|s| Arc::clone(&s.store));
    store.remove(service);
    set_status(service, ServiceStatus::Disconnected);
}

/// Builds the OAuth 2.0 authorization URL for MusicBrainz or CritiqueBrainz.
pub fn build_authorize_url(
    service: Service,
    client_id: &str,
    redirect_uri: &str,
    state_token: &str,
    pkce: Option<&PkcePair>,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}",
        service.authorize_url(),
        url_encode(client_id.trim()),
        url_encode(redirect_uri),
        url_encode(service.scopes()),
        url_encode(state_token),
    );
    if service == Service::MusicBrainz {
        url.push_str("&access_type=offline");
        if let Some(pair) = pkce {
            url.push_str("&code_challenge=");
            url.push_str(&url_encode(&pair.challenge));
            url.push_str("&code_challenge_method=S256");
        }
    }
    url
}

/// Starts the browser OAuth flow for MusicBrainz or CritiqueBrainz using a temporary loopback server.
pub fn start_oauth(service: Service) {
    if !service.is_oauth() {
        return;
    }
    let Some(creds) = service.oauth_credentials() else {
        let (id_var, secret_var) = service.env_var_names().unwrap_or(("", ""));
        set_status(
            service,
            ServiceStatus::Error(format!(
                "{} OAuth is not configured (set {id_var} and {secret_var}).",
                service.name()
            )),
        );
        return;
    };

    // Cancel any existing pending OAuth flow so the fixed callback port is freed immediately.
    let pending_lock = state().with_untracked(|s| Arc::clone(&s.pending));
    if let Ok(mut guard) = pending_lock.write() {
        if let Some(prev) = guard.take() {
            let prev_service = prev.service;
            prev.cancel();
            if prev_service != service {
                set_status(prev_service, ServiceStatus::Disconnected);
            }
        }
    }

    let state_token = match random_state() {
        Ok(token) => token,
        Err(error) => {
            set_status(service, ServiceStatus::Error(error.to_string()));
            return;
        }
    };
    let pkce = if service == Service::MusicBrainz {
        match PkcePair::generate() {
            Ok(pair) => Some(pair),
            Err(error) => {
                set_status(service, ServiceStatus::Error(error.to_string()));
                return;
            }
        }
    } else {
        None
    };

    let port = callback_port();
    let redirect_uri = service.redirect_uri();
    let mut listener = match loopback::start_listener(
        port,
        service.callback_path(),
        state_token.clone(),
        service.name(),
    ) {
        Ok(listener) => listener,
        Err(error) => {
            set_status(service, ServiceStatus::Error(error));
            return;
        }
    };

    let authorize_url = build_authorize_url(
        service,
        &creds.client_id,
        &redirect_uri,
        &state_token,
        pkce.as_ref(),
    );
    open_browser(&authorize_url);
    set_status(service, ServiceStatus::WaitingForBrowser);

    let Some(rx) = listener.take_receiver() else {
        return;
    };
    let store = state().with_untracked(|s| Arc::clone(&s.store));
    let pending_for_task = Arc::clone(&pending_lock);

    let task = spawn(async move {
        let callback = rx.await.unwrap_or(CallbackResult::Cancelled);
        match callback {
            CallbackResult::Code(code) => {
                set_status(service, ServiceStatus::Exchanging);
                match exchange_code(
                    service,
                    &creds,
                    &redirect_uri,
                    &code,
                    pkce.as_ref().map(|p| p.verifier.as_str()),
                )
                .await
                {
                    Ok(token) => {
                        let username = token.username.clone();
                        store.set(service, token);
                        set_status(service, ServiceStatus::Connected { username });
                    }
                    Err(error) => {
                        set_status(service, ServiceStatus::Error(error));
                    }
                }
            }
            CallbackResult::Denied(reason) => {
                set_status(
                    service,
                    ServiceStatus::Error(format!("Authorization denied: {reason}")),
                );
            }
            CallbackResult::TimedOut => {
                set_status(
                    service,
                    ServiceStatus::Error("Sign-in timed out. Please try again.".to_owned()),
                );
            }
            CallbackResult::Failed(reason) => {
                set_status(service, ServiceStatus::Error(reason));
            }
            CallbackResult::Cancelled => {
                set_status(service, ServiceStatus::Disconnected);
            }
        }

        if let Ok(mut guard) = pending_for_task.write() {
            if guard.as_ref().is_some_and(|flow| flow.service == service) {
                *guard = None;
            }
        }
    });

    if let Ok(mut guard) = pending_lock.write() {
        *guard = Some(PendingFlow {
            service,
            listener: Some(listener),
            task: Some(task),
        });
    }
}

/// Validates a ListenBrainz User Token and stores it in memory for the current session.
pub fn connect_listenbrainz(raw_token: String) {
    let token = raw_token.trim().to_owned();
    if token.is_empty() {
        set_status(
            Service::ListenBrainz,
            ServiceStatus::Error("Paste your ListenBrainz User Token first.".to_owned()),
        );
        return;
    }

    set_status(Service::ListenBrainz, ServiceStatus::Exchanging);
    let store = state().with_untracked(|s| Arc::clone(&s.store));

    let _ = spawn(async move {
        match validate_listenbrainz_token(&token).await {
            Ok(username) => {
                store.set(
                    Service::ListenBrainz,
                    SessionToken {
                        access_token: token,
                        refresh_token: None,
                        expires_at: None,
                        username: username.clone(),
                    },
                );
                set_status(Service::ListenBrainz, ServiceStatus::Connected { username });
            }
            Err(error) => {
                set_status(Service::ListenBrainz, ServiceStatus::Error(error));
            }
        }
    });
}

/// Returns a valid in-memory access token, refreshing it automatically if expired.
#[allow(dead_code)]
pub async fn valid_access_token(service: Service) -> Result<String, String> {
    let store = state().with_untracked(|s| Arc::clone(&s.store));
    let current = store
        .get(service)
        .ok_or_else(|| format!("Not connected to {}.", service.name()))?;

    if !current.is_expiring() {
        return Ok(current.access_token);
    }

    let refresh = current.refresh_token.clone().ok_or_else(|| {
        format!(
            "{} session expired. Please reconnect.",
            service.name()
        )
    })?;
    let creds = service.oauth_credentials().ok_or_else(|| {
        format!(
            "{} OAuth credentials are not configured.",
            service.name()
        )
    })?;

    let refreshed = refresh_oauth_token(service, &creds, &refresh, &current.username).await?;
    let access = refreshed.access_token.clone();
    store.set(service, refreshed);
    Ok(access)
}

fn open_browser(url: &str) {
    let _ = nsh_core::prelude::open_url(url);
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into()
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct MusicBrainzUserInfo {
    sub: String,
}

#[derive(Deserialize)]
struct CritiqueBrainzUserMe {
    #[serde(default)]
    musicbrainz_username: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct ListenBrainzValidateResponse {
    valid: bool,
    #[serde(default)]
    user_name: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

async fn exchange_code(
    service: Service,
    creds: &OAuthCredentials,
    redirect_uri: &str,
    code: &str,
    code_verifier: Option<&str>,
) -> Result<SessionToken, String> {
    let client_id = creds.client_id.trim().to_owned();
    let client_secret = creds.client_secret.trim().to_owned();
    let redirect_uri = redirect_uri.to_owned();
    let code = code.to_owned();
    let code_verifier = code_verifier.map(str::to_owned);

    background(async move {
        let agent = http_agent();
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
        ];
        if let Some(verifier) = code_verifier.as_deref() {
            form.push(("code_verifier", verifier));
        }

        let mut response = agent
            .post(service.token_url())
            .send_form(form)
            .map_err(|error| format!("Token request failed: {error}"))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.body_mut().read_to_string().unwrap_or_default();
            return Err(format!(
                "{} token exchange failed ({status}): {}",
                service.name(),
                body.trim()
            ));
        }

        let payload: OAuthTokenResponse = response
            .body_mut()
            .read_json()
            .map_err(|error| format!("Invalid token response: {error}"))?;

        let username = fetch_username(&agent, service, &payload.access_token)
            .unwrap_or_else(|_| service.name().to_owned());

        Ok(SessionToken {
            access_token: payload.access_token,
            refresh_token: payload.refresh_token,
            expires_at: payload
                .expires_in
                .map(|secs| Instant::now() + Duration::from_secs(secs)),
            username,
        })
    })
    .await
    .map_err(|_| "Token request task failed.".to_owned())?
}

async fn refresh_oauth_token(
    service: Service,
    creds: &OAuthCredentials,
    refresh_token: &str,
    username: &str,
) -> Result<SessionToken, String> {
    let client_id = creds.client_id.trim().to_owned();
    let client_secret = creds.client_secret.trim().to_owned();
    let refresh_token = refresh_token.to_owned();
    let username = username.to_owned();

    background(async move {
        let agent = http_agent();
        let redirect_uri = service.redirect_uri();
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
        ];

        let mut response = agent
            .post(service.token_url())
            .send_form(form)
            .map_err(|error| format!("Token refresh failed: {error}"))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "{} token refresh failed ({status}). Please reconnect.",
                service.name(),
            ));
        }

        let payload: OAuthTokenResponse = response
            .body_mut()
            .read_json()
            .map_err(|error| format!("Invalid refresh response: {error}"))?;

        Ok(SessionToken {
            access_token: payload.access_token,
            refresh_token: payload.refresh_token.or(Some(refresh_token)),
            expires_at: payload
                .expires_in
                .map(|secs| Instant::now() + Duration::from_secs(secs)),
            username,
        })
    })
    .await
    .map_err(|_| "Token refresh task failed.".to_owned())?
}

fn fetch_username(
    agent: &ureq::Agent,
    service: Service,
    access_token: &str,
) -> Result<String, String> {
    match service {
        Service::MusicBrainz => {
            let mut response = agent
                .get("https://musicbrainz.org/oauth2/userinfo")
                .header("Authorization", &format!("Bearer {access_token}"))
                .call()
                .map_err(|error| error.to_string())?;
            if !response.status().is_success() {
                return Err(format!("HTTP {}", response.status()));
            }
            let info: MusicBrainzUserInfo = response
                .body_mut()
                .read_json()
                .map_err(|error| error.to_string())?;
            Ok(info.sub)
        }
        Service::CritiqueBrainz => {
            let mut response = agent
                .get("https://critiquebrainz.org/ws/1/user/me")
                .header("Authorization", &format!("Bearer {access_token}"))
                .call()
                .map_err(|error| error.to_string())?;
            if !response.status().is_success() {
                return Err(format!("HTTP {}", response.status()));
            }
            let info: CritiqueBrainzUserMe = response
                .body_mut()
                .read_json()
                .map_err(|error| error.to_string())?;
            Ok(info
                .musicbrainz_username
                .or(info.display_name)
                .unwrap_or_else(|| "Connected".to_owned()))
        }
        Service::ListenBrainz => Ok("Connected".to_owned()),
    }
}

async fn validate_listenbrainz_token(token: &str) -> Result<String, String> {
    let token = token.to_owned();
    background(async move {
        let agent = http_agent();
        let mut response = agent
            .get("https://api.listenbrainz.org/1/validate-token")
            .header("Authorization", &format!("Token {token}"))
            .call()
            .map_err(|error| format!("Could not reach ListenBrainz: {error}"))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!("ListenBrainz rejected the token ({status})."));
        }

        let payload: ListenBrainzValidateResponse = response
            .body_mut()
            .read_json()
            .map_err(|error| format!("Invalid ListenBrainz response: {error}"))?;

        if !payload.valid {
            return Err(payload
                .message
                .unwrap_or_else(|| "ListenBrainz token is invalid.".to_owned()));
        }

        Ok(payload
            .user_name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Connected".to_owned()))
    })
    .await
    .map_err(|_| "ListenBrainz validation task failed.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_includes_pkce_and_offline_for_musicbrainz() {
        let pkce = PkcePair {
            verifier: "ver".to_owned(),
            challenge: "chal-123".to_owned(),
        };
        let url = build_authorize_url(
            Service::MusicBrainz,
            "my-client",
            "http://127.0.0.1:43821/callback/musicbrainz",
            "st-9",
            Some(&pkce),
        );
        assert!(url.starts_with("https://musicbrainz.org/oauth2/authorize?"));
        assert!(url.contains("client_id=my-client"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("code_challenge=chal-123"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("state=st-9"));
    }

    #[test]
    fn authorize_url_for_critiquebrainz_uses_cb_endpoint_and_scopes() {
        let url = build_authorize_url(
            Service::CritiqueBrainz,
            "cb-client",
            "http://127.0.0.1:43821/callback/critiquebrainz",
            "st-cb",
            None,
        );
        assert!(url.starts_with("https://critiquebrainz.org/oauth/authorize?"));
        assert!(url.contains("scope=review%20vote%20user"));
        assert!(!url.contains("code_challenge="));
    }
}
