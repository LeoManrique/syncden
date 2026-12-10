//! The reqwest relay client: three pooled `Client`s (control, download and
//! upload, each with its own timeouts), the Bearer header, and the retry loop
//! that classifies HTTP statuses into [`RelayError`].
//!
//! Every call first waits on the shared [`Throttle`] for the [`Budget`]s it
//! spends, then retries within the [`RETRY_DELAYS`] budget, except the session
//! open, which is sent once and replayed only after a typed 429. A rate-limit
//! wait does not spend an attempt and is bounded by [`MAX_THROTTLED_WAIT`].
//! Batch routes retry per element and split a batch the relay refuses as too
//! large ([`BatchCaps`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{RequestBuilder, StatusCode};

use crate::auth_provider::TokenProvider;

use syncden_ipc_contract::billing::BillingMeResponse;

use super::throttle::{Budget, Throttle};
use super::wire::{
    AccountDeviceInfo, AccountDevicesResponse, AnnounceBatchRequest, AnnounceRequest,
    AnnounceResponse, AuthConfigResponse, BatchItemError, BatchItemResult, BatchResponse,
    BatchTooLargeResponse, BlockManifestResponse, BlockUploadResponse, ChunkedUploadInitRequest,
    ChunkedUploadInitResponse, DeviceLimitErrorResponse, DeviceRegistration, FinalizeBatchRequest,
    FinalizeUploadResponse, FolderLeaveResponse, ManifestResponse, RegisterResponse,
    SessionNonceResponse, SessionRevokeRequest, SessionSignInRequest, SessionSignInResponse,
    SettingsGetResponse, SettingsPayload, SettingsPutRequest, SettingsPutResponse,
    StageBatchRequest, StageItem, StageResult, SyncNotificationsResponse, TooManyRequestsResponse,
};
use super::{
    CONNECT_TIMEOUT, CONTROL_TIMEOUT, READ_TIMEOUT, RETRY_DELAYS, RelayError, UPLOAD_TIMEOUT,
};

/// The longest one call waits on rate-limit pauses and refused session opens
/// before it gives up with [`RelayError::Throttled`].
pub(crate) const MAX_THROTTLED_WAIT: Duration = Duration::from_mins(5);

/// The longest one refusal makes a call wait: the doubling wait of a refused
/// session open, or the Retry-After of an untyped 429 or a 5xx.
const MAX_SINGLE_REFUSAL_WAIT: Duration = Duration::from_secs(30);

/// `code` of a rate-limit 429: the tier named in `tier` is spent.
const CODE_RATE_LIMITED: &str = "rate_limited";
/// `code` of a refused session open: the account holds the maximum number of
/// open chunked uploads.
const CODE_TOO_MANY_UPLOADS: &str = "too_many_uploads";
/// `code` of a batch route's 413: the request is over a limit a smaller
/// request fits.
const CODE_BATCH_TOO_LARGE: &str = "batch_too_large";
/// `code` of an upload's 409, on a stage item or a single route's body: the
/// folder it names as its parent is not on the relay.
const CODE_PARENT_UNKNOWN: &str = "parent_unknown";
/// `code` of a 403 refusing a device the account has no room for, on the
/// register and session sign-in routes.
const CODE_DEVICE_LIMIT_EXCEEDED: &str = "device_limit_exceeded";
/// `code` of a 401 refusing a device removed from its account, on every
/// authed route and the session refresh.
pub(crate) const CODE_DEVICE_REMOVED: &str = "device_removed";
/// `code` of the session refresh's 401 for a refresh token that opens no
/// session.
pub(crate) const CODE_SESSION_INVALID: &str = "session_invalid";
/// `code` of an upload's 413, on a stage item or a single route's body: the
/// file is over the account's per-file limit.
const CODE_FILE_TOO_LARGE: &str = "file_too_large";
/// `code` of an upload's 413, on a stage item or a single route's body: the
/// account's storage cannot hold the file.
const CODE_STORAGE_QUOTA_EXCEEDED: &str = "storage_quota_exceeded";

/// The outcome of a settings CAS write ([`RelayClient::put_settings`]). A relay
/// `409` is the expected stale-base answer, so it is a variant, not an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutSettingsOutcome {
    /// The write landed; carries the new relay version.
    Committed(i64),
    /// The relay rejected the write because `expected_version` was stale.
    Conflict,
}

/// The answer to a folder leave ([`RelayClient::leave_folder`]).
#[derive(Debug, Clone)]
pub enum FolderLeaveAnswer {
    /// The relay took the leave.
    Left(FolderLeaveResponse),
    /// The relay has no leave route (`404`): it is older than this device.
    NoRoute,
}

/// One element's answer from a batch call: the single route's success value,
/// or the failure that element settles on. The failure is shared (`Arc`)
/// because a request that fails as a whole fails every element it carried
/// with the same error.
pub type ItemResult<T> = Result<T, Arc<RelayError>>;

/// The `X-Block-Hash` header (lowercase-hex SHA-256 of the raw block body).
const X_BLOCK_HASH: &str = "X-Block-Hash";
/// Raw byte bodies (block PUT) and raw byte responses (block and whole-file GET).
const OCTET_STREAM: &str = "application/octet-stream";

/// Where the Bearer token comes from: a fixed string (pre-login flows and
/// tests) or a shared [`TokenProvider`] that refreshes proactively and on 401.
/// Clones share the provider, so one refresh serves every clone.
#[derive(Debug, Clone)]
enum TokenSource {
    /// A verbatim token attached as-is forever (never refreshed).
    Static(String),
    /// The live token source: proactive-refreshing, 401-recovering.
    Provider(Arc<TokenProvider>),
}

impl TokenSource {
    /// Resolve the current Bearer token (a provider may refresh it first).
    async fn bearer(&self) -> String {
        match self {
            Self::Static(token) => token.clone(),
            Self::Provider(provider) => provider.bearer().await,
        }
    }
}

/// A relay HTTP client: the three pooled reqwest `Client`s, the relay URL, the
/// Bearer token source, and this device's ID and name.
#[derive(Debug, Clone)]
pub struct RelayClient {
    /// Control plane (small JSON), with a total [`CONTROL_TIMEOUT`].
    http: reqwest::Client,
    /// Downloads: connect and read timeouts, no total deadline.
    http_download: reqwest::Client,
    /// Uploads and the batch routes, with a total [`UPLOAD_TIMEOUT`].
    http_upload: reqwest::Client,
    base_url: String,
    token: TokenSource,
    device_id: String,
    /// Empty on a static client: production never registers or downloads
    /// through one.
    device_name: String,
    /// The relay's rate-limit pauses, shared by every clone of this client.
    throttle: Arc<Throttle>,
    /// The batch sizes the relay's routes took, shared by every clone.
    batch_caps: Arc<BatchCaps>,
}

impl RelayClient {
    /// Build a client with a static Bearer `token` that is never refreshed
    /// (pre-login flows and tests). `base_url` is the relay origin.
    pub fn new(base_url: String, token: String, device_id: String) -> Result<Self, RelayError> {
        Ok(Self {
            http: build_http()?,
            http_download: build_download_http()?,
            http_upload: build_upload_http()?,
            base_url,
            token: TokenSource::Static(token),
            device_id,
            device_name: String::new(),
            throttle: Arc::default(),
            batch_caps: Arc::default(),
        })
    }

    /// Build the production client, whose Bearer comes from a shared
    /// [`TokenProvider`]. A 401 refreshes the token and retries the request once.
    pub fn with_provider(
        base_url: String,
        provider: Arc<TokenProvider>,
        device_id: String,
        device_name: String,
    ) -> Result<Self, RelayError> {
        Ok(Self {
            http: build_http()?,
            http_download: build_download_http()?,
            http_upload: build_upload_http()?,
            base_url,
            token: TokenSource::Provider(provider),
            device_id,
            device_name,
            throttle: Arc::default(),
            batch_caps: Arc::default(),
        })
    }

    /// Let the token provider refresh proactively even with no relay traffic.
    /// A no-op for static tokens.
    pub async fn keepalive(&self) {
        if let TokenSource::Provider(provider) = &self.token {
            let _ = provider.bearer().await;
        }
    }

    /// This client's device ID (carried on `?device_id=` query params).
    #[must_use]
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// What other devices call this one: its registered name and the label
    /// of its conflict copies.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Wait until the relay serves every one of `budgets` again. Every call
    /// already waits; a caller waits here first so work is not marked in
    /// flight while it only waits for the relay.
    pub async fn wait_open(&self, budgets: &[Budget]) {
        self.throttle.wait_open(budgets).await;
    }

    /// `POST {base_url}/api/v1/devices`.
    pub async fn register(&self, req: &DeviceRegistration) -> Result<RegisterResponse, RelayError> {
        let url = format!("{}/api/v1/devices", self.base_url);
        let body = serde_json::to_vec(req).map_err(RelayError::Decode)?;
        let (status, text) = self
            .send_json_with_retry(&[Budget::Read], &url, &body)
            .await?;
        decode_ok(status, &text)
    }

    /// `DELETE {base_url}/api/v1/folders/{folder_id}/subscription?device_id=`:
    /// take this device off the folder; the relay empties it when no device is
    /// left. Idempotent. A `404` is [`FolderLeaveAnswer::NoRoute`].
    pub async fn leave_folder(&self, folder_id: &str) -> Result<FolderLeaveAnswer, RelayError> {
        let url = format!(
            "{}/api/v1/folders/{folder_id}/subscription?device_id={}",
            self.base_url, self.device_id
        );
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Write], |token| {
                self.authed(self.http.delete(&url), token)
            })
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(FolderLeaveAnswer::NoRoute);
        }
        decode_ok(status, &text).map(FolderLeaveAnswer::Left)
    }

    /// `GET {base_url}/api/v1/sync/tasks?device_id=&since=`: the poll snapshot.
    pub async fn poll_tasks(&self, since: i64) -> Result<SyncNotificationsResponse, RelayError> {
        let url = format!(
            "{}/api/v1/sync/tasks?device_id={}&since={since}",
            self.base_url, self.device_id
        );
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                self.authed(self.http.get(&url), token)
            })
            .await?;
        decode_ok(status, &text)
    }

    /// `GET {base_url}/api/v1/folders/{folder_id}/manifest?cursor=&limit=`: one page.
    pub async fn manifest_page(
        &self,
        folder_id: &str,
        cursor: &str,
        limit: i64,
    ) -> Result<ManifestResponse, RelayError> {
        let encoded_cursor = urlencode(cursor);
        let url = format!(
            "{}/api/v1/folders/{folder_id}/manifest?limit={limit}&cursor={encoded_cursor}",
            self.base_url
        );
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                self.authed(self.http.get(&url), token)
            })
            .await?;
        decode_ok(status, &text)
    }

    /// `POST {base_url}/api/v1/uploads`.
    pub async fn upload_init(
        &self,
        req: &ChunkedUploadInitRequest,
    ) -> Result<ChunkedUploadInitResponse, RelayError> {
        let url = format!("{}/api/v1/uploads", self.base_url);
        let body = serde_json::to_vec(req).map_err(RelayError::Decode)?;
        let (status, text) = self
            .send_json_with_retry(&[Budget::Write], &url, &body)
            .await?;
        decode_ok(status, &text)
    }

    /// `PUT {base_url}/api/v1/uploads/{upload_id}/blocks/{index}`: a raw body
    /// with `X-Block-Hash`. The relay answers 400 on a hash mismatch.
    pub async fn upload_block(
        &self,
        upload_id: &str,
        index: i64,
        body: &[u8],
        block_hash: &str,
    ) -> Result<BlockUploadResponse, RelayError> {
        let url = format!(
            "{}/api/v1/uploads/{upload_id}/blocks/{index}",
            self.base_url
        );
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                // The upload client: a slow uplink would trip the read timeout.
                self.authed(self.http_upload.put(&url), token)
                    .header(CONTENT_TYPE, OCTET_STREAM)
                    .header(X_BLOCK_HASH, block_hash)
                    .body(body.to_vec())
            })
            .await?;
        decode_ok(status, &text)
    }

    /// `POST {base_url}/api/v1/uploads/{upload_id}/finalize` (empty body), on
    /// the upload client: the relay assembles the whole file before answering.
    pub async fn upload_finalize(
        &self,
        upload_id: &str,
    ) -> Result<FinalizeUploadResponse, RelayError> {
        let url = format!("{}/api/v1/uploads/{upload_id}/finalize", self.base_url);
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                self.authed(self.http_upload.post(&url), token)
            })
            .await?;
        decode_ok(status, &text)
    }

    /// `GET {base_url}/api/v1/files/{file_id}/blocks`: the block-download manifest.
    /// A `404` returns `Ok(None)` so the downloader takes the single-GET
    /// fallback; any other non-2xx is a typed error.
    pub async fn block_manifest(
        &self,
        file_id: &str,
    ) -> Result<Option<BlockManifestResponse>, RelayError> {
        let url = format!("{}/api/v1/files/{file_id}/blocks", self.base_url);
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                self.authed(self.http.get(&url), token)
            })
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        decode_ok(status, &text).map(Some)
    }

    /// `GET {base_url}/api/v1/files/{file_id}/blocks/{index}?device_id=`: one raw
    /// block, with the relay's `X-Block-Hash` header (empty when absent).
    pub async fn download_block(
        &self,
        file_id: &str,
        index: i64,
    ) -> Result<(Vec<u8>, String), RelayError> {
        let url = format!(
            "{}/api/v1/files/{file_id}/blocks/{index}?device_id={}",
            self.base_url, self.device_id
        );
        self.send_bytes_with_retry(&url).await
    }

    /// `GET {base_url}/api/v1/files/{file_id}?device_id=`: the whole-file
    /// single-GET fallback. Returns the raw bytes.
    pub async fn download_whole(&self, file_id: &str) -> Result<Vec<u8>, RelayError> {
        let url = format!(
            "{}/api/v1/files/{file_id}?device_id={}",
            self.base_url, self.device_id
        );
        let (bytes, _header) = self.send_bytes_with_retry(&url).await?;
        Ok(bytes)
    }

    /// `POST {base_url}/api/v1/sync/announce/batch`: metadata announces, up to
    /// [`ANNOUNCE_BATCH_MAX_ENTRIES`](super::wire::ANNOUNCE_BATCH_MAX_ENTRIES)
    /// per request, one answer each.
    pub async fn announce_batch(
        &self,
        entries: &[AnnounceRequest],
    ) -> Vec<ItemResult<AnnounceResponse>> {
        let url = format!("{}/api/v1/sync/announce/batch", self.base_url);
        self.send_batch(&url, entries, |entries| {
            serde_json::to_vec(&AnnounceBatchRequest { entries })
        })
        .await
    }

    /// `POST {base_url}/api/v1/uploads/batch`: stage one-block files, each into
    /// its own upload session that the finalize batch then publishes.
    pub async fn upload_stage_batch(&self, items: &[StageItem]) -> Vec<ItemResult<StageResult>> {
        let url = format!("{}/api/v1/uploads/batch", self.base_url);
        self.send_batch(&url, items, |items| {
            serde_json::to_vec(&StageBatchRequest {
                device_id: &self.device_id,
                items,
            })
        })
        .await
    }

    /// `POST {base_url}/api/v1/uploads/batch/finalize`: publish staged sessions,
    /// each as the single finalize route would.
    pub async fn upload_finalize_batch(
        &self,
        upload_ids: &[String],
    ) -> Vec<ItemResult<FinalizeUploadResponse>> {
        let url = format!("{}/api/v1/uploads/batch/finalize", self.base_url);
        self.send_batch(&url, upload_ids, |ids| {
            serde_json::to_vec(&FinalizeBatchRequest {
                upload_ids: ids.into_iter().map(String::as_str).collect(),
            })
        })
        .await
    }

    /// `GET {base_url}/api/v1/settings/{scope}`: one settings document.
    /// `scope` is `user` or `folder:<id>`. A `404` is the version-0 empty default.
    pub async fn get_settings(&self, scope: &str) -> Result<SettingsGetResponse, RelayError> {
        let url = format!("{}/api/v1/settings/{scope}", self.base_url);
        let (status, text) = self
            .send_authed_with_retry(&[], |token| self.authed(self.http.get(&url), token))
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(SettingsGetResponse::default());
        }
        decode_ok(status, &text)
    }

    /// `PUT {base_url}/api/v1/settings/{scope}`: whole-document CAS write based
    /// on `expected_version`. A `409` is [`PutSettingsOutcome::Conflict`].
    pub async fn put_settings(
        &self,
        scope: &str,
        expected_version: i64,
        payload: SettingsPayload,
    ) -> Result<PutSettingsOutcome, RelayError> {
        let url = format!("{}/api/v1/settings/{scope}", self.base_url);
        let req = SettingsPutRequest {
            expected_version,
            payload,
        };
        let body = serde_json::to_vec(&req).map_err(RelayError::Decode)?;
        let (status, text) = self
            .send_authed_with_retry(&[], |token| {
                self.authed(self.http.put(&url), token)
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        if status == StatusCode::CONFLICT {
            return Ok(PutSettingsOutcome::Conflict);
        }
        let resp: SettingsPutResponse = decode_ok(status, &text)?;
        Ok(PutSettingsOutcome::Committed(resp.version))
    }

    /// `GET {base_url}/api/v1/auth/config`, unauthenticated: the Google OAuth
    /// client credentials, fetched before sign-in.
    pub async fn auth_config(&self) -> Result<AuthConfigResponse, RelayError> {
        let url = format!("{}/api/v1/auth/config", self.base_url);
        let (status, text) = self.send_with_retry(&[], || self.http.get(&url)).await?;
        decode_ok(status, &text)
    }

    /// `POST {base_url}/api/v1/auth/nonce`, unauthenticated: a single-use nonce
    /// the sign-in's ID token must carry.
    pub async fn auth_nonce(&self) -> Result<SessionNonceResponse, RelayError> {
        let url = format!("{}/api/v1/auth/nonce", self.base_url);
        let (status, text) = self
            .send_with_retry(&[Budget::Auth], || self.http.post(&url))
            .await?;
        decode_ok(status, &text)
    }

    /// `POST {base_url}/api/v1/auth/session`, unauthenticated: open this
    /// device's session, returning the first JWT and its refresh token. A
    /// device over the account's limit is [`RelayError::DeviceLimitExceeded`].
    ///
    /// Sent once, never retried: the relay spends the nonce on the first attempt.
    pub async fn auth_session(
        &self,
        id_token: &str,
        nonce: &str,
        device_id: &str,
    ) -> Result<SessionSignInResponse, RelayError> {
        let req = SessionSignInRequest {
            id_token: id_token.to_owned(),
            nonce: nonce.to_owned(),
            device_id: device_id.to_owned(),
        };
        let url = format!("{}/api/v1/auth/session", self.base_url);
        let body = serde_json::to_vec(&req).map_err(RelayError::Decode)?;
        let (status, text) = self
            .send_unrepeatable(&[Budget::Auth], || {
                self.http
                    .post(&url)
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        decode_ok(status, &text)
    }

    /// `POST {base_url}/api/v1/auth/session/revoke`, unauthenticated: end the
    /// session `refresh_token` belongs to. The relay answers 200 for any token,
    /// so in practice only a transport or server failure is an error.
    pub async fn session_revoke(&self, refresh_token: &str) -> Result<(), RelayError> {
        let req = SessionRevokeRequest {
            refresh_token: refresh_token.to_owned(),
        };
        let url = format!("{}/api/v1/auth/session/revoke", self.base_url);
        let body = serde_json::to_vec(&req).map_err(RelayError::Decode)?;
        let (status, text) = self
            .send_with_retry(&[Budget::Auth], || {
                self.http
                    .post(&url)
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        decode_ok::<serde::de::IgnoredAny>(status, &text).map(|_| ())
    }

    /// `GET {base_url}/api/v1/devices`: the account's devices, each with its
    /// folder ids and online status.
    pub async fn list_devices(&self) -> Result<Vec<AccountDeviceInfo>, RelayError> {
        let url = format!("{}/api/v1/devices", self.base_url);
        let (status, text) = self
            .send_authed_with_retry(&[Budget::Read], |token| {
                self.authed(self.http.get(&url), token)
            })
            .await?;
        let resp: AccountDevicesResponse = decode_ok(status, &text)?;
        Ok(resp.devices)
    }

    /// `GET {base_url}/api/v1/billing/me`: this account's plan, usage and quota.
    pub async fn billing_me(&self) -> Result<BillingMeResponse, RelayError> {
        let url = format!("{}/api/v1/billing/me", self.base_url);
        let (status, text) = self
            .send_authed_with_retry(&[], |token| self.authed(self.http.get(&url), token))
            .await?;
        decode_ok(status, &text)
    }

    /// Attach `token` as the Bearer header. The caller resolves the token per
    /// request, since a 401 can refresh it.
    #[expect(
        clippy::unused_self,
        reason = "kept a method for call-site symmetry with the send_* family"
    )]
    fn authed(&self, builder: RequestBuilder, token: &str) -> RequestBuilder {
        builder.header(AUTHORIZATION, format!("Bearer {token}"))
    }

    /// Run a JSON-bodied authed POST through the retry budget, returning the
    /// `(status, body-text)` pair.
    async fn send_json_with_retry(
        &self,
        budgets: &[Budget],
        url: &str,
        body: &[u8],
    ) -> Result<(StatusCode, String), RelayError> {
        self.send_authed_with_retry(budgets, |token| {
            self.authed(self.http.post(url), token)
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_vec())
        })
        .await
    }

    /// The authed wrapper over [`Self::send_with_retry`]: on a 401 it recovers
    /// as [`Self::recover_from_401`] says and replays the request at most once.
    /// A 401 it cannot recover from is returned for the caller to classify.
    async fn send_authed_with_retry<F>(
        &self,
        budgets: &[Budget],
        build: F,
    ) -> Result<(StatusCode, String), RelayError>
    where
        F: Fn(&str) -> RequestBuilder,
    {
        let mut token = self.token.bearer().await;
        let mut refreshed = false;
        loop {
            let (status, text) = self.send_with_retry(budgets, || build(&token)).await?;
            if status != StatusCode::UNAUTHORIZED {
                return Ok((status, text));
            }
            let refusal = classify_non_2xx(status, &text);
            match self
                .recover_from_401(&token, &refusal, &mut refreshed)
                .await
            {
                Some(fresh) => token = fresh,
                None => return Ok((status, text)),
            }
        }
    }

    /// After a 401 (`refusal`) answered to `stale`: the token to replay the
    /// request with, or `None` to surface the refusal.
    ///
    /// A removed device's refusal ends its sign-in. Any other 401 refreshes the
    /// token once per call (`refreshed` records it). A static token, a second
    /// 401 and a failed refresh surface the refusal.
    async fn recover_from_401(
        &self,
        stale: &str,
        refusal: &RelayError,
        refreshed: &mut bool,
    ) -> Option<String> {
        let TokenSource::Provider(provider) = &self.token else {
            return None;
        };
        if matches!(refusal, RelayError::DeviceRemoved) {
            tracing::warn!(
                "relay refused this device as removed from its account; ending the sign-in"
            );
            provider.end_removed_sign_in(stale).await;
            return None;
        }
        if std::mem::replace(refreshed, true) {
            return None;
        }
        match provider.force_refresh(stale).await {
            Ok(fresh) => {
                tracing::info!("relay answered 401; token refreshed, retrying once");
                Some(fresh)
            }
            Err(e) => {
                tracing::warn!(error = %e, "relay answered 401 and force-refresh failed");
                None
            }
        }
    }

    /// The [`RETRY_DELAYS`] budget over a request-builder closure, behind the
    /// rate-limit gate of `budgets` (empty for an unmetered route). Retries
    /// retryable failures, waits out a typed 429 without spending an attempt,
    /// and returns the first non-retryable `(status, body-text)` pair.
    async fn send_with_retry<F>(
        &self,
        budgets: &[Budget],
        build: F,
    ) -> Result<(StatusCode, String), RelayError>
    where
        F: Fn() -> RequestBuilder,
    {
        let mut call = CallBudget::new(&self.throttle, budgets);
        loop {
            if let Some(reply) = call.attempt(&build).await? {
                return Ok((reply.status, reply.text));
            }
        }
    }

    /// One request the relay must not run twice, sent once behind the gate of
    /// `budgets`. Only a typed 429, refused before the route runs, is replayed.
    async fn send_unrepeatable<F>(
        &self,
        budgets: &[Budget],
        build: F,
    ) -> Result<(StatusCode, String), RelayError>
    where
        F: Fn() -> RequestBuilder,
    {
        let mut call = CallBudget::new(&self.throttle, budgets);
        loop {
            call.wait_turn().await?;
            let reply = send_once(build()).await?;
            if reply.status == StatusCode::TOO_MANY_REQUESTS && call.absorb_refusal(&reply).await {
                continue;
            }
            return Ok((reply.status, reply.text));
        }
    }

    /// One batch call over `elements`, answered per element in request order.
    ///
    /// The elements travel in windows of at most the size the route takes
    /// ([`BatchCaps`]), and each window gets the attempt budget of a single
    /// call; a round resends only the elements still unanswered. A
    /// `batch_too_large` refusal shrinks the window without spending an
    /// attempt. A request that fails for good settles every unanswered element
    /// on that failure. Batch routes use the upload client.
    async fn send_batch<E, T>(
        &self,
        url: &str,
        elements: &[E],
        body_of: impl Fn(Vec<&E>) -> Result<Vec<u8>, serde_json::Error>,
    ) -> Vec<ItemResult<T>>
    where
        T: serde::de::DeserializeOwned,
    {
        let mut call = CallBudget::new(&self.throttle, &Budget::BATCH);
        let mut progress = BatchProgress::new(elements.len());
        let mut token = self.token.bearer().await;
        let mut refreshed = false;
        while !progress.is_done() {
            let (ids, opens_window) = progress.next_round(self.batch_caps.get(url));
            if opens_window {
                call.open_window();
            }
            let round = match body_of(ids.iter().map(|&i| &elements[i]).collect()) {
                Ok(body) => {
                    self.batch_round(&mut call, url, &body, &token, ids.len())
                        .await
                }
                Err(e) => Err(RelayError::Decode(e)),
            };
            let round = match round {
                Err(refusal) if refusal.refuses_the_sign_in() => {
                    match self
                        .recover_from_401(&token, &refusal, &mut refreshed)
                        .await
                    {
                        Some(fresh) => {
                            token = fresh;
                            Ok(Round::Again)
                        }
                        None => Err(refusal),
                    }
                }
                Ok(Round::TooLarge { max_items, body }) => match split_size(ids.len(), max_items) {
                    Some(cap) => {
                        if max_items.is_some() {
                            self.batch_caps.lower(url, cap);
                        }
                        progress.shrink_window(cap);
                        Ok(Round::Again)
                    }
                    None => Ok(Round::Answered(refused_whole(ids.len(), &body))),
                },
                other => other,
            };
            progress.apply(&mut call, round).await;
        }
        progress.finish()
    }

    /// One round of [`Self::send_batch`]: see [`Round`]. `Err` is a failure
    /// that ends the call (the budget spent, a terminal status, an answer that
    /// does not match the request).
    async fn batch_round<T>(
        &self,
        call: &mut CallBudget<'_>,
        url: &str,
        body: &[u8],
        token: &str,
        sent: usize,
    ) -> RoundResult<T>
    where
        T: serde::de::DeserializeOwned,
    {
        let build = || {
            self.authed(self.http_upload.post(url), token)
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_vec())
        };
        let Some(reply) = call.attempt(&build).await? else {
            return Ok(Round::Again);
        };
        if reply.status == StatusCode::PAYLOAD_TOO_LARGE {
            let refusal: BatchTooLargeResponse =
                serde_json::from_str(&reply.text).unwrap_or_default();
            if refusal.code == CODE_BATCH_TOO_LARGE {
                return Ok(Round::TooLarge {
                    max_items: (refusal.max_items > 0).then_some(refusal.max_items),
                    body: reply.text,
                });
            }
        }
        let response: BatchResponse<T> = decode_ok(reply.status, &reply.text)?;
        if response.results.len() != sent {
            return Err(RelayError::Decode(serde::de::Error::custom(format!(
                "batch answered {} results for {sent} elements",
                response.results.len()
            ))));
        }
        Ok(Round::Answered(
            response.results.into_iter().map(item_result).collect(),
        ))
    }

    /// The raw-bytes counterpart of [`Self::send_authed_with_retry`] for the
    /// block and whole-file GETs, with the same 401 recovery.
    async fn send_bytes_with_retry(&self, url: &str) -> Result<(Vec<u8>, String), RelayError> {
        let mut token = self.token.bearer().await;
        let mut refreshed = false;
        loop {
            match self.send_bytes_with_budget(url, &token).await {
                Err(refusal) if refusal.refuses_the_sign_in() => {
                    match self
                        .recover_from_401(&token, &refusal, &mut refreshed)
                        .await
                    {
                        Some(fresh) => token = fresh,
                        None => return Err(refusal),
                    }
                }
                other => return other,
            }
        }
    }

    /// One retry budget of the raw-bytes GET with a fixed token, behind the
    /// read tier's gate. Returns the body and the `X-Block-Hash` header.
    async fn send_bytes_with_budget(
        &self,
        url: &str,
        token: &str,
    ) -> Result<(Vec<u8>, String), RelayError> {
        let mut call = CallBudget::new(&self.throttle, &[Budget::Read]);
        loop {
            call.wait_turn().await?;

            // The download client: a large body can stream for minutes.
            let resp = match self.authed(self.http_download.get(url), token).send().await {
                Ok(r) => r,
                Err(e) => {
                    let e = classify_transport(e);
                    if !e.is_retryable() {
                        return Err(e);
                    }
                    call.spend_attempt(e, None).await?;
                    continue;
                }
            };

            let status = resp.status();
            if status.is_success() {
                let header = resp
                    .headers()
                    .get(X_BLOCK_HASH)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                // A body-read stall is transient, not a terminal `Body` error.
                let bytes = resp.bytes().await.map_err(classify_transport)?;
                return Ok((bytes.to_vec(), header));
            }
            let retry_after = retry_after_of(&resp);
            let reply = Reply {
                status,
                text: resp.text().await.unwrap_or_default(),
                retry_after,
            };
            if status == StatusCode::TOO_MANY_REQUESTS && call.absorb_refusal(&reply).await {
                continue;
            }
            if !is_retryable_status(status) {
                return Err(classify_non_2xx(status, &reply.text));
            }
            let code = status.as_u16();
            call.spend_attempt(RelayError::RetryableStatus { code }, reply.retry_after)
                .await?;
        }
    }
}

/// What one round of a batch call came back with.
enum Round<T> {
    /// The relay answered, one result per element sent, in order.
    Answered(Vec<Result<T, RelayError>>),
    /// The call goes again with the same elements.
    Again,
    /// The relay refused the request as too large (`batch_too_large`);
    /// `max_items` is the count it named, if any, and `body` the answer.
    TooLarge {
        max_items: Option<usize>,
        body: String,
    },
}

/// A round, or a failure that ends the call for every element still
/// unanswered.
type RoundResult<T> = Result<Round<T>, RelayError>;

/// The size to resend a too-large batch of `sent` elements at: the count the
/// relay named, or half. `None` for a single element.
fn split_size(sent: usize, max_items: Option<usize>) -> Option<usize> {
    match max_items {
        Some(cap) if (1..sent).contains(&cap) => Some(cap),
        _ if sent > 1 => Some(sent / 2),
        _ => None,
    }
}

/// The answers for a too-large batch that cannot be split: each element fails
/// with a terminal 413.
fn refused_whole<T>(sent: usize, body: &str) -> Vec<Result<T, RelayError>> {
    (0..sent)
        .map(|_| {
            Err(RelayError::Terminal4xx {
                code: 413,
                body: body.to_owned(),
            })
        })
        .collect()
}

/// The most elements each batch route takes, per route URL, learned from its
/// `batch_too_large` refusals. Shared by every clone of the client.
#[derive(Debug, Default)]
struct BatchCaps(Mutex<HashMap<String, usize>>);

impl BatchCaps {
    /// The most elements to send `route` in one request (`usize::MAX` until it
    /// has refused one).
    fn get(&self, route: &str) -> usize {
        self.lock().get(route).copied().unwrap_or(usize::MAX)
    }

    /// Record that `route` takes at most `cap` elements. A cap only ever
    /// shrinks.
    fn lower(&self, route: &str, cap: usize) {
        let mut caps = self.lock();
        let slot = caps.entry(route.to_owned()).or_insert(cap);
        *slot = (*slot).min(cap);
    }

    /// Lock the sizes, ignoring poison: no code path leaves them half-written.
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, usize>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Where one batch call stands: the answers settled so far, and the unanswered
/// elements in request order with their last retryable failure. The leading
/// `window` of them share one attempt budget.
struct BatchProgress<T> {
    answers: Vec<Option<ItemResult<T>>>,
    unanswered: Vec<(usize, Option<RelayError>)>,
    window: usize,
}

impl<T> BatchProgress<T> {
    fn new(elements: usize) -> Self {
        Self {
            answers: (0..elements).map(|_| None).collect(),
            unanswered: (0..elements).map(|i| (i, None)).collect(),
            window: 0,
        }
    }

    fn is_done(&self) -> bool {
        self.unanswered.is_empty()
    }

    /// The elements the next round sends: the current window, or a new window
    /// of at most `cap` elements, which the `bool` reports so the caller gives
    /// it a fresh attempt budget.
    fn next_round(&mut self, cap: usize) -> (Vec<usize>, bool) {
        let opens = self.window == 0;
        let size = if opens {
            self.unanswered.len()
        } else {
            self.window
        };
        self.window = size.min(cap);
        let ids = self.unanswered[..self.window]
            .iter()
            .map(|(i, _)| *i)
            .collect();
        (ids, opens)
    }

    /// The relay refused the window as too large: its first `cap` elements
    /// stay in it, the rest go back to waiting for a later window.
    fn shrink_window(&mut self, cap: usize) {
        self.window = self.window.min(cap);
    }

    /// Take in one round: spend an attempt of `call` when an element is left to
    /// resend, and settle the unanswered elements once the budget is spent or
    /// the request failed for good.
    async fn apply(&mut self, call: &mut CallBudget<'_>, round: RoundResult<T>) {
        match round {
            // A too-large refusal reaches here only as `Again` or `Answered`:
            // `send_batch` resolves it first.
            Ok(Round::Again | Round::TooLarge { .. }) => {}
            Ok(Round::Answered(replies)) => {
                if let Some(failure) = self.record(replies)
                    && call.spend_attempt(failure, None).await.is_err()
                {
                    self.give_up();
                }
            }
            Err(failure) => self.fail_unanswered(failure),
        }
    }

    /// Record a round's answers, one per element of the window: a retryable
    /// status keeps the element in the window, any other answer settles it.
    /// Returns the failure to spend an attempt on, `None` once settled.
    fn record(&mut self, replies: Vec<Result<T, RelayError>>) -> Option<RelayError> {
        let mut spent = None;
        let not_sent = self
            .unanswered
            .split_off(replies.len().min(self.unanswered.len()));
        for ((i, _), reply) in std::mem::take(&mut self.unanswered)
            .into_iter()
            .zip(replies)
        {
            match reply {
                Err(RelayError::RetryableStatus { code }) => {
                    spent.get_or_insert(code);
                    self.unanswered
                        .push((i, Some(RelayError::RetryableStatus { code })));
                }
                settled => self.answers[i] = Some(settled.map_err(Arc::new)),
            }
        }
        self.window = self.unanswered.len();
        self.unanswered.extend(not_sent);
        spent.map(|code| RelayError::RetryableStatus { code })
    }

    /// The window's attempt budget is spent: each of its unanswered elements
    /// settles on its last retryable failure.
    fn give_up(&mut self) {
        let window = std::mem::take(&mut self.window);
        for (i, last) in self.unanswered.drain(..window).collect::<Vec<_>>() {
            self.answers[i] = Some(Err(Arc::new(last.unwrap_or_else(unanswered_element))));
        }
    }

    /// The request failed as a whole: every element still unanswered settles
    /// on that one failure.
    fn fail_unanswered(&mut self, failure: RelayError) {
        let failure = Arc::new(failure);
        for (i, _) in std::mem::take(&mut self.unanswered) {
            self.answers[i] = Some(Err(Arc::clone(&failure)));
        }
    }

    fn finish(self) -> Vec<ItemResult<T>> {
        self.answers
            .into_iter()
            .map(|answer| answer.unwrap_or_else(|| Err(Arc::new(unanswered_element()))))
            .collect()
    }
}

/// One relay answer, read whole: the status, the body text, and the
/// `Retry-After` in delay-seconds form (an HTTP-date reads as absent).
struct Reply {
    status: StatusCode,
    text: String,
    retry_after: Option<Duration>,
}

/// What a 429 asks of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The account's budget for this tier is spent: pause the whole tier.
    RateLimited { budget: Budget, wait: Duration },
    /// The account holds its maximum of open upload sessions: back this one
    /// session open off.
    UploadSlots { wait: Duration },
}

impl Refusal {
    /// Read a 429's typed body. `None` when it is not one of the relay's typed
    /// refusals, which the caller handles as a plain retryable status.
    fn parse(reply: &Reply) -> Option<Self> {
        let body = serde_json::from_str::<TooManyRequestsResponse>(&reply.text).ok()?;
        let wait = match body.retry_after_seconds {
            0 => reply.retry_after.unwrap_or(Duration::from_secs(1)),
            secs => Duration::from_secs(secs),
        };
        match body.code.as_str() {
            CODE_RATE_LIMITED => Some(Self::RateLimited {
                budget: Budget::from_wire(&body.tier)?,
                wait,
            }),
            CODE_TOO_MANY_UPLOADS => Some(Self::UploadSlots { wait }),
            _ => None,
        }
    }
}

/// One call's standing against the retry budget and the rate-limit gate: the
/// attempts its failures spent, and the time it spent waiting on the relay's
/// refusals, which spends no attempt but is bounded by [`MAX_THROTTLED_WAIT`].
struct CallBudget<'a> {
    throttle: &'a Throttle,
    budgets: &'a [Budget],
    failures: usize,
    throttled: Duration,
    next_slot_wait: Option<Duration>,
}

impl<'a> CallBudget<'a> {
    fn new(throttle: &'a Throttle, budgets: &'a [Budget]) -> Self {
        Self {
            throttle,
            budgets,
            failures: 0,
            throttled: Duration::ZERO,
            next_slot_wait: None,
        }
    }

    /// Start a new batch window: reset the attempts, but keep the throttled
    /// time, since [`MAX_THROTTLED_WAIT`] bounds the whole call.
    fn open_window(&mut self) {
        self.failures = 0;
    }

    /// One attempt: wait for the turn, send, and return a success or
    /// non-retryable answer. `Ok(None)` when the call goes again; `Err` once no
    /// attempt remains or on a non-retryable transport failure.
    async fn attempt(
        &mut self,
        build: &impl Fn() -> RequestBuilder,
    ) -> Result<Option<Reply>, RelayError> {
        self.wait_turn().await?;
        let (failure, retry_after) = match send_once(build()).await {
            Ok(reply) if reply.status == StatusCode::TOO_MANY_REQUESTS => {
                if self.absorb_refusal(&reply).await {
                    return Ok(None);
                }
                (RelayError::RetryableStatus { code: 429 }, reply.retry_after)
            }
            Ok(reply) if !is_retryable_status(reply.status) => return Ok(Some(reply)),
            Ok(reply) => (
                RelayError::RetryableStatus {
                    code: reply.status.as_u16(),
                },
                reply.retry_after,
            ),
            Err(e) if e.is_retryable() => (e, None),
            Err(e) => return Err(e),
        };
        self.spend_attempt(failure, retry_after).await?;
        Ok(None)
    }

    /// Before an attempt: wait until the call's budgets are all open, and give
    /// up once the call has waited on refusals for [`MAX_THROTTLED_WAIT`].
    async fn wait_turn(&mut self) -> Result<(), RelayError> {
        self.throttled += self.throttle.wait_open(self.budgets).await;
        if self.throttled >= MAX_THROTTLED_WAIT {
            return Err(RelayError::Throttled {
                waited: self.throttled,
            });
        }
        Ok(())
    }

    /// After a 429: wait out a typed refusal and return true, so the caller
    /// replays without spending an attempt; false for an untyped 429. A rate
    /// limit pauses the tier the relay named.
    async fn absorb_refusal(&mut self, reply: &Reply) -> bool {
        match Refusal::parse(reply) {
            Some(Refusal::RateLimited { budget, wait }) => {
                tracing::debug!(
                    tier = budget.wire_name(),
                    ?wait,
                    "relay rate limit; pausing the tier"
                );
                self.throttle.pause(budget, wait);
                self.throttled += self.throttle.wait_open(&[budget]).await;
                true
            }
            Some(Refusal::UploadSlots { wait }) => {
                let wait = self
                    .next_slot_wait
                    .map_or(wait, |last| (last * 2).max(wait))
                    .min(MAX_SINGLE_REFUSAL_WAIT);
                tracing::debug!(?wait, "relay refused a new upload session; backing off");
                self.next_slot_wait = Some(wait);
                tokio::time::sleep(wait).await;
                self.throttled += wait;
                true
            }
            None => false,
        }
    }

    /// Spend one attempt on a retryable failure: return it once none remain,
    /// otherwise sleep the budget's next delay, or the relay's Retry-After
    /// when that is longer (capped at [`MAX_SINGLE_REFUSAL_WAIT`]).
    async fn spend_attempt(
        &mut self,
        failure: RelayError,
        retry_after: Option<Duration>,
    ) -> Result<(), RelayError> {
        self.failures += 1;
        let Some(delay) = RETRY_DELAYS.get(self.failures) else {
            return Err(failure);
        };
        let asked = retry_after.unwrap_or_default().min(MAX_SINGLE_REFUSAL_WAIT);
        tokio::time::sleep((*delay).max(asked)).await;
        Ok(())
    }
}

/// Build the pooled control-plane client ([`CONNECT_TIMEOUT`],
/// [`READ_TIMEOUT`] and a total [`CONTROL_TIMEOUT`]). Also used by the token
/// refresh and OAuth clients.
pub(crate) fn build_http() -> Result<reqwest::Client, RelayError> {
    crate::tls::http_client_builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .timeout(CONTROL_TIMEOUT)
        .build()
        .map_err(RelayError::Build)
}

/// Build the pooled download client ([`CONNECT_TIMEOUT`] and [`READ_TIMEOUT`],
/// no total deadline), so a flowing download is never cut.
fn build_download_http() -> Result<reqwest::Client, RelayError> {
    crate::tls::http_client_builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(RelayError::Build)
}

/// Build the pooled upload client ([`CONNECT_TIMEOUT`] and a total
/// [`UPLOAD_TIMEOUT`], no read timeout), for request phases that run long.
fn build_upload_http() -> Result<reqwest::Client, RelayError> {
    crate::tls::http_client_builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(UPLOAD_TIMEOUT)
        .build()
        .map_err(RelayError::Build)
}

/// One request attempt: send the prepared builder and read the full body text.
async fn send_once(builder: RequestBuilder) -> Result<Reply, RelayError> {
    let resp = builder.send().await.map_err(classify_transport)?;
    let status = resp.status();
    let retry_after = retry_after_of(&resp);
    // A mid-body stall is a timeout, so it classifies as transient.
    let text = resp.text().await.map_err(classify_transport)?;
    Ok(Reply {
        status,
        text,
        retry_after,
    })
}

/// The response's `Retry-After` in its delay-seconds form.
fn retry_after_of(resp: &reqwest::Response) -> Option<Duration> {
    resp.headers()
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
        .map(Duration::from_secs)
}

/// Decode a JSON success body, or map a non-2xx `(status, body)` to a typed
/// error.
fn decode_ok<T: serde::de::DeserializeOwned>(
    status: StatusCode,
    body: &str,
) -> Result<T, RelayError> {
    if status.is_success() {
        return serde_json::from_str(body).map_err(RelayError::Decode);
    }
    Err(classify_non_2xx(status, body))
}

/// One batch element's answer as the single route's answer would have
/// classified: `ok` is the value, `error` maps through [`item_error`].
fn item_result<T>(result: BatchItemResult<T>) -> Result<T, RelayError> {
    match result {
        BatchItemResult::Ok(value) => Ok(value),
        BatchItemResult::Error(e) => Err(item_error(&e)),
    }
}

/// Map a failed batch element to a [`RelayError`] as the single route would:
/// retryable, a typed refusal, or a [`RelayError::Terminal4xx`] with body
/// `"<code>: <error>"`.
fn item_error(e: &BatchItemError) -> RelayError {
    if is_retryable_code(e.http_status) {
        RelayError::RetryableStatus {
            code: e.http_status,
        }
    } else if let Some(typed) = typed_refusal(e.http_status, &e.code) {
        typed
    } else {
        RelayError::Terminal4xx {
            code: e.http_status,
            body: format!("{}: {}", e.code, e.error),
        }
    }
}

/// The typed refusal a status and `code` name: a 409 `parent_unknown`, or a
/// 413 `file_too_large` or `storage_quota_exceeded`. `None` for any other pair.
fn typed_refusal(status: u16, code: &str) -> Option<RelayError> {
    match (status, code) {
        (409, CODE_PARENT_UNKNOWN) => Some(RelayError::ParentUnknown),
        (413, CODE_FILE_TOO_LARGE) => Some(RelayError::FileTooLarge),
        (413, CODE_STORAGE_QUOTA_EXCEEDED) => Some(RelayError::StorageQuotaExceeded),
        _ => None,
    }
}

/// The failure of an element no round settled; unreachable in practice, it
/// keeps the per-element answer total.
fn unanswered_element() -> RelayError {
    RelayError::Decode(serde::de::Error::custom(
        "the relay left a batch element unanswered",
    ))
}

/// Map a non-2xx `(status, body)` to a typed error. A 401, 403, 409 or 413 is
/// typed further by the `code` its body carries.
fn classify_non_2xx(status: StatusCode, body: &str) -> RelayError {
    match status.as_u16() {
        401 if error_code_of(body) == CODE_DEVICE_REMOVED => RelayError::DeviceRemoved,
        401 => RelayError::Unauthorized,
        code if is_retryable_code(code) => RelayError::RetryableStatus { code },
        code if let Some(typed) = typed_refusal(code, &error_code_of(body)) => typed,
        403 if let Some(limit) = device_limit_of(body) => limit,
        code => RelayError::Terminal4xx {
            code,
            body: body.to_owned(),
        },
    }
}

/// The stable `code` of a single route's error body (`{error, code}`), `""`
/// when the body carries none or is not the relay's JSON.
pub(crate) fn error_code_of(body: &str) -> String {
    #[derive(serde::Deserialize)]
    struct ErrorBody {
        #[serde(default)]
        code: String,
    }
    serde_json::from_str::<ErrorBody>(body)
        .map(|b| b.code)
        .unwrap_or_default()
}

/// Percent-encode the opaque manifest cursor for the query string, so the
/// relay reads back exactly the bytes it issued.
fn urlencode(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            // Writing to a String is infallible; the Result is discarded.
            other => {
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// True if the status is retryable. See [`is_retryable_code`].
fn is_retryable_status(status: StatusCode) -> bool {
    is_retryable_code(status.as_u16())
}

/// True if a status code is retryable: 408 (RFC 9110 section 15.5.9), 429, or
/// any 5xx.
fn is_retryable_code(code: u16) -> bool {
    code == 408 || code == 429 || (500..600).contains(&code)
}

/// Map a reqwest transport error to a [`RelayError`]: timeout, connect and
/// request errors are [`RelayError::Transient`], anything else [`RelayError::Body`].
fn classify_transport(e: reqwest::Error) -> RelayError {
    if e.is_timeout() || e.is_connect() || e.is_request() {
        RelayError::Transient(e)
    } else {
        RelayError::Body(e)
    }
}

/// The [`RelayError::DeviceLimitExceeded`] a 403 body carries, `None` when the
/// body is not the structured device-limit refusal.
fn device_limit_of(body: &str) -> Option<RelayError> {
    let parsed = serde_json::from_str::<DeviceLimitErrorResponse>(body).unwrap_or_default();
    (parsed.code == CODE_DEVICE_LIMIT_EXCEEDED).then_some(RelayError::DeviceLimitExceeded {
        current: parsed.current,
        max: parsed.max,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::wire::AnnounceStatus;

    fn ok_body() -> &'static str {
        r#"{"status":"registered","device_id":"abc"}"#
    }

    #[test]
    fn classify_200_ok() {
        let r = decode_ok::<RegisterResponse>(StatusCode::OK, ok_body()).unwrap();
        assert_eq!(r.status, "registered");
        assert_eq!(r.device_id, "abc");
    }

    #[test]
    fn classify_200_bad_body_is_decode_error() {
        let e = decode_ok::<RegisterResponse>(StatusCode::OK, "not json").unwrap_err();
        assert!(matches!(e, RelayError::Decode(_)));
        assert!(!e.is_retryable());
    }

    #[test]
    fn classify_401_unauthorized() {
        let e = decode_ok::<RegisterResponse>(StatusCode::UNAUTHORIZED, "").unwrap_err();
        assert!(matches!(e, RelayError::Unauthorized));
        assert!(!e.is_retryable());
    }

    #[test]
    fn a_401_naming_a_removed_device_is_typed() {
        let body = r#"{"error":"the device was removed from its account","code":"device_removed"}"#;
        let e = decode_ok::<RegisterResponse>(StatusCode::UNAUTHORIZED, body).unwrap_err();
        assert!(matches!(e, RelayError::DeviceRemoved));
        assert!(e.refuses_the_sign_in());
        assert!(!e.is_retryable());
    }

    /// A relay that answers every request as the removed device's.
    async fn removed_device_relay(requests: Arc<std::sync::atomic::AtomicUsize>) -> String {
        let app = axum::Router::new().fallback(move || {
            let requests = Arc::clone(&requests);
            async move {
                requests.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (
                    axum::http::StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({
                        "error": "the device was removed from its account",
                        "code": "device_removed"
                    })),
                )
            }
        });
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    /// A removed device's refusal ends the sign-in it answered without a
    /// refresh or a replay: the relay is asked once.
    #[tokio::test]
    async fn a_removed_device_refusal_ends_the_sign_in_without_a_refresh() {
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let relay = removed_device_relay(Arc::clone(&requests)).await;
        let dir = std::env::temp_dir().join(format!(
            "syncden-client-removed-{}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        crate::token_store::store(
            &dir,
            &crate::token_store::StoredTokens {
                relay_refresh_token: "srt".to_owned(),
                relay_jwt: "removed-jwt".to_owned(),
                ..Default::default()
            },
        )
        .unwrap();
        let provider = Arc::new(TokenProvider::load(
            &dir,
            relay.clone(),
            "dev-1".to_owned(),
            Arc::default(),
            None,
        ));
        let client = RelayClient::with_provider(
            relay,
            Arc::clone(&provider),
            "dev-1".to_owned(),
            "host".to_owned(),
        )
        .unwrap();

        let e = client.list_devices().await.unwrap_err();
        assert!(matches!(e, RelayError::DeviceRemoved));
        assert_eq!(
            requests.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "neither a refresh nor a replay"
        );
        assert!(!provider.authenticated().await, "the sign-in ended");
        assert!(crate::token_store::load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classify_structured_403_device_limit() {
        let body = r#"{"error":"device limit exceeded","code":"device_limit_exceeded","current":3,"max":3}"#;
        let e = decode_ok::<RegisterResponse>(StatusCode::FORBIDDEN, body).unwrap_err();
        assert!(
            matches!(e, RelayError::DeviceLimitExceeded { current: 3, max: 3 }),
            "expected DeviceLimitExceeded {{3,3}}, got {e:?}"
        );
        assert!(!e.is_retryable());
    }

    #[test]
    fn a_register_403_without_the_device_code_is_a_terminal_4xx() {
        let e = decode_ok::<RegisterResponse>(StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#)
            .unwrap_err();
        assert!(
            matches!(e, RelayError::Terminal4xx { code: 403, .. }),
            "got {e:?}"
        );
        assert!(!e.is_retryable());
    }

    #[test]
    fn an_empty_register_403_is_a_terminal_4xx_not_a_panic() {
        let e = decode_ok::<RegisterResponse>(StatusCode::FORBIDDEN, "").unwrap_err();
        assert!(
            matches!(e, RelayError::Terminal4xx { code: 403, .. }),
            "got {e:?}"
        );
    }

    #[test]
    fn classify_429_and_503_are_retryable_status() {
        let e429 = decode_ok::<RegisterResponse>(StatusCode::TOO_MANY_REQUESTS, "").unwrap_err();
        assert!(matches!(e429, RelayError::RetryableStatus { code: 429 }));
        assert!(e429.is_retryable());

        let e503 = decode_ok::<RegisterResponse>(StatusCode::SERVICE_UNAVAILABLE, "").unwrap_err();
        assert!(matches!(e503, RelayError::RetryableStatus { code: 503 }));
        assert!(e503.is_retryable());
    }

    #[test]
    fn classify_404_is_terminal_4xx() {
        let e = decode_ok::<RegisterResponse>(StatusCode::NOT_FOUND, "nope").unwrap_err();
        assert!(
            matches!(&e, RelayError::Terminal4xx { code: 404, body } if body == "nope"),
            "expected Terminal4xx {{404, \"nope\"}}, got {e:?}"
        );
        assert!(!e.is_retryable());
    }

    #[test]
    fn is_retryable_status_matrix() {
        assert!(is_retryable_status(StatusCode::REQUEST_TIMEOUT));
        assert!(is_retryable_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable_status(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(is_retryable_status(StatusCode::SERVICE_UNAVAILABLE));
        assert!(!is_retryable_status(StatusCode::OK));
        assert!(!is_retryable_status(StatusCode::FORBIDDEN));
        assert!(!is_retryable_status(StatusCode::NOT_FOUND));
    }

    /// A link that accepts the connection but never answers surfaces as a
    /// retryable `Transient` instead of hanging. Paused time runs the real
    /// timeouts in milliseconds.
    #[tokio::test(start_paused = true)]
    async fn poll_against_stalled_link_is_bounded_and_transient() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            // Accept and hold every connection, answering nothing.
            let mut held = Vec::new();
            while let Ok((sock, _)) = listener.accept() {
                held.push(sock);
            }
        });

        let client = RelayClient::new(
            format!("http://{addr}"),
            "tok".to_owned(),
            "dev123".to_owned(),
        )
        .unwrap();
        let err = client.poll_tasks(0).await.unwrap_err();
        assert!(
            matches!(err, RelayError::Transient(_)),
            "a stalled link must classify as retryable Transient (offline/network), got {err:?}"
        );
    }

    /// A body that stalls after the headers also classifies as retryable
    /// `Transient`, not a terminal `Body` error.
    #[tokio::test(start_paused = true)]
    async fn poll_with_stalled_response_body_is_transient_not_terminal() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok((mut sock, _)) = listener.accept() {
                // Send a 200 with a Content-Length never fulfilled, then stall.
                let mut buf = [0_u8; 1024];
                let _ = sock.read(&mut buf);
                let _ =
                    sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{\"partial\":");
                let _ = sock.flush();
                held.push(sock); // keep the socket open, body incomplete
            }
        });

        let client = RelayClient::new(
            format!("http://{addr}"),
            "tok".to_owned(),
            "dev123".to_owned(),
        )
        .unwrap();
        let err = client.poll_tasks(0).await.unwrap_err();
        assert!(
            matches!(err, RelayError::Transient(_)),
            "a stalled response BODY must be retryable Transient (offline), not terminal Body; got {err:?}"
        );
        assert!(
            err.is_retryable(),
            "body-stall must be retryable, got {err:?}"
        );
    }

    #[test]
    fn new_client_builds() {
        let c = RelayClient::new(
            "http://localhost:9997".to_owned(),
            "tok".to_owned(),
            "dev123".to_owned(),
        );
        assert!(c.is_ok_and(|c| c.device_id() == "dev123"));
    }

    #[test]
    fn urlencode_escapes_every_reserved_char() {
        assert_eq!(urlencode("dir/sub file.txt"), "dir%2Fsub%20file.txt");
        assert_eq!(urlencode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(urlencode(""), "");
        // The relay's cursor alphabet (base64url) passes through untouched, so
        // the token it reads back is byte-for-byte the one it minted.
        assert_eq!(
            urlencode("eyJwIjoiYSIsImkiOiJiIn0"),
            "eyJwIjoiYSIsImkiOiJiIn0"
        );
    }

    /// A 429 as `send_once` hands it over.
    fn refusal(body: &str, retry_after: Option<u64>) -> Reply {
        Reply {
            status: StatusCode::TOO_MANY_REQUESTS,
            text: body.to_owned(),
            retry_after: retry_after.map(Duration::from_secs),
        }
    }

    const WRITE_LIMITED: &str = r#"{"error":"rate limit exceeded","code":"rate_limited","tier":"write","retry_after_seconds":2}"#;

    #[test]
    fn a_rate_limit_refusal_names_its_tier_and_wait() {
        assert_eq!(
            Refusal::parse(&refusal(WRITE_LIMITED, Some(2))),
            Some(Refusal::RateLimited {
                budget: Budget::Write,
                wait: Duration::from_secs(2)
            })
        );
    }

    #[test]
    fn a_refused_session_open_is_its_own_refusal() {
        let body = r#"{"error":"too many concurrent chunked uploads","code":"too_many_uploads","retry_after_seconds":1}"#;
        assert_eq!(
            Refusal::parse(&refusal(body, Some(1))),
            Some(Refusal::UploadSlots {
                wait: Duration::from_secs(1)
            })
        );
    }

    #[test]
    fn a_refusal_without_a_body_wait_falls_back_to_the_header() {
        let body = r#"{"code":"rate_limited","tier":"read"}"#;
        assert_eq!(
            Refusal::parse(&refusal(body, Some(7))),
            Some(Refusal::RateLimited {
                budget: Budget::Read,
                wait: Duration::from_secs(7)
            })
        );
    }

    #[test]
    fn an_untyped_429_is_no_refusal() {
        assert_eq!(
            Refusal::parse(&refusal("<html>slow down</html>", Some(3))),
            None
        );
        assert_eq!(Refusal::parse(&refusal("", None)), None);
    }

    #[test]
    fn a_rate_limit_on_an_unknown_tier_is_no_refusal() {
        let body = r#"{"code":"rate_limited","tier":"uploads","retry_after_seconds":1}"#;
        assert_eq!(Refusal::parse(&refusal(body, None)), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_rate_limit_pauses_the_tier_for_every_call_and_spends_no_attempt() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[Budget::Write]);
        let start = tokio::time::Instant::now();
        assert!(call.absorb_refusal(&refusal(WRITE_LIMITED, Some(2))).await);
        assert_eq!(start.elapsed(), Duration::from_secs(2));
        assert_eq!(call.failures, 0, "a pause is not a failed attempt");

        // Another call on the tier, paused by the first one's refusal.
        throttle.pause(Budget::Write, Duration::from_secs(3));
        let mut other = CallBudget::new(&throttle, &[Budget::Write]);
        other.wait_turn().await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_session_open_doubles_its_wait() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[Budget::Write]);
        let body = r#"{"code":"too_many_uploads","retry_after_seconds":1}"#;
        let start = tokio::time::Instant::now();
        for _ in 0..3 {
            assert!(call.absorb_refusal(&refusal(body, Some(1))).await);
        }
        assert_eq!(start.elapsed(), Duration::from_secs(1 + 2 + 4));
        assert_eq!(
            throttle.paused_until(Budget::Write),
            None,
            "a refused session open leaves the rest of the tier open"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_untyped_429_is_left_to_the_attempt_budget() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[Budget::Write]);
        assert!(!call.absorb_refusal(&refusal("", None)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn the_fourth_failure_is_returned() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[]);
        for _ in 0..3 {
            call.spend_attempt(RelayError::RetryableStatus { code: 503 }, None)
                .await
                .unwrap();
        }
        let err = call
            .spend_attempt(RelayError::RetryableStatus { code: 503 }, None)
            .await
            .unwrap_err();
        assert!(matches!(err, RelayError::RetryableStatus { code: 503 }));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_waits_the_longer_of_the_budget_delay_and_retry_after() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[]);
        let start = tokio::time::Instant::now();
        call.spend_attempt(
            RelayError::RetryableStatus { code: 503 },
            Some(Duration::from_secs(5)),
        )
        .await
        .unwrap();
        assert_eq!(
            start.elapsed(),
            Duration::from_secs(5),
            "Retry-After 5s beats the 1s delay"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_throttled_past_the_cap_gives_up() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &[Budget::Write]);
        throttle.pause(Budget::Write, MAX_THROTTLED_WAIT);
        let err = call.wait_turn().await.unwrap_err();
        assert!(matches!(err, RelayError::Throttled { .. }), "got {err:?}");
        assert!(err.is_retryable());
    }

    /// End to end over a real socket, on real time (paused time would fire the
    /// transport timeouts while the responder thread answers): four typed
    /// refusals, one more than the whole attempt budget, and the call still
    /// succeeds once the relay lets it through.
    #[tokio::test]
    async fn more_rate_limit_refusals_than_attempts_still_succeed() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let limited = r#"{"code":"rate_limited","tier":"write","retry_after_seconds":1}"#;
            let answered = r#"{"results":[{"result":"ok","status":"announced","change_seq":7}]}"#;
            for n in 0.. {
                let Ok((mut sock, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0_u8; 4096];
                let _ = sock.read(&mut buf);
                let (status, body) = if n < 4 {
                    ("429 Too Many Requests", limited)
                } else {
                    ("200 OK", answered)
                };
                let _ = write!(
                    sock,
                    "HTTP/1.1 {status}\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let client =
            RelayClient::new(format!("http://{addr}"), "tok".to_owned(), "dev".to_owned()).unwrap();
        let req = AnnounceRequest {
            device_id: "dev".to_owned(),
            folder_id: "f".to_owned(),
            file_identity_id: "id".to_owned(),
            file_path: "a".to_owned(),
            old_path: String::new(),
            event_type: "deleted".to_owned(),
            file_hash: String::new(),
            file_size: 0,
            last_modified: String::new(),
            is_dir: false,
            held_change_seq: 0,
            base_content_seq: 0,
            replaces: Vec::new(),
            parent_identity_id: None,
            deleted_under: None,
            more_follows: false,
        };
        let answers = client.announce_batch(&[req]).await;
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].as_ref().unwrap().change_seq, 7);
    }

    /// A delete announce for the batch tests.
    fn delete_entry(path: &str) -> AnnounceRequest {
        AnnounceRequest {
            device_id: "dev".to_owned(),
            folder_id: "f".to_owned(),
            file_identity_id: format!("id-{path}"),
            file_path: path.to_owned(),
            old_path: String::new(),
            event_type: "deleted".to_owned(),
            file_hash: String::new(),
            file_size: 0,
            last_modified: String::new(),
            is_dir: false,
            held_change_seq: 0,
            base_content_seq: 0,
            replaces: Vec::new(),
            parent_identity_id: None,
            deleted_under: None,
            more_follows: false,
        }
    }

    /// A relay on a real socket that answers each request with the next of
    /// `replies` (status, JSON body) and passes each request body it read to
    /// the returned channel. Returns the relay's base URL.
    fn scripted_relay(replies: Vec<(u16, String)>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (bodies_tx, bodies_rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for (status, reply) in replies {
                let Ok((mut sock, _)) = listener.accept() else {
                    return;
                };
                let mut request = Vec::new();
                let mut buf = vec![0_u8; 65_536];
                let body = loop {
                    let n = sock.read(&mut buf).unwrap_or(0);
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= length || n == 0 {
                            break body.to_owned();
                        }
                    } else if n == 0 {
                        break String::new();
                    }
                };
                let _ = bodies_tx.send(body);
                let _ = write!(
                    sock,
                    "HTTP/1.1 {status} Scripted\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        (format!("http://{addr}"), bodies_rx)
    }

    /// The number of announce entries in each request body the scripted relay
    /// read, in order.
    fn entries_sent(bodies: &std::sync::mpsc::Receiver<String>) -> Vec<usize> {
        bodies
            .try_iter()
            .map(|body| {
                let body: serde_json::Value = serde_json::from_str(&body).unwrap();
                body["entries"].as_array().unwrap().len()
            })
            .collect()
    }

    /// A batch answer of `n` announced entries.
    fn announced(n: usize) -> String {
        let one = r#"{"result":"ok","status":"announced","change_seq":1}"#;
        let results = vec![one; n].join(",");
        format!(r#"{{"results":[{results}]}}"#)
    }

    fn delete_entries(n: usize) -> Vec<AnnounceRequest> {
        (0..n).map(|i| delete_entry(&format!("f{i}"))).collect()
    }

    /// End to end over a real socket: the element the relay answered with a
    /// 500 is resent alone in the next round, and each element keeps the answer
    /// of the round that settled it.
    #[tokio::test]
    async fn a_retryable_element_is_resent_alone_in_the_next_round() {
        let (url, bodies_rx) = scripted_relay(vec![
            (
                200,
                r#"{"results":[{"result":"ok","status":"announced","change_seq":1},{"result":"error","http_status":500,"code":"internal","error":"db"}]}"#.to_owned(),
            ),
            (
                200,
                r#"{"results":[{"result":"ok","status":"already_deleted","change_seq":0}]}"#.to_owned(),
            ),
        ]);

        let client = RelayClient::new(url, "tok".to_owned(), "dev".to_owned()).unwrap();
        let answers = client
            .announce_batch(&[delete_entry("a"), delete_entry("b")])
            .await;
        assert_eq!(
            answers[0].as_ref().unwrap().status,
            AnnounceStatus::Announced
        );
        assert_eq!(
            answers[1].as_ref().unwrap().status,
            AnnounceStatus::AlreadyDeleted
        );

        let first: serde_json::Value = serde_json::from_str(&bodies_rx.recv().unwrap()).unwrap();
        let second: serde_json::Value = serde_json::from_str(&bodies_rx.recv().unwrap()).unwrap();
        assert_eq!(first["entries"].as_array().unwrap().len(), 2);
        let resent = second["entries"].as_array().unwrap();
        assert_eq!(resent.len(), 1, "only the unanswered element is resent");
        assert_eq!(resent[0]["file_path"], "b");
    }

    /// A relay whose item budget is below this build's batch size refuses the
    /// batch with the count it takes: the call resends at that size, every
    /// element settles on its answer, and the next call on the route starts at
    /// that size instead of being refused again.
    #[tokio::test]
    async fn a_batch_refused_with_a_count_is_resent_at_that_size_and_the_route_keeps_it() {
        let (url, bodies_rx) = scripted_relay(vec![
            (
                413,
                r#"{"error":"too large","code":"batch_too_large","max_items":2}"#.to_owned(),
            ),
            (200, announced(2)),
            (200, announced(1)),
            (200, announced(2)),
            (200, announced(1)),
        ]);
        let client = RelayClient::new(url, "tok".to_owned(), "dev".to_owned()).unwrap();

        let first = client.announce_batch(&delete_entries(3)).await;
        assert!(first.iter().all(Result::is_ok), "{first:?}");
        let second = client.clone().announce_batch(&delete_entries(3)).await;
        assert!(second.iter().all(Result::is_ok), "{second:?}");

        assert_eq!(entries_sent(&bodies_rx), vec![3, 2, 1, 2, 1]);
    }

    /// A refusal that names no count (a byte cap, which depends on what the
    /// batch carries) halves the batch until it fits, and is not kept: the
    /// next call on the route starts full again.
    #[tokio::test]
    async fn a_batch_refused_without_a_count_is_halved_for_that_call_only() {
        let (url, bodies_rx) = scripted_relay(vec![
            (
                413,
                r#"{"error":"too large","code":"batch_too_large"}"#.to_owned(),
            ),
            (200, announced(2)),
            (200, announced(2)),
            (200, announced(4)),
        ]);
        let client = RelayClient::new(url, "tok".to_owned(), "dev".to_owned()).unwrap();

        let first = client.announce_batch(&delete_entries(4)).await;
        assert!(first.iter().all(Result::is_ok), "{first:?}");
        let second = client.announce_batch(&delete_entries(4)).await;
        assert!(second.iter().all(Result::is_ok), "{second:?}");
        assert_eq!(entries_sent(&bodies_rx), vec![4, 2, 2, 4]);
    }

    /// One element the relay refuses as too large has no smaller batch to go
    /// in: it settles on the 413, terminally, as it would on a request of its
    /// own.
    #[tokio::test]
    async fn a_single_element_refused_as_too_large_settles_terminally() {
        let (url, bodies_rx) = scripted_relay(vec![(
            413,
            r#"{"error":"too large","code":"batch_too_large"}"#.to_owned(),
        )]);
        let client = RelayClient::new(url, "tok".to_owned(), "dev".to_owned()).unwrap();

        let answers = client.announce_batch(&delete_entries(1)).await;
        assert!(matches!(
            answers[0].as_ref().map_err(|e| &**e),
            Err(RelayError::Terminal4xx { code: 413, .. })
        ));
        assert_eq!(entries_sent(&bodies_rx), vec![1]);
    }

    /// A 413 that is not the relay's typed refusal (a proxy's body-size page)
    /// is not a size the batch can be split under: the request fails whole.
    #[tokio::test]
    async fn an_untyped_413_is_not_split() {
        let (url, bodies_rx) = scripted_relay(vec![(413, "<html>too large</html>".to_owned())]);
        let client = RelayClient::new(url, "tok".to_owned(), "dev".to_owned()).unwrap();

        let answers = client.announce_batch(&delete_entries(2)).await;
        for answer in &answers {
            assert!(
                matches!(
                    answer.as_ref().map_err(|e| &**e),
                    Err(RelayError::Terminal4xx { code: 413, .. })
                ),
                "{answer:?}"
            );
        }
        assert_eq!(entries_sent(&bodies_rx), vec![2]);
    }

    #[test]
    fn a_split_takes_the_named_count_or_half() {
        assert_eq!(split_size(51, Some(50)), Some(50));
        assert_eq!(split_size(51, None), Some(25));
        assert_eq!(
            split_size(51, Some(60)),
            Some(25),
            "a count the batch is under says nothing"
        );
        assert_eq!(split_size(1, Some(0)), None);
        assert_eq!(split_size(1, None), None);
    }

    #[test]
    fn a_learned_cap_only_shrinks() {
        let caps = BatchCaps::default();
        assert_eq!(caps.get("r"), usize::MAX);
        caps.lower("r", 50);
        caps.lower("r", 80);
        assert_eq!(caps.get("r"), 50);
        caps.lower("r", 25);
        assert_eq!(caps.get("r"), 25);
        assert_eq!(caps.get("other"), usize::MAX);
    }

    /// A round the relay answered as scripted: `Ok(value)`, or a retryable
    /// status.
    fn answered(replies: &[Result<u8, u16>]) -> Vec<Result<u8, RelayError>> {
        replies
            .iter()
            .map(|r| r.map_err(|code| RelayError::RetryableStatus { code }))
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn an_element_failing_retryably_gets_four_attempts_then_settles_on_its_own_error() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        let mut progress = BatchProgress::new(2);
        let start = tokio::time::Instant::now();
        let mut sent = vec![progress.next_round(usize::MAX).0];
        progress
            .apply(&mut call, Ok(Round::Answered(answered(&[Ok(9), Err(503)]))))
            .await;
        while !progress.is_done() {
            sent.push(progress.next_round(usize::MAX).0);
            progress
                .apply(&mut call, Ok(Round::Answered(answered(&[Err(502)]))))
                .await;
        }
        assert_eq!(sent, vec![vec![0, 1], vec![1], vec![1], vec![1]]);
        assert_eq!(start.elapsed(), Duration::from_secs(1 + 3 + 8));
        let answers = progress.finish();
        assert_eq!(*answers[0].as_ref().unwrap(), 9);
        assert!(matches!(
            answers[1].as_ref().map_err(|e| &**e),
            Err(RelayError::RetryableStatus { code: 502 })
        ));
    }

    /// An element behind the window is never settled by the window's spent
    /// budget: it gets a window, and four attempts, of its own.
    #[tokio::test(start_paused = true)]
    async fn each_window_gets_its_own_attempt_budget() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        let mut progress = BatchProgress::new(2);
        let mut sent = Vec::new();
        let mut windows = 0;
        while !progress.is_done() {
            let (ids, opens) = progress.next_round(1);
            if opens {
                windows += 1;
                call.open_window();
            }
            let reply = if ids == [0] { Err(503) } else { Ok(7) };
            sent.push(ids);
            progress
                .apply(&mut call, Ok(Round::Answered(answered(&[reply]))))
                .await;
        }
        assert_eq!(sent, vec![vec![0], vec![0], vec![0], vec![0], vec![1]]);
        assert_eq!(windows, 2);
        let answers = progress.finish();
        assert!(matches!(
            answers[0].as_ref().map_err(|e| &**e),
            Err(RelayError::RetryableStatus { code: 503 })
        ));
        assert_eq!(*answers[1].as_ref().unwrap(), 7);
    }

    /// A new window restores the attempts, not the wait: the bound on the
    /// relay's refusals holds for the call as a whole.
    #[test]
    fn a_new_window_keeps_the_calls_throttled_wait() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        call.failures = 3;
        call.throttled = Duration::from_mins(4);
        call.open_window();
        assert_eq!(call.failures, 0);
        assert_eq!(call.throttled, Duration::from_mins(4));
    }

    #[tokio::test(start_paused = true)]
    async fn an_element_answered_on_a_later_round_settles_on_that_answer() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        let mut progress = BatchProgress::new(2);
        progress
            .apply(&mut call, Ok(Round::Answered(answered(&[Err(500), Ok(2)]))))
            .await;
        assert_eq!(progress.next_round(usize::MAX).0, vec![0]);
        progress
            .apply(&mut call, Ok(Round::Answered(answered(&[Ok(1)]))))
            .await;
        assert!(progress.is_done());
        assert_eq!(call.failures, 1, "one round spent one attempt");
        let answers = progress.finish();
        assert_eq!(*answers[0].as_ref().unwrap(), 1);
        assert_eq!(*answers[1].as_ref().unwrap(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_terminal_element_answer_settles_without_spending_an_attempt() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        let mut progress = BatchProgress::<u8>::new(1);
        let refused = item_error(&BatchItemError {
            http_status: 400,
            code: "invalid_path".to_owned(),
            error: "bad".to_owned(),
        });
        progress
            .apply(&mut call, Ok(Round::Answered(vec![Err(refused)])))
            .await;
        assert!(progress.is_done());
        assert_eq!(call.failures, 0);
        assert!(matches!(
            progress.finish()[0].as_ref().map_err(|e| &**e),
            Err(RelayError::Terminal4xx { code: 400, .. })
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_failure_settles_every_unanswered_element_on_it() {
        let throttle = Throttle::default();
        let mut call = CallBudget::new(&throttle, &Budget::BATCH);
        let mut progress = BatchProgress::new(3);
        progress
            .apply(
                &mut call,
                Ok(Round::Answered(answered(&[Ok(1), Err(500), Err(500)]))),
            )
            .await;
        progress
            .apply(&mut call, Err(RelayError::Unauthorized))
            .await;
        assert!(progress.is_done());
        let answers = progress.finish();
        assert_eq!(*answers[0].as_ref().unwrap(), 1);
        for answer in &answers[1..] {
            assert!(matches!(
                answer.as_ref().map_err(|e| &**e),
                Err(RelayError::Unauthorized)
            ));
        }
    }

    #[test]
    fn an_item_error_with_a_5xx_or_429_is_retryable() {
        for status in [500, 503, 429] {
            let e = item_error(&BatchItemError {
                http_status: status,
                code: "internal".to_owned(),
                error: String::new(),
            });
            assert!(
                matches!(e, RelayError::RetryableStatus { code } if code == status),
                "status {status}: {e:?}"
            );
        }
    }

    #[test]
    fn an_item_error_with_a_4xx_is_terminal_with_its_code_and_text() {
        let e = item_error(&BatchItemError {
            http_status: 400,
            code: "invalid_path".to_owned(),
            error: "bad path".to_owned(),
        });
        assert!(
            matches!(&e, RelayError::Terminal4xx { code: 400, body } if body == "invalid_path: bad path"),
            "got {e:?}"
        );
    }

    #[test]
    fn an_item_error_413_file_too_large_is_typed_file_too_large() {
        let e = item_error(&BatchItemError {
            http_status: 413,
            code: CODE_FILE_TOO_LARGE.to_owned(),
            error: "file exceeds plan size limit".to_owned(),
        });
        assert!(matches!(e, RelayError::FileTooLarge), "got {e:?}");
    }

    #[test]
    fn an_item_error_413_storage_quota_exceeded_is_typed_storage_full() {
        let e = item_error(&BatchItemError {
            http_status: 413,
            code: CODE_STORAGE_QUOTA_EXCEEDED.to_owned(),
            error: "storage quota exceeded".to_owned(),
        });
        assert!(matches!(e, RelayError::StorageQuotaExceeded), "got {e:?}");
    }

    #[test]
    fn a_413_file_too_large_is_typed_file_too_large() {
        let body = r#"{"error":"file exceeds plan size limit","code":"file_too_large"}"#;
        assert!(matches!(
            classify_non_2xx(StatusCode::PAYLOAD_TOO_LARGE, body),
            RelayError::FileTooLarge
        ));
    }

    #[test]
    fn a_413_storage_quota_exceeded_is_typed_storage_full() {
        let body = r#"{"error":"storage quota exceeded","code":"storage_quota_exceeded"}"#;
        assert!(matches!(
            classify_non_2xx(StatusCode::PAYLOAD_TOO_LARGE, body),
            RelayError::StorageQuotaExceeded
        ));
    }

    /// A 413 without one of the two codes (a proxy's own body limit, say) is
    /// not a statement about the file or the account.
    #[test]
    fn an_untyped_413_stays_terminal() {
        assert!(matches!(
            classify_non_2xx(StatusCode::PAYLOAD_TOO_LARGE, "request entity too large"),
            RelayError::Terminal4xx { code: 413, .. }
        ));
    }

    /// The codes are typed only on the status the relay sends them with.
    #[test]
    fn a_too_large_code_on_another_status_stays_terminal() {
        let body = r#"{"error":"x","code":"file_too_large"}"#;
        assert!(matches!(
            classify_non_2xx(StatusCode::BAD_REQUEST, body),
            RelayError::Terminal4xx { code: 400, .. }
        ));
    }

    #[test]
    fn classify_non_2xx_matrix() {
        assert!(matches!(
            classify_non_2xx(StatusCode::UNAUTHORIZED, ""),
            RelayError::Unauthorized
        ));
        assert!(matches!(
            classify_non_2xx(StatusCode::TOO_MANY_REQUESTS, ""),
            RelayError::RetryableStatus { code: 429 }
        ));
        assert!(matches!(
            classify_non_2xx(StatusCode::BAD_GATEWAY, ""),
            RelayError::RetryableStatus { code: 502 }
        ));
        assert!(matches!(
            classify_non_2xx(StatusCode::CONFLICT, "boom"),
            RelayError::Terminal4xx { code: 409, .. }
        ));
    }

    #[test]
    fn a_single_route_409_naming_an_unknown_parent_is_typed() {
        assert!(matches!(
            classify_non_2xx(
                StatusCode::CONFLICT,
                r#"{"error":"the folder the entry names is unknown","code":"parent_unknown"}"#
            ),
            RelayError::ParentUnknown
        ));
    }

    #[test]
    fn a_single_route_403_refusing_the_device_is_typed() {
        assert!(matches!(
            classify_non_2xx(
                StatusCode::FORBIDDEN,
                r#"{"error":"device limit exceeded","code":"device_limit_exceeded","current":10,"max":10}"#
            ),
            RelayError::DeviceLimitExceeded {
                current: 10,
                max: 10
            }
        ));
    }

    #[test]
    fn a_403_with_another_body_stays_terminal() {
        assert!(matches!(
            classify_non_2xx(StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#),
            RelayError::Terminal4xx { code: 403, .. }
        ));
    }

    #[test]
    fn a_409_with_another_code_stays_terminal() {
        assert!(matches!(
            classify_non_2xx(
                StatusCode::CONFLICT,
                r#"{"error":"upload already finalized","code":"already_finalized"}"#
            ),
            RelayError::Terminal4xx { code: 409, .. }
        ));
    }

    #[test]
    fn a_stage_item_naming_an_unknown_parent_is_typed() {
        let e = BatchItemError {
            http_status: 409,
            code: "parent_unknown".to_owned(),
            error: "the folder the entry names is unknown".to_owned(),
        };
        assert!(matches!(item_error(&e), RelayError::ParentUnknown));
    }
}
