//! Authentication for MetaBrainz services:
//! MusicBrainz (OAuth 2.0 + PKCE), CritiqueBrainz (OAuth 2.0), and ListenBrainz (User Token),
//! persisted in the OS Keychain / Credential Manager across restarts.

pub mod loopback;
pub mod pkce;
pub mod store;

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

pub use self::store::SessionToken;
use self::{
    loopback::{CallbackListener, CallbackResult, callback_port},
    pkce::{PkcePair, random_state},
};
use crate::features::shared_http_agent;

const REFRESH_LEEWAY_SECS: i64 = 300;

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

    pub const fn env_var_names(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::MusicBrainz => Some(("MB_CLIENT_ID", "MB_CLIENT_SECRET")),
            Self::CritiqueBrainz => Some(("CB_CLIENT_ID", "CB_CLIENT_SECRET")),
            Self::ListenBrainz => None,
        }
    }

    /// Loads OAuth app credentials from build-time env (populated from `.env` by `build.rs` when present).
    pub fn oauth_credentials(self) -> Option<OAuthCredentials> {
        #[cfg(test)]
        if self.is_oauth()
            && TEST_TOKEN_URL_OVERRIDE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
        {
            return Some(OAuthCredentials {
                client_id: "test-client-id".to_owned(),
                client_secret: "test-client-secret".to_owned(),
            });
        }
        let (client_id, client_secret) = match self {
            Self::MusicBrainz => (
                option_env!("MB_CLIENT_ID")?,
                option_env!("MB_CLIENT_SECRET")?,
            ),
            Self::CritiqueBrainz => (
                option_env!("CB_CLIENT_ID")?,
                option_env!("CB_CLIENT_SECRET")?,
            ),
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
    generation: u64,
    listener: Option<CallbackListener>,
    task: Option<Spawned<()>>,
}

impl PendingFlow {
    fn cancel_task(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }
}

struct PendingListenBrainz {
    generation: u64,
    task: Option<Spawned<()>>,
}

impl PendingListenBrainz {
    fn cancel(mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }
}

type RefreshWatchRx = watch::Receiver<Option<Result<SessionToken, String>>>;

struct ActiveRefresh {
    generation: u64,
    task: Option<Spawned<()>>,
    rx: RefreshWatchRx,
}

#[derive(Default)]
struct PendingState {
    next_gen: u64,
    restore_started: bool,
    service_gen: HashMap<Service, u64>,
    refreshes: HashMap<Service, ActiveRefresh>,
    oauth: Option<PendingFlow>,
    retiring_listener: Option<CallbackListener>,
    listenbrainz: Option<PendingListenBrainz>,
}

impl PendingState {
    fn next_generation(&mut self) -> u64 {
        self.next_gen += 1;
        self.next_gen
    }

    fn service_gen(&self, service: Service) -> u64 {
        self.service_gen.get(&service).copied().unwrap_or(0)
    }

    fn bump_service_gen(&mut self, service: Service) -> u64 {
        if let Some(mut active) = self.refreshes.remove(&service)
            && let Some(task) = active.task.take()
        {
            task.cancel();
        }
        let next = self.service_gen(service) + 1;
        self.service_gen.insert(service, next);
        next
    }

    fn retire_listener(&mut self, listener: CallbackListener) {
        listener.cancel();
        if let Some(previous) = self.retiring_listener.replace(listener) {
            previous.cancel();
        }
    }

    fn take_retiring_listeners(&mut self) -> Vec<CallbackListener> {
        self.retiring_listener.take().into_iter().collect()
    }

    fn is_oauth_current(&self, service: Service, generation: u64) -> bool {
        self.oauth
            .as_ref()
            .is_some_and(|flow| flow.service == service && flow.generation == generation)
    }

    fn is_listenbrainz_current(&self, generation: u64) -> bool {
        self.listenbrainz
            .as_ref()
            .is_some_and(|pending| pending.generation == generation)
    }

    fn cancel_service(&mut self, service: Service) -> bool {
        if service == Service::ListenBrainz {
            if let Some(pending) = self.listenbrainz.take() {
                pending.cancel();
                return true;
            }
            return false;
        }
        if self.oauth.as_ref().is_some_and(|flow| flow.service == service)
            && let Some(mut flow) = self.oauth.take()
        {
            flow.cancel_task();
            if let Some(listener) = flow.listener.take() {
                self.retire_listener(listener);
            }
            return true;
        }
        false
    }
}

#[derive(Clone)]
pub struct AuthState {
    tokens: HashMap<Service, SessionToken>,
    statuses: HashMap<Service, ServiceStatus>,
    pending: Rc<RefCell<PendingState>>,
}

impl Default for AuthState {
    fn default() -> Self {
        let mut statuses = HashMap::new();
        for service in Service::ALL {
            statuses.insert(service, ServiceStatus::Disconnected);
        }
        Self {
            tokens: HashMap::new(),
            statuses,
            pending: Rc::new(RefCell::new(PendingState::default())),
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

pub fn is_connected(service: Service) -> bool {
    matches!(status(service), ServiceStatus::Connected { .. })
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
                let trimmed = username.trim();
                if !trimmed.is_empty() && trimmed != "Connected" {
                    return Some(trimmed.to_owned());
                }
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
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let cancelled = pending_lock.borrow_mut().cancel_service(service);
    if cancelled {
        set_status(service, ServiceStatus::Disconnected);
    }
}

pub fn disconnect(service: Service) {
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    {
        let mut guard = pending_lock.borrow_mut();
        guard.bump_service_gen(service);
        guard.cancel_service(service);
    }
    state().update(|s| {
        s.tokens.remove(&service);
        s.statuses.insert(service, ServiceStatus::Disconnected);
    });
    persist_sessions();
}

fn save_token(service: Service, token: SessionToken) {
    let username = token.username.clone();
    state().update(|s| {
        s.tokens.insert(service, token);
        s.statuses
            .insert(service, ServiceStatus::Connected { username });
    });
    persist_sessions();
}

fn persist_sessions() {
    #[cfg(test)]
    if TEST_TOKEN_URL_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
    {
        return;
    }

    let seq = store::next_save_seq();
    let snapshot = state().with_untracked(|s| s.tokens.clone());
    Owner::detached().run(|| {
        spawn(async move {
            let result = blocking(move || store::save(&snapshot, seq))
                .await
                .map_err(|_| "Keychain persist task failed.".to_owned())
                .and_then(|res| res);
            if let Err(error) = result {
                log::warn!("failed to save sessions: {error}");
            }
        });
    });
}

fn is_service_gen(lock: &Rc<RefCell<PendingState>>, service: Service, expected: u64) -> bool {
    lock.borrow().service_gen(service) == expected
}

/// Restores saved sessions from the OS Keychain off the UI thread and refreshes expired OAuth tokens.
pub fn restore_sessions() {
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    {
        let mut guard = pending_lock.borrow_mut();
        if guard.restore_started {
            return;
        }
        guard.restore_started = true;
    }

    Owner::detached().run(|| {
        spawn(async move {
            let loaded = blocking(store::load)
                .await
                .map_err(|_| "Keychain load task failed.".to_owned())
                .and_then(|res| res);

            let sessions = match loaded {
                Ok(sessions) => sessions,
                Err(error) => {
                    log::warn!("failed to load saved sessions: {error}");
                    return;
                }
            };

            let now_unix = store::unix_now();
            for (service, token) in sessions {
                if !is_service_gen(&pending_lock, service, 0) {
                    continue;
                }
                let username = token.username.clone();
                let needs_refresh = service.is_oauth()
                    && token.is_expired_or_expiring(now_unix, REFRESH_LEEWAY_SECS);
                if needs_refresh {
                    let _ = ensure_refresh_rx(service, token.clone(), &pending_lock, 0);
                }
                state().update(|s| {
                    s.tokens.insert(service, token);
                    s.statuses
                        .insert(service, ServiceStatus::Connected { username });
                });
            }
        });
    });
}

/// Builds the OAuth 2.0 authorization URL for MusicBrainz or CritiqueBrainz.
pub fn build_authorize_url(
    service: Service,
    client_id: &str,
    redirect_uri: &str,
    state_token: &str,
    pkce: Option<&PkcePair>,
) -> String {
    let mut url = url::Url::parse(service.authorize_url()).expect("valid static authorize URL");
    {
        let mut pairs = url.query_pairs_mut();
        pairs
            .append_pair("response_type", "code")
            .append_pair("client_id", client_id.trim())
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", service.scopes())
            .append_pair("state", state_token);
        if service == Service::MusicBrainz {
            pairs
                .append_pair("access_type", "offline")
                .append_pair("approval_prompt", "force");
            if let Some(pair) = pkce {
                pairs
                    .append_pair("code_challenge", &pair.challenge)
                    .append_pair("code_challenge_method", "S256");
            }
        }
    }
    url.into()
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

    // Cancel any existing or retiring OAuth listener and wait for its thread off the UI thread
    // before rebinding the fixed callback port.
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let (generation, retiring_listeners, prev_service) = {
        let mut guard = pending_lock.borrow_mut();
        let mut retiring = guard.take_retiring_listeners();
        let mut prev_service = None;
        if let Some(mut prev) = guard.oauth.take() {
            prev.cancel_task();
            if let Some(listener) = prev.listener.take() {
                retiring.push(listener);
            }
            if prev.service != service {
                prev_service = Some(prev.service);
            }
        }
        let generation = guard.next_generation();
        guard.bump_service_gen(service);
        guard.oauth = Some(PendingFlow {
            service,
            generation,
            listener: None,
            task: None,
        });
        (generation, retiring, prev_service)
    };
    if let Some(prev_service) = prev_service {
        set_status(prev_service, ServiceStatus::Disconnected);
    }

    let abort_setup = |retiring_listeners: Vec<CallbackListener>, error: anyhow::Error| {
        let mut guard = pending_lock.borrow_mut();
        if guard.is_oauth_current(service, generation) {
            guard.oauth = None;
        }
        for listener in retiring_listeners {
            guard.retire_listener(listener);
        }
        drop(guard);
        set_status(service, ServiceStatus::Error(error.to_string()));
    };

    let state_token = match random_state() {
        Ok(token) => token,
        Err(error) => {
            abort_setup(retiring_listeners, error);
            return;
        }
    };
    let pkce = if service == Service::MusicBrainz {
        match PkcePair::generate() {
            Ok(pair) => Some(pair),
            Err(error) => {
                abort_setup(retiring_listeners, error);
                return;
            }
        }
    } else {
        None
    };

    let port = callback_port();
    let redirect_uri = service.redirect_uri();
    let authorize_url = build_authorize_url(
        service,
        &creds.client_id,
        &redirect_uri,
        &state_token,
        pkce.as_ref(),
    );
    set_status(service, ServiceStatus::WaitingForBrowser);

    let pending_for_task = Rc::clone(&pending_lock);

    let is_current = move |lock: &Rc<RefCell<PendingState>>| {
        lock.borrow().is_oauth_current(service, generation)
    };

    let task = Owner::detached().run(|| {
        spawn(async move {
            let bind_result = blocking(move || {
                for old in retiring_listeners {
                    old.cancel_and_wait();
                }
                loopback::start_listener(port, service.callback_path(), state_token, service.name())
            })
            .await
            .map_err(|_| "Callback listener task failed.".to_owned())
            .and_then(|res| res);

            if !is_current(&pending_for_task) {
                if let Ok(listener) = bind_result {
                    pending_for_task.borrow_mut().retire_listener(listener);
                }
                return;
            }

            let mut listener = match bind_result {
                Ok(listener) => listener,
                Err(error) => {
                    {
                        let mut guard = pending_for_task.borrow_mut();
                        if guard.is_oauth_current(service, generation) {
                            guard.oauth = None;
                        }
                    }
                    set_status(service, ServiceStatus::Error(error));
                    return;
                }
            };

            let Some(rx) = listener.take_receiver() else {
                pending_for_task.borrow_mut().retire_listener(listener);
                return;
            };
            {
                let mut guard = pending_for_task.borrow_mut();
                if let Some(flow) = guard
                    .oauth
                    .as_mut()
                    .filter(|flow| flow.service == service && flow.generation == generation)
                {
                    flow.listener = Some(listener);
                } else {
                    guard.retire_listener(listener);
                    return;
                }
            }

            if !nsh_core::prelude::open_url(&authorize_url).await {
                let was_current = {
                    let mut guard = pending_for_task.borrow_mut();
                    if guard.is_oauth_current(service, generation) {
                        if let Some(mut flow) = guard.oauth.take()
                            && let Some(listener) = flow.listener.take()
                        {
                            guard.retire_listener(listener);
                        }
                        true
                    } else {
                        false
                    }
                };
                if was_current {
                    set_status(
                        service,
                        ServiceStatus::Error("Could not open your browser for sign-in.".to_owned()),
                    );
                }
                return;
            }

            let callback = rx.await.unwrap_or(CallbackResult::Cancelled);
            if !is_current(&pending_for_task) {
                return;
            }

            match callback {
                CallbackResult::Code(code) => {
                    set_status(service, ServiceStatus::Exchanging);
                    let exchange = exchange_code(
                        service,
                        &creds,
                        &redirect_uri,
                        &code,
                        pkce.as_ref().map(|p| p.verifier.as_str()),
                    )
                    .await;
                    if !is_current(&pending_for_task) {
                        return;
                    }
                    match exchange {
                        Ok(token) => save_token(service, token),
                        Err(error) => set_status(service, ServiceStatus::Error(error)),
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

            let mut guard = pending_for_task.borrow_mut();
            if guard.is_oauth_current(service, generation) {
                guard.oauth = None;
            }
        })
    });

    let mut guard = pending_lock.borrow_mut();
    if let Some(flow) = guard
        .oauth
        .as_mut()
        .filter(|flow| flow.service == service && flow.generation == generation)
    {
        flow.task = Some(task);
    } else {
        task.cancel();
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

    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let generation = {
        let mut guard = pending_lock.borrow_mut();
        if let Some(prev) = guard.listenbrainz.take() {
            prev.cancel();
        }
        let generation = guard.next_generation();
        guard.bump_service_gen(Service::ListenBrainz);
        guard.listenbrainz = Some(PendingListenBrainz {
            generation,
            task: None,
        });
        generation
    };

    set_status(Service::ListenBrainz, ServiceStatus::Exchanging);
    let pending_for_task = Rc::clone(&pending_lock);

    let task = Owner::detached().run(|| {
        spawn(async move {
            let result = validate_listenbrainz_token(&token).await;
            let still_current = {
                let mut guard = pending_for_task.borrow_mut();
                if guard.is_listenbrainz_current(generation) {
                    guard.listenbrainz = None;
                    true
                } else {
                    false
                }
            };
            if !still_current {
                return;
            }
            match result {
                Ok(username) => save_token(
                    Service::ListenBrainz,
                    SessionToken {
                        access_token: token,
                        refresh_token: None,
                        expires_at_unix: None,
                        username,
                        user_id: None,
                    },
                ),
                Err(error) => set_status(Service::ListenBrainz, ServiceStatus::Error(error)),
            }
        })
    });

    let mut guard = pending_lock.borrow_mut();
    if let Some(pending) = guard
        .listenbrainz
        .as_mut()
        .filter(|pending| pending.generation == generation)
    {
        pending.task = Some(task);
    } else {
        task.cancel();
    }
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
struct CritiqueBrainzUser {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    musicbrainz_username: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct CritiqueBrainzUserMeResponse {
    #[serde(default)]
    user: Option<CritiqueBrainzUser>,
    #[serde(flatten)]
    flat: CritiqueBrainzUser,
}

fn parse_critiquebrainz_user_me(body: &str) -> Result<(String, Option<String>), String> {
    let payload: CritiqueBrainzUserMeResponse =
        serde_json::from_str(body).map_err(|error| error.to_string())?;
    let user = payload.user.unwrap_or(payload.flat);
    let user_id = user
        .id
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty());
    let username = user
        .musicbrainz_username
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            user.display_name
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_default();
    Ok((username, user_id))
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

    blocking(move || {
        let agent = shared_http_agent();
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

        let (username, user_id) = match fetch_user_identity(agent, service, &payload.access_token)
        {
            Ok(identity) => identity,
            Err(error) => {
                log::warn!("failed to fetch {} profile during sign-in: {error}", service.name());
                (String::new(), None)
            }
        };

        let refresh_token = payload.refresh_token.filter(|t| !t.trim().is_empty());
        if service.is_oauth() && refresh_token.is_none() {
            log::warn!("{} token exchange did not return a refresh token.", service.name());
        }

        Ok(SessionToken {
            access_token: payload.access_token,
            refresh_token,
            expires_at_unix: payload
                .expires_in
                .map(|secs| store::unix_now().saturating_add(secs as i64)),
            username,
            user_id,
        })
    })
    .await
    .map_err(|_| "Token request task failed.".to_owned())?
}

#[derive(Debug, PartialEq, Eq)]
enum RefreshError {
    Revoked(String),
    Transient(String),
}

fn classify_refresh_status(status: u16, body: &str, service_name: &str) -> RefreshError {
    let message = format!("{service_name} token refresh failed ({status}): {}", body.trim());
    if matches!(status, 400 | 401) {
        RefreshError::Revoked(message)
    } else {
        RefreshError::Transient(message)
    }
}

fn merge_refreshed_token(
    existing: &SessionToken,
    payload: OAuthTokenResponse,
    now_unix: i64,
) -> SessionToken {
    let refresh_token = payload
        .refresh_token
        .filter(|value| !value.trim().is_empty())
        .or_else(|| existing.refresh_token.clone());
    SessionToken {
        access_token: payload.access_token,
        refresh_token,
        expires_at_unix: payload
            .expires_in
            .map(|secs| now_unix.saturating_add(secs as i64)),
        username: existing.username.clone(),
        user_id: existing.user_id.clone(),
    }
}

#[cfg(test)]
static TEST_TOKEN_URL_OVERRIDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn refresh_token_url(service: Service) -> String {
    #[cfg(test)]
    if let Some(url) = TEST_TOKEN_URL_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return url;
    }
    service.token_url().to_owned()
}

async fn refresh_token_request(
    service: Service,
    creds: &OAuthCredentials,
    refresh_token: &str,
) -> Result<OAuthTokenResponse, RefreshError> {
    let client_id = creds.client_id.trim().to_owned();
    let client_secret = creds.client_secret.trim().to_owned();
    let refresh_token = refresh_token.to_owned();
    let redirect_uri = (service == Service::CritiqueBrainz).then(|| service.redirect_uri());
    let token_url = refresh_token_url(service);

    blocking(move || {
        let agent = shared_http_agent();
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
        ];
        if let Some(uri) = redirect_uri.as_deref() {
            form.push(("redirect_uri", uri));
        }

        let mut response = agent
            .post(&token_url)
            .send_form(form)
            .map_err(|error| RefreshError::Transient(format!("Token refresh request failed: {error}")))?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let body = response.body_mut().read_to_string().unwrap_or_default();
            return Err(classify_refresh_status(status, &body, service.name()));
        }

        response
            .body_mut()
            .read_json::<OAuthTokenResponse>()
            .map_err(|error| RefreshError::Transient(format!("Invalid refresh response: {error}")))
    })
    .await
    .map_err(|_| RefreshError::Transient("Token refresh task failed.".to_owned()))?
}

async fn refresh_session_token(
    service: Service,
    existing: SessionToken,
    pending_lock: &Rc<RefCell<PendingState>>,
    expected_gen: u64,
) -> Result<SessionToken, String> {
    let outcome = match existing.refresh_token.as_deref().filter(|t| !t.trim().is_empty()) {
        None => Err(RefreshError::Revoked(format!(
            "{} session has no refresh token.",
            service.name()
        ))),
        Some(refresh_token) => match service.oauth_credentials() {
            None => Err(RefreshError::Transient(format!(
                "{} OAuth credentials are not configured.",
                service.name()
            ))),
            Some(creds) => refresh_token_request(service, &creds, refresh_token).await,
        },
    };

    if !is_service_gen(pending_lock, service, expected_gen) {
        return Err(format!("{} session changed.", service.name()));
    }

    match outcome {
        Ok(payload) => {
            let next = merge_refreshed_token(&existing, payload, store::unix_now());
            save_token(service, next.clone());
            Ok(next)
        }
        Err(RefreshError::Revoked(reason)) => {
            log::warn!("{reason}");
            state().update(|s| {
                s.tokens.remove(&service);
                s.statuses.insert(
                    service,
                    ServiceStatus::Error("Session expired. Connect again to continue.".to_owned()),
                );
            });
            persist_sessions();
            Err("Session expired. Connect again to continue.".to_owned())
        }
        Err(RefreshError::Transient(reason)) => {
            log::warn!(
                "keeping cached {} session after transient refresh error: {reason}",
                service.name()
            );
            Err(reason)
        }
    }
}

fn ensure_refresh_rx(
    service: Service,
    existing: SessionToken,
    pending_lock: &Rc<RefCell<PendingState>>,
    expected_gen: u64,
) -> Result<RefreshWatchRx, String> {
    {
        let guard = pending_lock.borrow();
        if guard.service_gen(service) != expected_gen {
            return Err(format!("{} session changed.", service.name()));
        }
        if let Some(active) = guard.refreshes.get(&service)
            && active.generation == expected_gen
        {
            return Ok(active.rx.clone());
        }
    }

    let (tx, rx) = watch::channel(None);
    let pending_for_task = Rc::clone(pending_lock);
    let task = Owner::detached().run(|| {
        spawn(async move {
            let result =
                refresh_session_token(service, existing, &pending_for_task, expected_gen).await;
            let _ = tx.send(Some(result));
            let mut guard = pending_for_task.borrow_mut();
            if guard
                .refreshes
                .get(&service)
                .is_some_and(|active| active.generation == expected_gen)
            {
                guard.refreshes.remove(&service);
            }
        })
    });

    if rx.borrow().is_none() {
        let mut guard = pending_lock.borrow_mut();
        if guard.service_gen(service) == expected_gen {
            if let Some(mut previous) = guard.refreshes.insert(
                service,
                ActiveRefresh {
                    generation: expected_gen,
                    task: Some(task),
                    rx: rx.clone(),
                },
            ) && let Some(prev_task) = previous.task.take()
            {
                prev_task.cancel();
            }
        } else {
            task.cancel();
            return Err(format!("{} session changed.", service.name()));
        }
    }
    Ok(rx)
}

async fn shared_refresh_token(
    service: Service,
    existing: SessionToken,
    pending_lock: &Rc<RefCell<PendingState>>,
    expected_gen: u64,
) -> Result<SessionToken, String> {
    let mut rx = ensure_refresh_rx(service, existing, pending_lock, expected_gen)?;
    if let Some(result) = rx.borrow().as_ref() {
        return result.clone();
    }
    match rx.wait_for(Option::is_some).await {
        Ok(guard) => guard
            .as_ref()
            .cloned()
            .unwrap_or_else(|| Err(format!("{} session changed.", service.name()))),
        Err(_) => Err(format!("{} session changed.", service.name())),
    }
}

/// Returns a valid access token for `service`, refreshing OAuth tokens when expired or expiring soon.
pub async fn bearer_token(service: Service) -> Result<String, String> {
    let existing = state().with_untracked(|s| s.tokens.get(&service).cloned());
    let Some(token) = existing else {
        return Err(format!("Connect {} first.", service.name()));
    };
    if !service.is_oauth() || !token.is_expired_or_expiring(store::unix_now(), REFRESH_LEEWAY_SECS)
    {
        return Ok(token.access_token);
    }
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let expected_gen = pending_lock.borrow().service_gen(service);
    shared_refresh_token(service, token, &pending_lock, expected_gen)
        .await
        .map(|next| next.access_token)
}

/// Forces one OAuth token refresh for `service` after an upstream `401 Unauthorized`.
pub async fn force_refresh_token(service: Service) -> Result<String, String> {
    let existing = state().with_untracked(|s| s.tokens.get(&service).cloned());
    let Some(token) = existing else {
        return Err(format!("Connect {} first.", service.name()));
    };
    if !service.is_oauth() {
        return Ok(token.access_token);
    }
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let expected_gen = pending_lock.borrow().service_gen(service);
    shared_refresh_token(service, token, &pending_lock, expected_gen)
        .await
        .map(|next| next.access_token)
}

enum ProfileFetchError {
    Unauthorized,
    Message(String),
}

impl ProfileFetchError {
    fn into_message(self) -> String {
        match self {
            Self::Unauthorized => "HTTP 401 Unauthorized".to_owned(),
            Self::Message(msg) => msg,
        }
    }
}

fn fetch_critiquebrainz_identity(
    agent: &ureq::Agent,
    access_token: &str,
) -> Result<(String, Option<String>), ProfileFetchError> {
    let mut response = agent
        .get("https://critiquebrainz.org/ws/1/user/me")
        .header("Authorization", &format!("Bearer {access_token}"))
        .call()
        .map_err(|error| ProfileFetchError::Message(error.to_string()))?;
    let status = response.status();
    if status.as_u16() == 401 {
        return Err(ProfileFetchError::Unauthorized);
    }
    if !status.is_success() {
        return Err(ProfileFetchError::Message(format!("HTTP {status}")));
    }
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| ProfileFetchError::Message(error.to_string()))?;
    parse_critiquebrainz_user_me(&body).map_err(ProfileFetchError::Message)
}

async fn lookup_critiquebrainz_identity(
    access_token: String,
) -> Result<(String, Option<String>), ProfileFetchError> {
    blocking(move || fetch_critiquebrainz_identity(shared_http_agent(), &access_token))
        .await
        .map_err(|_| {
            ProfileFetchError::Message("CritiqueBrainz profile lookup failed.".to_owned())
        })?
}

/// Returns the CritiqueBrainz user UUID for the signed-in account, fetching `/ws/1/user/me` once if needed.
pub async fn critiquebrainz_user_id() -> Result<String, String> {
    if let Some(id) = state().with_untracked(|s| {
        s.tokens
            .get(&Service::CritiqueBrainz)
            .and_then(|t| t.user_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    }) {
        return Ok(id);
    }

    let access_token = bearer_token(Service::CritiqueBrainz).await?;
    let pending_lock = state().with_untracked(|s| Rc::clone(&s.pending));
    let expected_gen = pending_lock.borrow().service_gen(Service::CritiqueBrainz);

    let (fetched_username, fetched_id) = match lookup_critiquebrainz_identity(access_token).await {
        Ok(identity) => identity,
        Err(ProfileFetchError::Unauthorized) => {
            let refreshed = force_refresh_token(Service::CritiqueBrainz).await?;
            lookup_critiquebrainz_identity(refreshed)
                .await
                .map_err(ProfileFetchError::into_message)?
        }
        Err(ProfileFetchError::Message(msg)) => return Err(msg),
    };

    let Some(user_id) = fetched_id.filter(|id| !id.trim().is_empty()) else {
        return Err("CritiqueBrainz profile did not include a user ID.".to_owned());
    };

    if is_service_gen(&pending_lock, Service::CritiqueBrainz, expected_gen) {
        let mut updated = false;
        state().update(|s| {
            if let Some(token) = s.tokens.get_mut(&Service::CritiqueBrainz) {
                token.user_id = Some(user_id.clone());
                updated = true;
                if !fetched_username.is_empty() && token.username != fetched_username {
                    token.username = fetched_username.clone();
                    s.statuses.insert(
                        Service::CritiqueBrainz,
                        ServiceStatus::Connected {
                            username: fetched_username,
                        },
                    );
                }
            }
        });
        if updated {
            persist_sessions();
        }
    }

    Ok(user_id)
}

fn fetch_user_identity(
    agent: &ureq::Agent,
    service: Service,
    access_token: &str,
) -> Result<(String, Option<String>), String> {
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
            Ok((info.sub, None))
        }
        Service::CritiqueBrainz => {
            fetch_critiquebrainz_identity(agent, access_token).map_err(ProfileFetchError::into_message)
        }
        Service::ListenBrainz => Ok((String::new(), None)),
    }
}

async fn validate_listenbrainz_token(token: &str) -> Result<String, String> {
    let token = token.to_owned();
    blocking(move || {
        let agent = shared_http_agent();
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
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_default())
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
        let parsed = url::Url::parse(&url).unwrap();
        let params: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params.get("client_id").map(String::as_str), Some("my-client"));
        assert_eq!(params.get("access_type").map(String::as_str), Some("offline"));
        assert_eq!(params.get("approval_prompt").map(String::as_str), Some("force"));
        assert_eq!(params.get("code_challenge").map(String::as_str), Some("chal-123"));
        assert_eq!(params.get("code_challenge_method").map(String::as_str), Some("S256"));
        assert_eq!(params.get("state").map(String::as_str), Some("st-9"));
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
        let parsed = url::Url::parse(&url).unwrap();
        let params: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params.get("scope").map(String::as_str), Some("review vote user"));
        assert!(!params.contains_key("code_challenge"));
        assert!(!params.contains_key("approval_prompt"));
    }

    #[test]
    fn parse_critiquebrainz_user_me_handles_nested_and_flat_payloads() {
        let nested = r#"{
            "user": {
                "id": "cb-uuid-1",
                "musicbrainz_username": "alice",
                "display_name": "Alice"
            }
        }"#;
        assert_eq!(
            parse_critiquebrainz_user_me(nested).unwrap(),
            ("alice".to_owned(), Some("cb-uuid-1".to_owned()))
        );

        let fallback_display = r#"{
            "user": {
                "id": "cb-uuid-2",
                "musicbrainz_username": "  ",
                "display_name": "Alice Display"
            }
        }"#;
        assert_eq!(
            parse_critiquebrainz_user_me(fallback_display).unwrap(),
            ("Alice Display".to_owned(), Some("cb-uuid-2".to_owned()))
        );

        let no_username = r#"{
            "user": {
                "id": "cb-uuid-3"
            }
        }"#;
        assert_eq!(
            parse_critiquebrainz_user_me(no_username).unwrap(),
            (String::new(), Some("cb-uuid-3".to_owned()))
        );

        let flat = r#"{
            "id": "cb-uuid-4",
            "musicbrainz_username": "bob"
        }"#;
        assert_eq!(
            parse_critiquebrainz_user_me(flat).unwrap(),
            ("bob".to_owned(), Some("cb-uuid-4".to_owned()))
        );
    }

    #[test]
    fn pending_state_invalidates_stale_listenbrainz_and_oauth_generations() {
        let mut pending = PendingState::default();
        let lb_first = pending.next_generation();
        pending.listenbrainz = Some(PendingListenBrainz {
            generation: lb_first,
            task: None,
        });
        assert!(pending.is_listenbrainz_current(lb_first));

        // Cancelling (e.g. disconnect) invalidates the in-flight validation.
        assert!(pending.cancel_service(Service::ListenBrainz));
        assert!(!pending.is_listenbrainz_current(lb_first));

        // Submitting a new token supersedes the older generation.
        let lb_second = pending.next_generation();
        pending.listenbrainz = Some(PendingListenBrainz {
            generation: lb_second,
            task: None,
        });
        assert!(!pending.is_listenbrainz_current(lb_first));
        assert!(pending.is_listenbrainz_current(lb_second));

        // Starting a new OAuth flow invalidates the previous generation.
        let oauth_first = pending.next_generation();
        pending.oauth = Some(PendingFlow {
            service: Service::MusicBrainz,
            generation: oauth_first,
            listener: None,
            task: None,
        });
        assert!(pending.is_oauth_current(Service::MusicBrainz, oauth_first));
        assert!(pending.cancel_service(Service::MusicBrainz));
        assert!(!pending.is_oauth_current(Service::MusicBrainz, oauth_first));
    }

    #[test]
    fn merge_refreshed_token_preserves_or_rotates_refresh_token() {
        let existing = SessionToken {
            access_token: "old-access".to_owned(),
            refresh_token: Some("old-refresh".to_owned()),
            expires_at_unix: Some(100),
            username: "alice".to_owned(),
            user_id: Some("cb-user-1".to_owned()),
        };

        let kept = merge_refreshed_token(
            &existing,
            OAuthTokenResponse {
                access_token: "new-access-1".to_owned(),
                refresh_token: None,
                expires_in: Some(3600),
            },
            1_000,
        );
        assert_eq!(kept.access_token, "new-access-1");
        assert_eq!(kept.refresh_token.as_deref(), Some("old-refresh"));
        assert_eq!(kept.expires_at_unix, Some(4_600));
        assert_eq!(kept.username, "alice");
        assert_eq!(kept.user_id.as_deref(), Some("cb-user-1"));

        let rotated = merge_refreshed_token(
            &existing,
            OAuthTokenResponse {
                access_token: "new-access-2".to_owned(),
                refresh_token: Some("new-refresh".to_owned()),
                expires_in: Some(1800),
            },
            2_000,
        );
        assert_eq!(rotated.access_token, "new-access-2");
        assert_eq!(rotated.refresh_token.as_deref(), Some("new-refresh"));
        assert_eq!(rotated.expires_at_unix, Some(3_800));
        assert_eq!(rotated.user_id.as_deref(), Some("cb-user-1"));
    }

    #[test]
    fn classify_refresh_status_distinguishes_revoked_and_transient() {
        assert!(matches!(
            classify_refresh_status(400, "invalid_grant", "MusicBrainz"),
            RefreshError::Revoked(_)
        ));
        assert!(matches!(
            classify_refresh_status(401, "unauthorized", "CritiqueBrainz"),
            RefreshError::Revoked(_)
        ));
        assert!(matches!(
            classify_refresh_status(429, "rate limited", "MusicBrainz"),
            RefreshError::Transient(_)
        ));
        assert!(matches!(
            classify_refresh_status(503, "unavailable", "MusicBrainz"),
            RefreshError::Transient(_)
        ));
    }

    #[test]
    fn bump_service_gen_advances_generation_per_service() {
        let mut pending = PendingState::default();
        assert_eq!(pending.service_gen(Service::MusicBrainz), 0);
        assert_eq!(pending.service_gen(Service::CritiqueBrainz), 0);

        let next = pending.bump_service_gen(Service::MusicBrainz);
        assert_eq!(next, 1);
        assert_eq!(pending.service_gen(Service::MusicBrainz), 1);
        assert_eq!(pending.service_gen(Service::CritiqueBrainz), 0);
    }

    #[test]
    fn bump_service_gen_invalidates_active_refresh_and_retiring_listeners_drain() {
        let mut pending = PendingState::default();
        let (_tx, rx) = watch::channel(None);
        pending.refreshes.insert(
            Service::CritiqueBrainz,
            ActiveRefresh {
                generation: 0,
                task: None,
                rx,
            },
        );
        assert!(pending.refreshes.contains_key(&Service::CritiqueBrainz));

        let next = pending.bump_service_gen(Service::CritiqueBrainz);
        assert_eq!(next, 1);
        assert!(!pending.refreshes.contains_key(&Service::CritiqueBrainz));
        assert!(pending.take_retiring_listeners().is_empty());
    }

    #[tokio::test]
    async fn concurrent_bearer_token_calls_share_one_refresh_request() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            sync::{
                Arc, Mutex,
                atomic::{AtomicBool, AtomicUsize, Ordering},
            },
            time::{Duration, Instant},
        };

        struct TokenUrlGuard;
        impl Drop for TokenUrlGuard {
            fn drop(&mut self) {
                *TEST_TOKEN_URL_OVERRIDE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_thread = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);

        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !stop_thread.load(Ordering::SeqCst) && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        requests_thread.fetch_add(1, Ordering::SeqCst);
                        let mut buf = [0_u8; 1024];
                        let _ = stream.read(&mut buf);
                        std::thread::sleep(Duration::from_millis(60));
                        let body = r#"{"access_token":"fresh-access","refresh_token":"fresh-refresh","expires_in":3600}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        *TEST_TOKEN_URL_OVERRIDE
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(format!("http://{addr}/oauth2/token"));
        let _guard = TokenUrlGuard;

        static RESULTS: Mutex<Vec<Result<String, String>>> = Mutex::new(Vec::new());
        RESULTS.lock().unwrap().clear();

        #[component]
        fn RefreshTestRoot() -> impl IntoElement {
            state().update(|s| {
                s.tokens.insert(
                    Service::MusicBrainz,
                    SessionToken {
                        access_token: "expiring-access".to_owned(),
                        refresh_token: Some("old-refresh".to_owned()),
                        expires_at_unix: Some(store::unix_now() + 10),
                        username: "alice".to_owned(),
                        user_id: None,
                    },
                );
                s.statuses.insert(
                    Service::MusicBrainz,
                    ServiceStatus::Connected {
                        username: "alice".to_owned(),
                    },
                );
            });
            for _ in 0..2 {
                spawn(async move {
                    let res = bearer_token(Service::MusicBrainz).await;
                    RESULTS.lock().unwrap().push(res);
                });
            }
            view()
        }

        let mut core = nsh_core::Core::new(
            nsh_core::ApproxTextEngine,
            Size::new(px(100.0), px(100.0)),
        );
        core.set_task_runtime(tokio::runtime::Handle::current());
        let mut registry = Registry::new();
        registry.register::<RefreshTestRoot>();
        core.set_components(registry);
        core.mount_root(&nsh_core::element::Root::of::<RefreshTestRoot>());
        let _ = core.commit();

        let deadline = Instant::now() + Duration::from_secs(3);
        while RESULTS.lock().unwrap().len() < 2 && Instant::now() < deadline {
            core.run_component_tasks();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        stop.store(true, Ordering::SeqCst);
        let _ = server.join();

        let results = RESULTS.lock().unwrap().clone();
        assert_eq!(results.len(), 2, "both concurrent bearer_token calls must finish");
        assert_eq!(results[0].as_deref(), Ok("fresh-access"));
        assert_eq!(results[1].as_deref(), Ok("fresh-access"));
        assert_eq!(requests.load(Ordering::SeqCst), 1);
    }
}
