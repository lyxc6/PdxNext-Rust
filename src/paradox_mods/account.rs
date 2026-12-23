//! Paradox account HTTP protocol, DPAPI-backed session store and write gate.
//!
//! The protocol follows the read-only legacy `PdxAccountClient`, `PdxPassword`
//! and SDK `SessionResponse`. Login and renewal are `PUT` requests to the
//! `launcher-v2` endpoint with an explicit JSON `hawk` or `renewal` header.
//! Subsequent authenticated calls use `{"session":{"token":"..."}}`.
//!
//! No request happens during construction or [`AccountService::status`].
//! Network I/O is injected through [`Transport`]. The production transport
//! gives curl the complete request, including credentials and body, on stdin
//! rather than argv. It permits only the fixed HTTPS session endpoint and
//! never follows redirects. Errors contain stable codes, never server text,
//! email addresses, proxy credentials or tokens.
//!
//! The server trust field is preserved literally when explicitly returned.
//! `None` means no recognized server value was present; it never becomes
//! `"Full"`.
//!
//! # Concurrency and compare-and-swap
//! Login and renewal wait for the network outside the state lock and commit
//! only if the account revision and generation they started with still match.
//! Sign-out and another login advance the generation. Old leases fail, and
//! delayed results from the previous account cannot replace the current one.
//! [`AccountService::with_authorized`] holds the state lock until the SDK
//! callback returns, so switching or signing out waits for the call to end.
//! The callback must not reenter this service because its lock is held.
//!
//! These are process-local guarantees. They do not prove server acceptance,
//! prevent a second process using the same tokens, or make remote SDK writes
//! atomic with a local account switch. Callers obtain a new lease before each
//! operation and never promote an absent trust value. Renewal is a local CAS
//! whose response is validated against the same user before write-back.

use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::SettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const SESSION_ENDPOINT: &str = "https://api.paradox-interactive.com/accounts/sessions/launcher-v2";
const SALT: &str = "64DC4DC6508F4A9D823179D4D99DB4EE";
const SESSION_DIRECTORY: &str = "paradox-account";
const SESSION_FILE: &str = "pdx-session.dpapi";
const MAX_BODY: usize = 256 * 1024;
const REQUEST_TIMEOUT_SECONDS: u64 = 20;
const LIFETIME_MILLIS: u128 = 24 * 60 * 60 * 1000;

pub type AccountResult<T> = AppResult<T>;

/// One HTTP exchange handed to a [`Transport`]. Debug is always redacted.
#[derive(Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub authorization: String,
    pub body: Option<String>,
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("authorization", &"<redacted>")
            .field("body", &self.body.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body", &"<redacted>")
            .finish()
    }
}

/// Injected HTTP boundary. Tests supply a fake and never contact an account.
pub trait Transport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> AccountResult<HttpResponse>;
}

impl<T: Transport + ?Sized> Transport for Arc<T> {
    fn send(&self, request: &HttpRequest) -> AccountResult<HttpResponse> {
        self.as_ref().send(request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountErrorKind {
    InvalidInput,
    Network,
    Unauthorized,
    Server,
    Storage,
    StaleSession,
}

/// Safe to display or serialize. `code` never carries server response text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountError {
    pub kind: AccountErrorKind,
    pub code: String,
}

impl AccountError {
    fn new(kind: AccountErrorKind, code: &str) -> Self {
        Self {
            kind,
            code: code.to_string(),
        }
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.code)
    }
}

impl std::error::Error for AccountError {}

impl From<AccountError> for AppError {
    fn from(error: AccountError) -> Self {
        let kind = match error.kind {
            AccountErrorKind::InvalidInput => ErrorKind::InvalidData,
            AccountErrorKind::Network => ErrorKind::Network,
            AccountErrorKind::Server => ErrorKind::Io,
            AccountErrorKind::Unauthorized => ErrorKind::Permission,
            AccountErrorKind::Storage => ErrorKind::Path,
            AccountErrorKind::StaleSession => ErrorKind::Conflict,
        };
        AppError::new(kind, error.code)
    }
}

impl From<AppError> for AccountError {
    fn from(error: AppError) -> Self {
        let kind = match error.kind {
            ErrorKind::Network => AccountErrorKind::Network,
            ErrorKind::Io => AccountErrorKind::Server,
            ErrorKind::Conflict => AccountErrorKind::StaleSession,
            ErrorKind::Permission => AccountErrorKind::Unauthorized,
            ErrorKind::Path => AccountErrorKind::Storage,
            ErrorKind::InvalidData | ErrorKind::Unsupported | ErrorKind::NotFound => {
                AccountErrorKind::Server
            }
        };
        Self::new(kind, &error.message)
    }
}

/// Encrypted on disk as one DPAPI ciphertext. Debug omits credentials/email.
#[derive(Clone, Serialize, Deserialize)]
struct StoredSession {
    session_token: String,
    refresh_token: Option<String>,
    user_id: String,
    /// Display fallback from the login input, never used as a credential.
    email: String,
    display_name: String,
    obtained_unix_ms: u128,
    trust_level: Option<String>,
    namespace: Option<String>,
}

impl std::fmt::Debug for StoredSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoredSession")
            .field("user_id", &self.user_id)
            .field("display_name", &self.display_name)
            .field("obtained_unix_ms", &self.obtained_unix_ms)
            .field("trust_level", &self.trust_level)
            .field("namespace", &self.namespace)
            .field("has_refresh", &self.refresh_token.is_some())
            .finish_non_exhaustive()
    }
}

impl StoredSession {
    fn needs_refresh(&self, now: u128) -> bool {
        now.saturating_sub(self.obtained_unix_ms) >= LIFETIME_MILLIS
    }

    fn can_refresh(&self) -> bool {
        self.refresh_token
            .as_deref()
            .is_some_and(|token| !token.trim().is_empty())
    }
}

/// Public, credential-free view for the account page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountStatus {
    pub signed_in: bool,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    /// Display-only login identity, matching the legacy account page.
    pub email: Option<String>,
    /// Exact server value when present. Absence is `None`, never `"Full"`.
    pub trust_level: Option<String>,
    /// Local token issue time, not a server expiry timestamp.
    pub obtained_unix_ms: Option<u128>,
    pub can_refresh: bool,
    /// Conservative 24-hour local age check, not server-confirmed expiry.
    pub needs_refresh: bool,
    pub revision: u64,
    /// An unreadable stored session was treated as signed out.
    pub restore_error: Option<AccountError>,
    pub session_path: PathBuf,
}

/// Credentials authorized for an in-memory SDK handoff or write. Debug omits
/// all tokens and email. This type is deliberately not serializable.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountSnapshot {
    pub user_id: String,
    pub session_token: String,
    /// Empty when the server issued no refresh token.
    pub refresh_token: String,
    pub trust_level: Option<String>,
    /// Server-issued namespace from this session response, if any. Callers
    /// must still match it to the target game before using it.
    pub namespace: Option<String>,
    pub obtained_unix_ms: u128,
    pub revision: u64,
}

impl std::fmt::Debug for AccountSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AccountSnapshot")
            .field("user_id", &self.user_id)
            .field("trust_level", &self.trust_level)
            .field("namespace", &self.namespace)
            .field("obtained_unix_ms", &self.obtained_unix_ms)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// Opaque, process-local permission for one account revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountLease {
    revision: u64,
    generation: u64,
    user_id: String,
}

type Clock = Arc<dyn Fn() -> u128 + Send + Sync>;

struct Inner {
    data_root: PathBuf,
    state: Arc<Mutex<State>>,
    transport: Arc<dyn Transport>,
    clock: Clock,
}

#[derive(Default)]
struct State {
    session: Option<StoredSession>,
    revision: u64,
    generation: u64,
    restore_error: Option<AccountError>,
}

impl State {
    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    fn next_revision(&self) -> u64 {
        self.revision.wrapping_add(1)
    }
}

#[derive(Clone)]
pub struct AccountService(Arc<Inner>);

impl AccountService {
    /// Restore synchronously from DPAPI. Construction makes no network call.
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        let root = data_root.into();
        let transport = CurlTransport::new(root.clone());
        Self::with_transport(root, transport)
    }

    /// Inject a transport, for tests and alternate controlled environments.
    pub fn with_transport(
        data_root: impl Into<PathBuf>,
        transport: impl Transport + 'static,
    ) -> Self {
        Self::with_transport_and_clock(data_root, Arc::new(transport), Arc::new(now_ms))
    }

    /// Inject both transport and clock. Never contacts the network itself.
    pub fn with_transport_and_clock(
        data_root: impl Into<PathBuf>,
        transport: Arc<dyn Transport>,
        clock: Clock,
    ) -> Self {
        let root = data_root.into();
        let mut state = State::default();
        match SessionStore::load(&root) {
            Ok(Some(session)) => {
                state.session = Some(session);
                state.revision = 1;
            }
            Ok(None) => {}
            Err(error) => state.restore_error = Some(error.into()),
        }
        Self(Arc::new(Inner {
            data_root: root,
            state: Arc::new(Mutex::new(state)),
            transport,
            clock,
        }))
    }

    /// Local status only; never renews or contacts the network.
    pub fn try_user_id(&self) -> Option<Option<String>> {
        let state = self.0.state.try_lock()?;
        Some(self.status_locked(&state).user_id)
    }

    pub fn status(&self) -> AccountStatus {
        let state = self.0.state.lock();
        self.status_locked(&state)
    }

    /// Authenticate using the legacy `launcher-v2` protocol. A failed attempt
    /// leaves an existing valid session in place.
    pub fn login(
        &self,
        email: &str,
        password: &str,
        remember: bool,
    ) -> AccountResult<AccountStatus> {
        let email = email.trim();
        if email.is_empty() {
            return Err(
                AccountError::new(AccountErrorKind::InvalidInput, "pdx-email-empty").into(),
            );
        }
        if password.is_empty() {
            return Err(
                AccountError::new(AccountErrorKind::InvalidInput, "pdx-password-empty").into(),
            );
        }
        let started_generation = self.0.state.lock().generation;
        let authorization = login_header(email, &password_hash(password), remember);
        let response = self.send_checked("PUT", SESSION_ENDPOINT, &authorization, None)?;
        let session = parse_session(&response.body, email, (self.0.clock)())?;
        let mut state = self.0.state.lock();
        if state.generation != started_generation {
            return Err(
                AccountError::new(AccountErrorKind::StaleSession, "pdx-login-superseded").into(),
            );
        }
        let revision = state.revision.wrapping_add(1);
        let stored = if remember {
            SessionStore::save(&self.0.data_root, &session, revision)
        } else {
            SessionStore::clear(&self.0.data_root)
        };
        if let Err(error) = stored {
            state.restore_error =
                Some(AccountError::new(AccountErrorKind::Storage, &error.message));
            return Err(error);
        }
        state.bump();
        state.revision = revision;
        state.session = Some(session);
        state.restore_error = None;
        Ok(self.status_locked(&state))
    }

    /// Renew with the stored refresh token. Network work happens outside the
    /// lock. A sign-out, switch or newer revision invalidates the response
    /// before it can be persisted.
    pub fn refresh(&self) -> AccountResult<AccountStatus> {
        let (started_revision, started_generation, user_id, email, refresh_token) = {
            let state = self.0.state.lock();
            let Some(session) = state.session.as_ref() else {
                return Err(AccountError::new(
                    AccountErrorKind::Unauthorized,
                    "pdx-refresh-no-session",
                )
                .into());
            };
            let Some(token) = session
                .refresh_token
                .clone()
                .filter(|token| !token.trim().is_empty())
            else {
                return Err(AccountError::new(
                    AccountErrorKind::Unauthorized,
                    "pdx-refresh-missing",
                )
                .into());
            };
            (
                state.revision,
                state.generation,
                session.user_id.clone(),
                session.email.clone(),
                token,
            )
        };
        let authorization = renewal_header(&refresh_token);
        let response = match self.send_checked("PUT", SESSION_ENDPOINT, &authorization, None) {
            Ok(response) => response,
            Err(error) => {
                // Renewal rejection invalidates this token for writes. A
                // malformed renewal response proves the old token was spent,
                // so it must not authorize writes either. Network/server
                // failures preserve the session for retry and offline status.
                if error.kind == ErrorKind::Permission
                    || error.message == "pdx-login-bad-json"
                    || error.message == "pdx-login-no-token"
                {
                    let mut state = self.0.state.lock();
                    if state.revision == started_revision
                        && state.generation == started_generation
                        && state
                            .session
                            .as_ref()
                            .is_some_and(|session| session.user_id == user_id)
                    {
                        state.bump();
                        state.session = None;
                        state.restore_error = None;
                        if let Err(clear_error) = SessionStore::clear(&self.0.data_root) {
                            state.restore_error = Some(AccountError::new(
                                AccountErrorKind::Storage,
                                &clear_error.message,
                            ));
                        }
                    }
                }
                return Err(error);
            }
        };
        self.ensure_current(started_revision, started_generation, &user_id)?;
        let mut fresh = match parse_session(&response.body, &email, (self.0.clock)()) {
            Ok(fresh) => fresh,
            Err(error) => {
                let mut state = self.0.state.lock();
                if state.revision == started_revision
                    && state.generation == started_generation
                    && state
                        .session
                        .as_ref()
                        .is_some_and(|session| session.user_id == user_id)
                {
                    state.bump();
                    state.session = None;
                    state.restore_error = Some(AccountError::new(
                        AccountErrorKind::Server,
                        "pdx-refresh-invalid",
                    ));
                }
                return Err(error);
            }
        };
        if fresh.user_id.is_empty() {
            fresh.user_id = user_id.clone();
        } else if fresh.user_id != user_id {
            return Err(AccountError::new(
                AccountErrorKind::Unauthorized,
                "pdx-refresh-account-mismatch",
            )
            .into());
        }
        let mut state = self.0.state.lock();
        if state.revision != started_revision
            || state.generation != started_generation
            || state
                .session
                .as_ref()
                .is_none_or(|session| session.user_id != user_id)
        {
            return Err(AccountError::new(
                AccountErrorKind::StaleSession,
                "pdx-refresh-superseded",
            )
            .into());
        }
        let revision = state.next_revision();
        SessionStore::save(&self.0.data_root, &fresh, revision).map_err(|_| {
            // Do not leave a new in-memory token while disk still holds the
            // previous, possibly rotated, token.
            state.bump();
            state.session = None;
            state.restore_error = Some(AccountError::new(
                AccountErrorKind::Storage,
                "pdx-session-write",
            ));
            AccountError::new(AccountErrorKind::Storage, "pdx-session-write")
        })?;
        state.revision = revision;
        state.session = Some(fresh);
        state.restore_error = None;
        Ok(self.status_locked(&state))
    }

    /// Clear local credentials, matching the legacy local-only sign-out.
    /// No server revocation is implied. Repeating it succeeds.
    pub fn sign_out(&self) -> AccountResult<AccountStatus> {
        let mut state = self.0.state.lock();
        SessionStore::clear(&self.0.data_root)?;
        state.bump();
        state.session = None;
        state.restore_error = None;
        Ok(self.status_locked(&state))
    }

    /// Acquire a fresh lease. An aged session may return a lease, but
    /// authorization rejects it until renewed. Obtain another lease afterward.
    pub fn lease(&self) -> AccountResult<AccountLease> {
        let state = self.0.state.lock();
        let session = state.session.as_ref().ok_or_else(|| {
            AccountError::new(AccountErrorKind::Unauthorized, "pdx-session-missing")
        })?;
        Ok(AccountLease {
            revision: state.revision,
            generation: state.generation,
            user_id: session.user_id.clone(),
        })
    }

    /// Validate the exact lease and return in-memory credentials. A snapshot
    /// whose local age already needs renewal is refused, regardless of whether
    /// it has a refresh token. Call [`AccountService::refresh`] then take a
    /// new lease. Debug output is redacted.
    pub fn authorize(&self, lease: &AccountLease) -> AccountResult<AccountSnapshot> {
        let state = self.0.state.lock();
        self.authorized_locked(&state, lease)
    }

    /// Hold the account state guard from validation through the end of the
    /// SDK callback. Login, renewal and sign-out wait on this guard, so the
    /// live session cannot be switched mid-call. The callback must not call
    /// this service (the parking_lot mutex is intentionally non-reentrant).
    pub fn with_authorized<R>(
        &self,
        lease: &AccountLease,
        operation: impl FnOnce(&AccountSnapshot) -> R,
    ) -> AccountResult<R> {
        let state = self.0.state.lock();
        let snapshot = self.authorized_locked(&state, lease)?;
        Ok(operation(&snapshot))
    }

    fn ensure_current(&self, revision: u64, generation: u64, user_id: &str) -> AccountResult<()> {
        let state = self.0.state.lock();
        if state.revision != revision
            || state.generation != generation
            || state
                .session
                .as_ref()
                .is_none_or(|session| session.user_id != user_id)
        {
            return Err(AccountError::new(
                AccountErrorKind::StaleSession,
                "pdx-refresh-superseded",
            )
            .into());
        }
        Ok(())
    }

    fn authorized_locked(
        &self,
        state: &State,
        lease: &AccountLease,
    ) -> AccountResult<AccountSnapshot> {
        let Some(session) = state.session.as_ref() else {
            return Err(
                AccountError::new(AccountErrorKind::StaleSession, "pdx-lease-stale").into(),
            );
        };
        if state.revision != lease.revision
            || state.generation != lease.generation
            || session.user_id != lease.user_id
        {
            return Err(
                AccountError::new(AccountErrorKind::StaleSession, "pdx-lease-stale").into(),
            );
        }
        if session.needs_refresh((self.0.clock)()) {
            return Err(
                AccountError::new(AccountErrorKind::Unauthorized, "pdx-refresh-required").into(),
            );
        }
        Ok(AccountSnapshot {
            user_id: session.user_id.clone(),
            session_token: session.session_token.clone(),
            refresh_token: session.refresh_token.clone().unwrap_or_default(),
            trust_level: session.trust_level.clone(),
            namespace: session.namespace.clone(),
            obtained_unix_ms: session.obtained_unix_ms,
            revision: state.revision,
        })
    }

    /// Requires the state guard from the caller and never acquires it again.
    fn status_locked(&self, state: &State) -> AccountStatus {
        let now = (self.0.clock)();
        match state.session.as_ref() {
            Some(session) => AccountStatus {
                signed_in: true,
                user_id: Some(session.user_id.clone()),
                display_name: Some(session.display_name.clone()),
                email: Some(session.email.clone()),
                trust_level: session.trust_level.clone(),
                obtained_unix_ms: Some(session.obtained_unix_ms),
                can_refresh: session.can_refresh(),
                needs_refresh: session.needs_refresh(now),
                revision: state.revision,
                restore_error: state.restore_error.clone(),
                session_path: SessionStore::path(&self.0.data_root),
            },
            None => AccountStatus {
                signed_in: false,
                user_id: None,
                display_name: None,
                email: None,
                trust_level: None,
                obtained_unix_ms: None,
                can_refresh: false,
                needs_refresh: false,
                revision: state.revision,
                restore_error: state.restore_error.clone(),
                session_path: SessionStore::path(&self.0.data_root),
            },
        }
    }

    fn send_checked(
        &self,
        method: &str,
        url: &str,
        authorization: &str,
        body: Option<String>,
    ) -> AccountResult<HttpResponse> {
        let request = HttpRequest {
            method: method.to_string(),
            url: url.to_string(),
            authorization: authorization.to_string(),
            body,
        };
        let response = self.0.transport.send(&request).map_err(|error| {
            let mapped: AccountError = error.into();
            match mapped.kind {
                AccountErrorKind::Network => mapped,
                _ => AccountError::new(AccountErrorKind::Network, "pdx-account-network"),
            }
        })?;
        if response.body.len() > MAX_BODY {
            return Err(
                AccountError::new(AccountErrorKind::Server, "pdx-response-too-large").into(),
            );
        }
        match response.status {
            200..=299 => Ok(response),
            401 | 403 => Err(AccountError::new(
                AccountErrorKind::Unauthorized,
                "pdx-account-unauthorized",
            )
            .into()),
            300..=399 => {
                Err(AccountError::new(AccountErrorKind::Network, "pdx-redirect-refused").into())
            }
            400..=499 => Err(AccountError::new(
                AccountErrorKind::InvalidInput,
                "pdx-request-rejected",
            )
            .into()),
            _ => Err(AccountError::new(AccountErrorKind::Server, "pdx-server-unavailable").into()),
        }
    }
}

struct CurlTransport {
    data_root: PathBuf,
}

impl CurlTransport {
    fn new(data_root: PathBuf) -> Self {
        Self { data_root }
    }
}

impl Transport for CurlTransport {
    fn send(&self, request: &HttpRequest) -> AccountResult<HttpResponse> {
        if request.url != SESSION_ENDPOINT
            || request.method != "PUT"
            || request.body.as_deref().is_some_and(|body| !body.is_empty())
        {
            return Err(
                AccountError::new(AccountErrorKind::InvalidInput, "pdx-invalid-request").into(),
            );
        }
        let proxy = SettingsStore::new(&self.data_root).load().effective_proxy();
        let config = curl_config(request, proxy.as_deref())?;
        let mut command = Command::new("curl.exe");
        command.args(["--config", "-"]);
        crate::updates::hide_console(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| AccountError::new(AccountErrorKind::Network, "pdx-network-start"))?;
        let write_result = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(config.as_bytes()))
            .unwrap_or(Ok(()));
        let mut output = Vec::new();
        let read_result = child
            .stdout
            .take()
            .map(|mut stdout| stdout.read_to_end(&mut output))
            .unwrap_or(Ok(0));
        let status = child.wait();
        if write_result.is_err()
            || read_result.is_err()
            || !status.as_ref().is_ok_and(|status| status.success())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AccountError::new(AccountErrorKind::Network, "pdx-network-failed").into());
        }
        let text = String::from_utf8_lossy(&output);
        let Some((body, code)) = text.rsplit_once('\n') else {
            return Err(
                AccountError::new(AccountErrorKind::Network, "pdx-network-malformed").into(),
            );
        };
        let code: u16 = code
            .trim()
            .parse()
            .map_err(|_| AccountError::new(AccountErrorKind::Network, "pdx-network-malformed"))?;
        if (300..400).contains(&code) {
            return Err(
                AccountError::new(AccountErrorKind::Network, "pdx-redirect-refused").into(),
            );
        }
        Ok(HttpResponse {
            status: code,
            body: body.to_string(),
        })
    }
}

/// Complete credential-bearing configuration stays on stdin. Never add
/// `location` or `followlocation`; redirects are refused by max-redirs=0,
/// HTTPS-only protocol restrictions and post-response status validation.
fn curl_config(request: &HttpRequest, proxy: Option<&str>) -> AccountResult<String> {
    if request.url != SESSION_ENDPOINT
        || request.method != "PUT"
        || request.body.as_deref().is_some_and(|body| !body.is_empty())
        || request.authorization.contains(['\r', '\n', '\0'])
    {
        return Err(
            AccountError::new(AccountErrorKind::InvalidInput, "pdx-invalid-request").into(),
        );
    }
    let proxy = proxy.map(str::trim).filter(|value| !value.is_empty());
    let proxy_line = proxy
        .map(|value| format!("proxy = {}\n", curl_quote(value)))
        .unwrap_or_else(|| "proxy = \"\"\n".to_string());
    // An explicit empty noproxy lets a configured manual proxy apply, while
    // wildcard bypass makes direct mode ignore inherited proxy environment.
    let bypass_line = if proxy.is_some() {
        "noproxy = \"\"\n"
    } else {
        "noproxy = \"*\"\n"
    };
    let method = curl_quote(&request.method);
    let authorization = curl_quote(&format!("Authorization: {}", request.authorization));
    let url = curl_quote(&request.url);
    Ok(format!(
        "silent\nshow-error\nproto = \"=https\"\nproto-redir = \"=https\"\nmax-redirs = 0\n\
         max-filesize = {MAX_BODY}\nconnect-timeout = 10\nmax-time = {REQUEST_TIMEOUT_SECONDS}\n\
         user-agent = \"ParadoxLauncher/1.0\"\n{proxy_line}{bypass_line}\
         request = {method}\nheader = {authorization}\n\
         header = \"Accept: application/json\"\nwrite-out = \"\\n%{{http_code}}\"\nurl = {url}\n"
    ))
}

/// Every curl configuration value is quoted so a token cannot become a
/// configuration directive. Backslashes and control characters are escaped.
fn curl_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\r' => quoted.push_str("\\r"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\u{0b}' => quoted.push_str("\\v"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

struct SessionStore;

impl SessionStore {
    fn path(data_root: &Path) -> PathBuf {
        data_root.join(SESSION_DIRECTORY).join(SESSION_FILE)
    }

    fn load(data_root: &Path) -> AccountResult<Option<StoredSession>> {
        let path = Self::path(data_root);
        let cipher = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                return Err(AccountError::new(AccountErrorKind::Storage, "pdx-session-read").into())
            }
        };
        let plain = crate::store::secret::unprotect(&cipher)
            .map_err(|_| AccountError::new(AccountErrorKind::Storage, "pdx-session-unprotect"))?;
        let session: StoredSession = serde_json::from_slice(&plain)
            .map_err(|_| AccountError::new(AccountErrorKind::Storage, "pdx-session-damaged"))?;
        if session.session_token.trim().is_empty() || session.user_id.trim().is_empty() {
            return Err(
                AccountError::new(AccountErrorKind::Storage, "pdx-session-incomplete").into(),
            );
        }
        Ok(Some(session))
    }

    fn save(data_root: &Path, session: &StoredSession, _revision: u64) -> AccountResult<()> {
        let path = Self::path(data_root);
        if !data_root.is_absolute() {
            return Err(
                AccountError::new(AccountErrorKind::Storage, "pdx-session-root-relative").into(),
            );
        }
        let plain = serde_json::to_vec(session)
            .map_err(|_| AccountError::new(AccountErrorKind::Storage, "pdx-session-encode"))?;
        let cipher = crate::store::secret::protect(&plain)
            .map_err(|_| AccountError::new(AccountErrorKind::Storage, "pdx-session-protect"))?;
        // This shared helper stages beside the destination and atomically
        // replaces on Windows. Only DPAPI ciphertext reaches the filesystem.
        crate::workshop::atomic_write(&path, &cipher)
            .map_err(|_| AccountError::new(AccountErrorKind::Storage, "pdx-session-write").into())
    }

    fn clear(data_root: &Path) -> AccountResult<()> {
        let path = Self::path(data_root);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(AccountError::new(AccountErrorKind::Storage, "pdx-session-clear").into()),
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn password_hash(password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    hasher.update(SALT.as_bytes());
    let digest = hasher.finalize();
    let mut hash = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

fn login_header(email: &str, hash: &str, remember: bool) -> String {
    format!(
        r#"{{"hawk":{{"email":{},"sha256(password+salt)":{},"rememberMe":{}}}}}"#,
        json_string(email),
        json_string(hash),
        if remember { "true" } else { "false" }
    )
}

fn renewal_header(refresh_token: &str) -> String {
    format!(
        r#"{{"renewal":{{"token":{}}}}}"#,
        json_string(refresh_token)
    )
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// Parse named fields only at the nesting explicitly used by the old client
/// and SDK response models. No recursive field search or loose coercion.
/// Unknown fields are ignored; response bodies are never logged.
fn parse_session(raw_body: &str, email: &str, now: u128) -> AccountResult<StoredSession> {
    let body: serde_json::Value = serde_json::from_str(raw_body)
        .map_err(|_| AccountError::new(AccountErrorKind::Server, "pdx-login-bad-json"))?;
    let root = body
        .as_object()
        .ok_or_else(|| AccountError::new(AccountErrorKind::Server, "pdx-login-bad-json"))?;
    let object = match root.get("session") {
        Some(serde_json::Value::Object(session)) => session,
        Some(_) => {
            return Err(AccountError::new(AccountErrorKind::Server, "pdx-login-bad-json").into())
        }
        None => root,
    };
    let token = explicit_string(object, "token")
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AccountError::new(AccountErrorKind::Server, "pdx-login-no-token"))?;
    let user_id = explicit_string(object, "userid").unwrap_or_default();
    let refresh_token =
        explicit_string(object, "refresh_token").filter(|value| !value.trim().is_empty());
    let display_name = explicit_string(root, "displayName")
        .or_else(|| explicit_string(root, "display_name"))
        .or_else(|| explicit_string(root, "username"))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| email.to_string());
    let trust_value = object.get("trustLevel").or_else(|| root.get("trustLevel"));
    let trust_level = match trust_value {
        Some(serde_json::Value::Object(level)) => explicit_string(level, "name"),
        Some(serde_json::Value::String(name)) => Some(name.clone()),
        _ => None,
    }
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty() && value.len() <= 64);
    let namespace = explicit_string(object, "namespace")
        .or_else(|| explicit_string(object, "Namespace"))
        .filter(|value| !value.is_empty() && value.len() <= 64);
    Ok(StoredSession {
        session_token: token,
        refresh_token,
        user_id,
        email: email.to_string(),
        display_name,
        obtained_unix_ms: now,
        trust_level,
        namespace,
    })
}

fn explicit_string(
    object: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Option<String> {
    object
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    struct Fake {
        responses: Mutex<VecDeque<AccountResult<HttpResponse>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl Fake {
        fn new(responses: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into_iter().map(Ok).collect()),
                requests: Mutex::new(Vec::new()),
            })
        }

        fn results(responses: Vec<AccountResult<HttpResponse>>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into()),
                requests: Mutex::new(Vec::new()),
            })
        }
    }

    impl Transport for Fake {
        fn send(&self, request: &HttpRequest) -> AccountResult<HttpResponse> {
            self.requests.lock().push(request.clone());
            self.responses.lock().pop_front().unwrap_or_else(|| {
                Err(AccountError::new(AccountErrorKind::Network, "fixture-no-response").into())
            })
        }
    }

    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "pdxnext-paradox-account-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn session_response(token: &str, refresh: &str, user: &str, trust: &str) -> HttpResponse {
        HttpResponse {
            status: 200,
            body: format!(
                r#"{{"session":{{"token":"{token}","refresh_token":"{refresh}","userid":"{user}","trustLevel":{{"name":"{trust}"}},"namespace":"fixture_ns"}},"displayName":"Fixture"}}"#
            ),
        }
    }

    fn aged_stored(now: u128) -> StoredSession {
        StoredSession {
            session_token: "fixture-session".into(),
            refresh_token: Some("fixture-refresh".into()),
            user_id: "fixture-user".into(),
            email: "fixture@example.invalid".into(),
            display_name: "Fixture".into(),
            obtained_unix_ms: now.saturating_sub(LIFETIME_MILLIS),
            trust_level: Some("Restricted".into()),
            namespace: None,
        }
    }

    #[test]
    fn password_hash_and_headers_match_legacy_protocol() {
        assert_eq!(
            password_hash("secret"),
            "d9b6a2f0386aa68a5c755609302167589e36d3216dd859c94fa73cf3c8bc50ac"
        );
        assert_eq!(
            login_header("fixture@example.invalid", "hash", true),
            r#"{"hawk":{"email":"fixture@example.invalid","sha256(password+salt)":"hash","rememberMe":true}}"#
        );
        assert_eq!(renewal_header("r\"t"), r#"{"renewal":{"token":"r\"t"}}"#);
    }

    #[test]
    fn invalid_inputs_never_send_or_leak_credentials() {
        let root = Temp::new("input");
        let fake = Fake::new(vec![]);
        let service = AccountService::with_transport(&root.0, fake.clone());
        assert_eq!(
            service
                .login("", "hidden-password", true)
                .unwrap_err()
                .message,
            "pdx-email-empty"
        );
        assert_eq!(
            service
                .login("fixture@example.invalid", "", true)
                .unwrap_err()
                .message,
            "pdx-password-empty"
        );
        assert!(fake.requests.lock().is_empty());
        assert_eq!(
            service.refresh().unwrap_err().message,
            "pdx-refresh-no-session"
        );
        assert_eq!(service.lease().unwrap_err().message, "pdx-session-missing");
        let missing = AccountLease {
            revision: 0,
            generation: 0,
            user_id: "u".into(),
        };
        assert_eq!(
            service.authorize(&missing).unwrap_err().message,
            "pdx-lease-stale"
        );
        assert!(fake.requests.lock().is_empty());
    }

    #[test]
    fn login_preserves_server_trust_and_never_puts_secrets_in_debug_or_plaintext() {
        let root = Temp::new("login");
        let fake = Fake::new(vec![session_response("s", "r", "u1", "Restricted")]);
        let service = AccountService::with_transport(&root.0, fake.clone());
        let status = service
            .login(" fixture@example.invalid ", "hidden-password", true)
            .unwrap();
        assert_eq!(status.user_id.as_deref(), Some("u1"));
        assert_eq!(status.trust_level.as_deref(), Some("Restricted"));
        assert_eq!(status.revision, 1);
        let request = fake.requests.lock()[0].clone();
        assert_eq!(request.method, "PUT");
        assert_eq!(request.url, SESSION_ENDPOINT);
        assert_eq!(
            request.authorization,
            login_header(
                "fixture@example.invalid",
                &password_hash("hidden-password"),
                true
            )
        );
        assert!(request.body.is_none());
        let debug = format!("{request:?}");
        for secret in ["hidden-password", "fixture@example.invalid", "Restricted"] {
            assert!(!debug.contains(secret));
        }
        let snapshot = service.authorize(&service.lease().unwrap()).unwrap();
        assert_eq!(snapshot.revision, status.revision);
        assert_eq!(snapshot.session_token, "s");
        assert_eq!(snapshot.refresh_token, "r");
        assert_eq!(snapshot.trust_level.as_deref(), Some("Restricted"));
        assert_eq!(snapshot.namespace.as_deref(), Some("fixture_ns"));
        let debug = format!("{snapshot:?}");
        for secret in [
            "fixture-session",
            "fixture-refresh",
            "fixture@example.invalid",
        ] {
            assert!(!debug.contains(secret));
        }
        let cipher = fs::read(SessionStore::path(&root.0)).unwrap();
        for plain in [
            b"fixture-session".as_slice(),
            b"fixture-refresh",
            b"fixture@example",
            b"u1",
        ] {
            assert!(!cipher.windows(plain.len()).any(|window| window == plain));
        }
    }

    #[test]
    fn absent_or_malformed_trust_is_none_and_flat_response_uses_explicit_fields() {
        let cases = [
            (
                r#"{"token":"s","userid":"u","displayName":"Player"}"#,
                "Player",
                None,
            ),
            (
                r#"{"token":"s","userid":"u","trustLevel":{"name":true},"displayName":"Player"}"#,
                "Player",
                None,
            ),
            (
                r#"{"session":{"token":"s","userid":"u","trustLevel":"Basic"}}"#,
                "fixture@example.invalid",
                Some("Basic"),
            ),
            (
                r#"{"session":{"token":"s","userid":"u","trustLevel":{"name":"Full"}},"displayName":7}"#,
                "fixture@example.invalid",
                Some("Full"),
            ),
        ];
        for (body, expected_name, expected_trust) in cases {
            let root = Temp::new("trust");
            let fake = Fake::new(vec![HttpResponse {
                status: 200,
                body: body.into(),
            }]);
            let service = AccountService::with_transport(&root.0, fake);
            let status = service
                .login("fixture@example.invalid", "hidden-password", false)
                .unwrap();
            assert_eq!(status.display_name.as_deref(), Some(expected_name));
            assert_eq!(status.trust_level.as_deref(), expected_trust);
            assert!(!SessionStore::path(&root.0).exists());
            let snap = service.authorize(&service.lease().unwrap()).unwrap();
            assert_eq!(snap.refresh_token, "");
            assert_eq!(snap.trust_level.as_deref(), expected_trust);
        }
    }

    #[test]
    fn malformed_or_rejected_responses_use_fixed_codes_without_server_text() {
        let root = Temp::new("errors");
        let sentinel = "response-sentinel-secret-value";
        let cases = [
            (
                HttpResponse {
                    status: 200,
                    body: format!(r#"{{"session":"{sentinel}"}}"#),
                },
                AccountErrorKind::Server,
                "pdx-login-bad-json",
            ),
            (
                HttpResponse {
                    status: 200,
                    body: format!("{sentinel} not json"),
                },
                AccountErrorKind::Server,
                "pdx-login-bad-json",
            ),
            (
                HttpResponse {
                    status: 200,
                    body: format!(r#"{{"session":{{"token":7,"note":"{sentinel}"}}}}"#),
                },
                AccountErrorKind::Server,
                "pdx-login-no-token",
            ),
            (
                HttpResponse {
                    status: 401,
                    body: sentinel.into(),
                },
                AccountErrorKind::Unauthorized,
                "pdx-account-unauthorized",
            ),
            (
                HttpResponse {
                    status: 403,
                    body: sentinel.into(),
                },
                AccountErrorKind::Unauthorized,
                "pdx-account-unauthorized",
            ),
            (
                HttpResponse {
                    status: 429,
                    body: sentinel.into(),
                },
                AccountErrorKind::Server,
                "pdx-request-rejected",
            ),
            (
                HttpResponse {
                    status: 302,
                    body: sentinel.into(),
                },
                AccountErrorKind::Network,
                "pdx-redirect-refused",
            ),
        ];
        for (response, expected_kind, code) in cases {
            let fake = Fake::new(vec![response]);
            let service = AccountService::with_transport(&root.0, fake);
            let error = service
                .login("fixture@example.invalid", "hidden-password", true)
                .unwrap_err();
            assert_eq!(error.message, code);
            let mapped: AccountError = error.into();
            assert_eq!(mapped.kind, expected_kind);
            assert!(!mapped.code.contains(sentinel));
            assert!(!service.status().signed_in);
        }
        let fake = Fake::results(vec![Err(AccountError::new(
            AccountErrorKind::Network,
            "pdx-network-failed",
        )
        .into())]);
        let service = AccountService::with_transport(&root.0, fake);
        assert_eq!(
            service
                .login("fixture@example.invalid", "hidden-password", true)
                .unwrap_err()
                .message,
            "pdx-network-failed"
        );
    }

    #[test]
    fn restore_then_renewal_updates_disk_and_invalidates_old_leases() {
        let root = Temp::new("restore");
        SessionStore::save(&root.0, &aged_stored(LIFETIME_MILLIS + 1_000), 1).unwrap();
        let cipher = fs::read(SessionStore::path(&root.0)).unwrap();
        assert!(!cipher
            .windows(15)
            .any(|window| window == b"fixture-session"));
        let cold = AccountService::with_transport_and_clock(
            &root.0,
            Arc::new(Fake::new(vec![])),
            Arc::new(|| LIFETIME_MILLIS + 1_000),
        );
        let status = cold.status();
        assert!(status.signed_in);
        assert!(status.needs_refresh);
        assert!(status.can_refresh);
        let old_lease = cold.lease().unwrap();
        assert_eq!(
            cold.authorize(&old_lease).unwrap_err().message,
            "pdx-refresh-required"
        );

        let fake = Fake::new(vec![
            session_response("fresh", "fresh-refresh", "fixture-user", "Basic"),
            session_response("third", "third-refresh", "fixture-user", "Basic"),
        ]);
        let second = AccountService::with_transport(&root.0, fake.clone());
        let refreshed = second.refresh().unwrap();
        assert_eq!(refreshed.revision, 2);
        assert!(!refreshed.needs_refresh);
        assert_eq!(
            fake.requests.lock()[0].authorization,
            renewal_header("fixture-refresh")
        );
        assert!(second.authorize(&old_lease).is_err());
        let lease = second.lease().unwrap();
        let snapshot = second.authorize(&lease).unwrap();
        assert_eq!(snapshot.session_token, "fresh");
        assert_eq!(snapshot.refresh_token, "fresh-refresh");
        assert_eq!(snapshot.trust_level.as_deref(), Some("Basic"));
        let cold = AccountService::with_transport(&root.0, Fake::new(vec![]));
        let fresh_cold_lease = cold.lease().unwrap();
        assert_eq!(
            cold.authorize(&fresh_cold_lease).unwrap().session_token,
            "fresh"
        );
        second.refresh().unwrap();
        assert!(
            second.authorize(&lease).is_err(),
            "successful renewal advances revision"
        );
        assert!(second.status().revision > snapshot.revision);
    }

    #[test]
    fn authorize_rejects_aged_session_even_without_refresh_token() {
        let root = Temp::new("age");
        let clock_value = Arc::new(AtomicUsize::new(1_000));
        let clock_for_service = clock_value.clone();
        let fake = Fake::new(vec![HttpResponse {
            status: 200,
            body: r#"{"token":"s","userid":"u"}"#.into(),
        }]);
        let service = AccountService::with_transport_and_clock(
            &root.0,
            fake,
            Arc::new(move || clock_for_service.load(Ordering::SeqCst) as u128),
        );
        service
            .login("fixture@example.invalid", "hidden-password", true)
            .unwrap();
        let lease = service.lease().unwrap();
        assert!(
            service.authorize(&lease).is_ok(),
            "fresh no-refresh session remains usable"
        );
        assert_eq!(
            service.refresh().unwrap_err().message,
            "pdx-refresh-missing"
        );
        clock_value.store((1_000 + LIFETIME_MILLIS) as usize, Ordering::SeqCst);
        assert_eq!(
            service.authorize(&lease).unwrap_err().message,
            "pdx-refresh-required"
        );
        assert_eq!(
            service
                .with_authorized(&lease, |_| 1u8)
                .unwrap_err()
                .message,
            "pdx-refresh-required"
        );
        assert!(service.status().needs_refresh);
    }

    #[test]
    fn rejected_login_keeps_existing_session_and_memory_only_clears_previous_disk_token() {
        let root = Temp::new("remember");
        SessionStore::save(&root.0, &aged_stored(now_ms()), 1).unwrap();
        let fake = Fake::new(vec![
            HttpResponse {
                status: 401,
                body: "server-reflection".into(),
            },
            session_response("mem", "mem-refresh", "u", "Full"),
        ]);
        let service = AccountService::with_transport(&root.0, fake);
        assert_eq!(
            service
                .login("fixture@example.invalid", "bad", true)
                .unwrap_err()
                .message,
            "pdx-account-unauthorized"
        );
        assert!(service.status().signed_in);
        let out = service
            .login("fixture@example.invalid", "hidden-password", false)
            .unwrap();
        assert_eq!(out.user_id.as_deref(), Some("u"));
        assert_eq!(
            out.trust_level.as_deref(),
            Some("Full"),
            "literal server value"
        );
        assert!(!SessionStore::path(&root.0).exists());
        let revision = out.revision;
        let after_out = service.sign_out().unwrap();
        assert!(after_out.revision > revision && !after_out.signed_in);
        assert!(service.sign_out().is_ok());
    }

    #[test]
    fn account_switch_and_cross_user_refresh_never_replace_the_current_account() {
        let root = Temp::new("switch");
        let fake = Fake::new(vec![
            session_response("a-session", "a-refresh", "a", "Restricted"),
            session_response("b-session", "b-refresh", "b", "Restricted"),
        ]);
        let service = AccountService::with_transport(&root.0, fake);
        service
            .login("fixture@example.invalid", "password-a", true)
            .unwrap();
        let old_lease = service.lease().unwrap();
        service
            .login("fixture@example.invalid", "password-b", true)
            .unwrap();
        assert!(service.authorize(&old_lease).is_err());
        assert_eq!(
            service
                .authorize(&service.lease().unwrap())
                .unwrap()
                .session_token,
            "b-session"
        );

        let root = Temp::new("refresh-wrong-user");
        let fake = Fake::new(vec![
            session_response("a-session", "a-refresh", "a", "Restricted"),
            session_response("wrong-user-session", "wrong-refresh", "b", "Basic"),
        ]);
        let service = AccountService::with_transport(&root.0, fake);
        service
            .login("fixture@example.invalid", "password-a", true)
            .unwrap();
        let before = service.authorize(&service.lease().unwrap()).unwrap();
        assert_eq!(
            service.refresh().unwrap_err().message,
            "pdx-refresh-account-mismatch"
        );
        let after = service.authorize(&service.lease().unwrap()).unwrap();
        assert_eq!(after.session_token, before.session_token);
        assert_eq!(after.refresh_token, before.refresh_token);
        assert_eq!(after.trust_level.as_deref(), Some("Restricted"));
        let cold = AccountService::with_transport(&root.0, Fake::new(vec![]));
        assert_eq!(
            cold.authorize(&cold.lease().unwrap())
                .unwrap()
                .session_token,
            before.session_token
        );
    }

    #[test]
    fn refresh_without_userid_keeps_identity_and_rejected_refresh_stops_writes() {
        let root = Temp::new("renew-user");
        let fake = Fake::new(vec![
            session_response("a-session", "a-refresh", "a", "Restricted"),
            HttpResponse {
                status: 200,
                body: r#"{"session":{"token":"fresh","refresh_token":"new-refresh"}}"#.into(),
            },
        ]);
        let service = AccountService::with_transport(&root.0, fake);
        service
            .login("fixture@example.invalid", "password-a", true)
            .unwrap();
        let status = service.refresh().unwrap();
        assert_eq!(status.user_id.as_deref(), Some("a"));
        let snapshot = service.authorize(&service.lease().unwrap()).unwrap();
        assert_eq!(snapshot.session_token, "fresh");
        assert_eq!(snapshot.user_id, "a");
        assert_eq!(
            snapshot.trust_level, None,
            "refresh did not fabricate trust"
        );

        let root = Temp::new("renew-rejected");
        let fake = Fake::new(vec![
            session_response("a-session", "a-refresh", "a", "Restricted"),
            HttpResponse {
                status: 401,
                body: "expired refresh fixture".into(),
            },
        ]);
        let service = AccountService::with_transport(&root.0, fake.clone());
        service
            .login("fixture@example.invalid", "password-a", true)
            .unwrap();
        let lease = service.lease().unwrap();
        assert_eq!(
            service.refresh().unwrap_err().message,
            "pdx-account-unauthorized"
        );
        assert_eq!(
            service.authorize(&lease).unwrap_err().message,
            "pdx-lease-stale"
        );
        assert_eq!(fake.requests.lock().len(), 2);
        assert!(service.refresh().is_err());
        assert_eq!(
            fake.requests.lock().len(),
            2,
            "no retry after rejected renewal"
        );
        assert!(!SessionStore::path(&root.0).exists());
        let cold = AccountService::with_transport(&root.0, Fake::new(vec![]));
        assert_eq!(cold.status().signed_in, false);

        let root = Temp::new("renew-bad-json");
        let fake = Fake::new(vec![
            session_response("a-session", "a-refresh", "a", "Restricted"),
            HttpResponse {
                status: 200,
                body: "not-json-from-server".into(),
            },
        ]);
        let service = AccountService::with_transport(&root.0, fake);
        service
            .login("fixture@example.invalid", "password-a", true)
            .unwrap();
        assert_eq!(service.refresh().unwrap_err().message, "pdx-login-bad-json");
        assert!(service.lease().is_err());
        assert!(!service.status().signed_in);
    }

    #[test]
    fn corrupt_or_foreign_dpapi_session_restores_as_signed_out_and_is_replaceable() {
        let root = Temp::new("corrupt");
        fs::create_dir_all(SessionStore::path(&root.0).parent().unwrap()).unwrap();
        fs::write(SessionStore::path(&root.0), b"not DPAPI ciphertext").unwrap();
        let fake = Fake::new(vec![session_response("new", "r", "u", "Basic")]);
        let service = AccountService::with_transport(&root.0, fake);
        let status = service.status();
        assert!(!status.signed_in);
        assert_eq!(
            status.restore_error.as_ref().unwrap().code,
            "pdx-session-unprotect"
        );
        let recovered = service
            .login("fixture@example.invalid", "hidden-password", true)
            .unwrap();
        assert!(recovered.signed_in);
        assert_eq!(recovered.restore_error, None);
        assert_eq!(
            service
                .authorize(&service.lease().unwrap())
                .unwrap()
                .session_token,
            "new"
        );
    }

    #[test]
    fn with_authorized_holds_lock_through_the_callback() {
        let root = Temp::new("gate");
        let fake = Fake::new(vec![session_response("s", "r", "u", "Restricted")]);
        let service = AccountService::with_transport(&root.0, fake);
        service
            .login("fixture@example.invalid", "hidden-password", true)
            .unwrap();
        let lease = service.lease().unwrap();
        thread::scope(|scope| {
            let (gate_entered_tx, gate_entered_rx) = mpsc::channel();
            let (finished_tx, finished_rx) = mpsc::channel();
            let service_for_worker = service.clone();
            let worker = scope.spawn(move || {
                gate_entered_rx.recv().unwrap();
                finished_tx
                    .send(service_for_worker.sign_out().is_ok())
                    .unwrap();
            });
            let result = service
                .with_authorized(&lease, |snapshot| {
                    assert_eq!(snapshot.session_token, "s");
                    assert_eq!(snapshot.trust_level.as_deref(), Some("Restricted"));
                    gate_entered_tx.send(()).unwrap();
                    assert!(
                        finished_rx.recv_timeout(Duration::from_millis(80)).is_err(),
                        "sign_out must wait while the SDK gate is live"
                    );
                    42
                })
                .unwrap();
            assert_eq!(result, 42);
            worker.join().unwrap();
            assert_eq!(finished_rx.recv().unwrap(), true);
        });
        assert!(!service.status().signed_in);
        assert!(service.authorize(&lease).is_err());
    }

    #[test]
    fn curl_config_keeps_auth_and_proxy_on_stdin_refuses_redirects_and_ignores_env() {
        let request = HttpRequest {
            method: "PUT".into(),
            url: SESSION_ENDPOINT.into(),
            authorization: "{\"renewal\":{\"token\":\"quote\\\"slash\\\\line\\n\"}}".into(),
            body: None,
        };
        let config =
            curl_config(&request, Some("http://user:proxy-secret@127.0.0.1:7890")).unwrap();
        assert!(config.contains("header = \"Authorization: {\\\"renewal"));
        assert!(config.contains("proxy = \"http://user:proxy-secret@127.0.0.1:7890\""));
        assert!(config.contains("noproxy = \"\""));
        assert!(config.contains("max-redirs = 0"));
        assert!(config.contains("proto = \"=https\""));
        assert!(!config.to_ascii_lowercase().contains("location"));
        let direct = curl_config(&request, None).unwrap();
        assert!(direct.contains("proxy = \"\""));
        assert!(direct.contains("noproxy = \"*\""));
        let bad_url = HttpRequest {
            url: "https://evil.invalid/accounts".into(),
            ..request.clone()
        };
        assert!(curl_config(&bad_url, None).is_err());
        let bad_header = HttpRequest {
            authorization: "x\r\nurl = evil".into(),
            ..request
        };
        assert!(curl_config(&bad_header, None).is_err());
    }
}
