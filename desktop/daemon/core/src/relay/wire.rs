//! The relay's JSON request and response types, matching the relay's Go API
//! types; a response type leaves out fields the daemon does not read. Block and
//! download bodies are raw bytes outside these types, except a staged batch file
//! ([`StageItem::content`]), sent as base64. Hashes are lowercase-hex SHA-256
//! and timestamps `RFC3339Nano` strings.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};
use syncden_ipc_contract::folders::FolderMode;

/// Deserialize a `Vec<T>` that the relay may send as JSON `null` (a Go `nil`
/// slice): `null` or missing becomes the empty `Vec`.
fn null_to_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserialize a value an older or foreign writer may have left as an
/// explicit JSON `null`: `null`/missing -> the type's default.
fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// The `POST /api/v1/devices` request body.
///
/// Empty platform fields are omitted, so the relay keeps its stored values.
/// `folders` is the device's full subscription set: the relay notifies the
/// device only about folders listed here.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceRegistration {
    /// The configured 12-hex device ID, sent verbatim.
    pub device_id: String,
    /// Best-effort hostname; omitted when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hostname: String,
    /// The Go `GOOS` token; omitted when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub os: String,
    /// The Go `GOARCH` token; omitted when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arch: String,
    /// Every configured folder ID. Always serialized, `[]` when empty.
    pub folders: Vec<String>,
}

/// The `200` `POST /api/v1/devices` response. Tolerant decode.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisterResponse {
    /// `"registered"` on success.
    pub status: String,
    /// The device ID the relay recorded (echoes the request).
    pub device_id: String,
}

/// The `200` `DELETE /api/v1/folders/{id}/subscription` response: what the
/// relay did with this device's leave of the folder. Tolerant decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FolderLeaveResponse {
    /// No device syncs the folder any more, so the relay emptied it.
    #[serde(default)]
    pub purged: bool,
    /// How many devices still sync the folder.
    #[serde(default)]
    pub remaining_devices: i64,
    /// The folder's generation after the leave.
    #[serde(default)]
    pub generation: i64,
}

/// The `403` device-limit error body (the relay's `DeviceLimitErrorResponse`).
///
/// Every field defaults, so any other 403 body still decodes; the caller
/// branches on `code` (`"device_limit_exceeded"`). The human `error` string is
/// not modelled.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct DeviceLimitErrorResponse {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub current: i64,
    #[serde(default)]
    pub max: i64,
}

/// The body of every relay `429` (the relay's `TooManyRequestsResponse`), sent
/// with a matching `Retry-After` header.
///
/// `code` is `rate_limited` (the `tier` budget is spent) or `too_many_uploads`.
/// Every field defaults, so a 429 from another hop decodes to an empty `code`.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct TooManyRequestsResponse {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub retry_after_seconds: u64,
}

/// The body of a batch route's `413` with `code: "batch_too_large"` (the
/// relay's `BatchTooLargeResponse`). `max_items` is the element limit, or 0
/// when the limit is a byte cap. A 413 from another hop has an empty `code`.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct BatchTooLargeResponse {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub max_items: usize,
}

// --- Auth (`GET /api/v1/auth/config`) ---

/// The unauthenticated `GET /api/v1/auth/config` response: the Google OAuth
/// clients a sign-in uses. Tolerant decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuthConfigResponse {
    /// The Google **web** OAuth client id: the audience an ID-token sign-in
    /// asks Google for (Android names it as the server client).
    #[serde(default, rename = "google_client_id")]
    pub web_client_id: String,
    /// The Google **desktop** OAuth client id (the loopback/PKCE flow's client).
    #[serde(default, rename = "google_desktop_client_id")]
    pub desktop_client_id: String,
    /// The Google **desktop** OAuth client secret. RFC 8252 permits a native
    /// client to hold this; Google's `/token` code exchange requires it.
    #[serde(default, rename = "google_desktop_client_secret")]
    pub desktop_client_secret: String,
}

/// The `user` object inside [`SessionSignInResponse`] (relay `AuthUserInfo`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuthUserInfo {
    /// The relay-side user id (the Google subject): the same person keeps it
    /// across an account deleted and created again.
    #[serde(default)]
    pub id: String,
    /// The account row's own id: the same for every sign-in into one account,
    /// and a new one once the account was deleted and created again. It names
    /// whose sync state a device holds ([`crate::account`]); a sign-in that
    /// carries none is refused.
    #[serde(default)]
    pub account_id: String,
    /// The account email.
    #[serde(default)]
    pub email: String,
    /// The display name.
    #[serde(default)]
    pub name: String,
    /// The avatar URL (may be empty).
    #[serde(default)]
    pub picture: String,
}

// --- Device sessions (`/api/v1/auth/nonce`, `/api/v1/auth/session*`) ---

/// The `200` `POST /api/v1/auth/nonce` response: the single-use nonce a
/// session sign-in's ID token must carry.
#[derive(Debug, Clone, Deserialize)]
pub struct SessionNonceResponse {
    /// The nonce, asked of Google as the ID token's `nonce` claim.
    pub nonce: String,
}

/// The `POST /api/v1/auth/session` request: open this device's session with
/// an ID token carrying the relay's nonce.
#[derive(Clone, Serialize)]
pub struct SessionSignInRequest {
    /// The Google ID token.
    pub id_token: String,
    /// The relay nonce the token carries.
    pub nonce: String,
    /// The device the session belongs to.
    pub device_id: String,
}

/// The `200` `POST /api/v1/auth/session` response: the first JWT, the
/// session's refresh token and the resolved identity.
#[derive(Clone, Deserialize)]
pub struct SessionSignInResponse {
    /// The relay JWT (the Bearer token).
    pub token: String,
    /// RFC3339 expiry of `token`.
    #[serde(default)]
    pub expires_at: String,
    /// The session's refresh token, spent by the next refresh.
    pub refresh_token: String,
    /// The resolved account identity.
    pub user: AuthUserInfo,
}

/// The `POST /api/v1/auth/session/refresh` request. The session only renews
/// for the device it was opened for.
#[derive(Clone, Serialize)]
pub struct SessionRefreshRequest {
    /// The refresh token the last sign-in or refresh issued.
    pub refresh_token: String,
    /// The device presenting it.
    pub device_id: String,
}

/// The `200` `POST /api/v1/auth/session/refresh` response: a fresh JWT and the
/// refresh token that replaces the one presented.
#[derive(Clone, Deserialize)]
pub struct SessionRefreshResponse {
    /// The relay JWT (the Bearer token).
    pub token: String,
    /// RFC3339 expiry of `token`.
    #[serde(default)]
    pub expires_at: String,
    /// The next refresh token; the one presented is spent.
    pub refresh_token: String,
    /// The life of the account the session belongs to, as a sign-in answers
    /// it ([`AuthUserInfo`]'s `account_id`).
    pub account_id: String,
}

/// The `POST /api/v1/auth/session/revoke` request (sign out).
#[derive(Clone, Serialize)]
pub struct SessionRevokeRequest {
    /// Any refresh token of the session to end.
    pub refresh_token: String,
}

/// `Debug` for a wire type that carries a credential (an ID token, a JWT, a
/// refresh token): only the fields named are printed, so a stray debug log
/// never leaks the credential.
macro_rules! debug_without_credentials {
    ($ty:ident { $($field:ident),* }) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($ty))
                    $(.field(stringify!($field), &self.$field))*
                    .finish_non_exhaustive()
            }
        }
    };
}

debug_without_credentials!(SessionSignInRequest { device_id });
debug_without_credentials!(SessionSignInResponse { expires_at, user });
debug_without_credentials!(SessionRefreshRequest { device_id });
debug_without_credentials!(SessionRefreshResponse { expires_at });
debug_without_credentials!(SessionRevokeRequest {});

// --- The account's devices (`GET /api/v1/devices`) ---

/// One device on the `GET /api/v1/devices` wire (the relay's `DashboardDevice`).
/// Only the fields the device list shows are modelled.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccountDeviceInfo {
    /// The device id.
    #[serde(default)]
    pub device_id: String,
    /// Best-effort hostname (may be empty).
    #[serde(default)]
    pub hostname: String,
    /// The device's `GOOS` (may be empty).
    #[serde(default)]
    pub os: String,
    /// The device's `GOARCH` (may be empty).
    #[serde(default)]
    pub arch: String,
    /// Whether the relay saw the device within its online window.
    #[serde(default)]
    pub online: bool,
    /// RFC3339 last-seen timestamp.
    #[serde(default)]
    pub last_seen: String,
    /// The folder ids this device is subscribed to (possibly empty, never null).
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub folders: Vec<String>,
}

/// The `GET /api/v1/devices` response. The relay always sends a concrete array;
/// `null`/missing maps to the empty `Vec`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccountDevicesResponse {
    /// The user's devices (possibly empty, never null).
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub devices: Vec<AccountDeviceInfo>,
}

// --- Poll snapshot (`GET /api/v1/sync/tasks?device_id=&since=`) ---

/// The `GET /api/v1/sync/tasks` response. `next_since` is a commit watermark
/// that lags the newest row, so rows near it are offered again and the caller
/// dedupes by id ([`crate::poll_cursor::PollCursor`]). Tolerant decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SyncNotificationsResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub notifications: Vec<SyncNotification>,
    #[serde(default)]
    pub next_since: i64,
    /// `{scope: version}` for the account's settings documents. Empty when the
    /// relay omits it.
    #[serde(default)]
    pub settings_versions: HashMap<String, i64>,
    /// The distinct devices of this account that share a folder with this
    /// device, this device included.
    #[serde(default)]
    pub peer_count: i64,
    /// The relay no longer holds notifications at or above `since`, so the
    /// caller must reconcile every folder against the manifest.
    #[serde(default)]
    pub reset: bool,
    /// The account's per-file limit in plaintext bytes; `0` is no limit.
    /// Absent when the relay could not read the plan, leaving the known limit.
    #[serde(default)]
    pub max_file_size: Option<i64>,
    /// Whether another plan would let a larger file through.
    #[serde(default)]
    pub upgrade_raises_max_file_size: bool,
    /// `{folder_id: generation}` for each polled folder the relay ever emptied
    /// ([`ManifestResponse::generation`]). A folder with no entry is unchanged
    /// as far as this answer says.
    #[serde(default)]
    pub folder_generations: HashMap<String, i64>,
}

/// One poll notification: this identity in this folder changed. The device
/// pulls the manifest and reconciles by identity.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SyncNotification {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub file_identity_id: String,
    #[serde(default)]
    pub created_at: String,
}

// --- Settings store (`GET`/`PUT /api/v1/settings/{scope}`) ---

/// The settings-document payload of one scope: the skip list (`patterns`) and,
/// for a folder scope, its `mode` and `include` list. The relay stores it
/// opaquely; keys this build does not know are kept in `unknown` and written back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsPayload {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub patterns: Vec<String>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "FolderMode::is_except"
    )]
    pub mode: FolderMode,
    #[serde(
        default,
        deserialize_with = "null_to_empty_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub include: Vec<String>,
    #[serde(flatten)]
    pub unknown: serde_json::Map<String, serde_json::Value>,
}

/// The `GET /api/v1/settings/{scope}` response. An absent scope is version 0
/// with an empty payload. Tolerant decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsGetResponse {
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub payload: SettingsPayload,
}

/// The `PUT /api/v1/settings/{scope}` request: the full document, written only
/// if the stored version still equals `expected_version` (else 409).
#[derive(Debug, Clone, Serialize)]
pub struct SettingsPutRequest {
    pub expected_version: i64,
    pub payload: SettingsPayload,
}

/// The `200` `PUT /api/v1/settings/{scope}` response: the new version. Tolerant
/// decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPutResponse {
    #[serde(default)]
    pub version: i64,
}

// --- Manifest (`GET /api/v1/folders/{id}/manifest?cursor=&limit=`) ---

/// The paginated folder manifest. Tolerant decode.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ManifestResponse {
    #[serde(default)]
    pub folder_id: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub files: Vec<ManifestEntry>,
    /// The relay's opaque token for the next page, sent back verbatim. Empty
    /// after the last page.
    #[serde(default)]
    pub next_cursor: String,
    /// The folder's generation, moved forward by every empty-out of the folder
    /// on the relay. `0` for a folder never emptied.
    #[serde(default)]
    pub generation: i64,
}

/// One manifest file. `file_hash` is the wire hash (the plaintext hash when
/// unencrypted). A deletion is a row with `is_deleted = true`.
/// `stored_file_id` is the downloadable `file_id`, absent until a version is current.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ManifestEntry {
    #[serde(default)]
    pub file_identity_id: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub file_hash: String,
    #[serde(default)]
    pub last_modified: String,
    #[serde(default)]
    pub updated_by_device: String,
    #[serde(default)]
    pub is_deleted: bool,
    #[serde(default)]
    pub stored_file_id: String,
    /// True if this entry is a directory, which has empty `file_hash` and
    /// `stored_file_id`.
    #[serde(default)]
    pub is_dir: bool,
    /// The relay-assigned ordering of this entry's last write, increasing per
    /// identity in commit order. `0` disables the reconcile's staleness check.
    #[serde(default)]
    pub change_seq: i64,
    /// The ordering of the write that set this entry's content; a rename, a
    /// tombstone or identical bytes keep it. Recorded as `remote_content_seq`.
    #[serde(default)]
    pub content_seq: i64,
}

// --- Chunked upload (`POST /api/v1/uploads` + block PUT + finalize) ---

/// One block descriptor: the upload plan on the init request, and the stored
/// layout on the block-download manifest (`offset` sums stored sizes).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlockInfo {
    pub index: i64,
    pub offset: i64,
    pub size: i64,
    pub hash: String,
}

/// The `POST /api/v1/uploads` request.
///
/// `file_hash` is the plaintext whole-file SHA-256. `last_modified` is omitted
/// when unset so the relay defaults it. `blocks` is `[]` for a 0-byte file.
#[derive(Debug, Clone, Serialize)]
pub struct ChunkedUploadInitRequest {
    pub device_id: String,
    pub folder_id: String,
    pub file_path: String,
    pub old_path: String,
    pub event_type: String,
    pub file_hash: String,
    pub file_identity_id: String,
    pub file_size: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_modified: String,
    /// The `content_seq` of the version this upload was made from (the row's
    /// `remote_content_seq`); always serialised, `0` being "held nothing". The
    /// relay applies the upload only while the file still holds that version.
    pub base_content_seq: i64,
    pub blocks: Vec<BlockInfo>,
    /// Always false: a chunked upload is a file. Omitted on the wire.
    #[serde(skip_serializing_if = "is_false")]
    pub is_dir: bool,
    /// The files this file replaced (see [`ReplacedIdentity`]); the session
    /// keeps them and the finalize retires them. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ReplacedIdentity>,
    /// The folder the file goes in, as on [`AnnounceRequest::parent_identity_id`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_identity_id: Option<String>,
    /// The ordering this device holds for the file (the row's `remote_seq`,
    /// `0` for none). Always serialised: the relay applies a move only while
    /// the file stands where this device last saw it.
    pub held_change_seq: i64,
}

/// A file a relay write replaced because this device moved the written file
/// over it. The relay retires it in the same transaction, unless another
/// device's content committed since `held_content_seq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplacedIdentity {
    pub file_identity_id: String,
    /// The `content_seq` of the replaced file's content this device held;
    /// always serialised, `0` being "none held".
    pub held_content_seq: i64,
}

/// The `200` init response. `needed_blocks` lists the indices the relay still
/// needs; `reused_blocks` is informational.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChunkedUploadInitResponse {
    #[serde(default)]
    pub upload_id: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub needed_blocks: Vec<i64>,
    #[serde(default)]
    pub reused_blocks: i64,
}

/// The per-block PUT response.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockUploadResponse {
    #[serde(default)]
    pub blocks_remaining: i64,
}

/// The finalize response (the relay's `FinalizeUploadResponse`).
/// `manifest_updated` is true if the manifest now places the identity where
/// the upload put it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FinalizeUploadResponse {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub file_size: i64,
    #[serde(default)]
    pub manifest_updated: bool,
    /// The ordering assigned when this upload's bytes became the manifest
    /// content, `0` otherwise. Recorded as the row's `remote_seq` on settle.
    #[serde(default)]
    pub change_seq: i64,
    /// The content version the row holds after this upload, recorded as its
    /// `remote_content_seq`. Older than `change_seq` when the relay already
    /// held these bytes; `0` whenever `change_seq` is.
    #[serde(default)]
    pub content_seq: i64,
}

// --- Block-download manifest (`GET /api/v1/files/{file_id}/blocks`) ---

/// The stored-file block layout. Empty `blocks` (or a 404) sends the
/// downloader to the single-GET fallback.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockManifestResponse {
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub file_size: i64,
    #[serde(default)]
    pub block_size: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub blocks: Vec<BlockInfo>,
}

// --- Metadata announce (one entry of `POST /api/v1/sync/announce/batch`) ---

/// One metadata announce (the relay's `AnnounceRequest`), the entry the
/// announce batch carries: a tombstone, a directory create/rename, or the move
/// of a file whose content the relay already holds.
///
/// A delete is this announce with `event_type = "deleted"` and no
/// `last_modified`: the relay orders it by its own commit sequence.
#[derive(Debug, Clone, Serialize)]
pub struct AnnounceRequest {
    pub device_id: String,
    pub folder_id: String,
    pub file_identity_id: String,
    pub file_path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub old_path: String,
    pub event_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_hash: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub file_size: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_modified: String,
    /// Announce a directory create or rename. Omitted when false.
    #[serde(skip_serializing_if = "is_false")]
    pub is_dir: bool,
    /// The ordering this device holds for the identity (`tracked_files.remote_seq`),
    /// `0` for none; always serialised. A rename applies only while the relay's
    /// row still carries it, and a delete only while the file has not moved
    /// since (with [`Self::base_content_seq`]).
    pub held_change_seq: i64,
    /// For a delete, the `content_seq` this device's row holds
    /// (`tracked_files.remote_content_seq`): the delete applies only if the
    /// content has not changed since. `0` otherwise; always serialised.
    pub base_content_seq: i64,
    /// The files this entry's file replaced (see [`ReplacedIdentity`]), on a
    /// file rename or a delete. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ReplacedIdentity>,
    /// The directory identity the entry goes in: `Some("")` at the folder
    /// root, `None` to let the relay place it by its path. An unknown folder
    /// is answered [`AnnounceStatus::ParentUnknown`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_identity_id: Option<String>,
    /// On a directory's delete, the rows under it this device deletes with it.
    /// The relay keeps rows this device has not seen in their current state,
    /// and deletes the directory only when nothing under it stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_under: Option<Vec<DeletedRow>>,
    /// Marks a part of a directory delete's list that a later part completes:
    /// the relay takes the rows it lists and leaves the directory. Omitted
    /// when false.
    #[serde(skip_serializing_if = "is_false")]
    pub more_follows: bool,
}

/// One row a directory's delete lists (the relay's `DeletedRow`), with
/// the two orderings a delete of the row alone carries. Always serialised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeletedRow {
    pub file_identity_id: String,
    pub held_change_seq: i64,
    pub base_content_seq: i64,
}

/// What the relay did with an announce (the relay's `AnnounceStatus`).
///
/// A closed set: an unknown status fails the decode
/// ([`crate::relay::RelayError::Decode`]) and leaves the row queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnounceStatus {
    /// The manifest changed; `change_seq` is the ordering it was assigned.
    Announced,
    /// A delete for an identity already tombstoned; no `change_seq` comes back.
    AlreadyDeleted,
    /// A delete or rename for an identity the relay holds no live row for.
    UnknownIdentity,
    /// The relay's row holds a change this device has not seen, so the rename
    /// or delete did not apply.
    Superseded,
    /// The parent directory the entry named is not on the relay. Nothing was
    /// written.
    ParentUnknown,
}

impl AnnounceStatus {
    /// The wire spelling, for logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Announced => "announced",
            Self::AlreadyDeleted => "already_deleted",
            Self::UnknownIdentity => "unknown_identity",
            Self::Superseded => "superseded",
            Self::ParentUnknown => "parent_unknown",
        }
    }
}

/// The `200` announce response (the relay's `AnnounceResponse`).
#[derive(Debug, Clone, Deserialize)]
pub struct AnnounceResponse {
    /// What the relay did. Required: a missing status fails the decode.
    pub status: AnnounceStatus,
    /// The ordering the manifest write was assigned; positive only for
    /// [`AnnounceStatus::Announced`].
    #[serde(default)]
    pub change_seq: i64,
    /// Where the relay holds the row after an `announced` write; empty for
    /// every other status.
    #[serde(default)]
    pub file_path: String,
    /// The rows a folder delete's list named that the relay still holds
    /// live, wherever they stand now; empty for every other answer.
    #[serde(default)]
    pub kept_under: Vec<String>,
}

// --- Batch routes (`/api/v1/sync/announce/batch`, `/api/v1/uploads/batch`,
// `/api/v1/uploads/batch/finalize`) ---

/// The fixed block size of the chunked protocol (256 KiB), the relay's
/// `types.BlockSize`. A file of at most one block is what the stage batch
/// takes; a sealed block is this plus [`crate::crypto::SEAL_OVERHEAD`].
pub const BLOCK_SIZE: usize = 262_144;

/// The most entries one announce batch carries (the relay's
/// `ANNOUNCE_BATCH_MAX_ENTRIES` default).
pub const ANNOUNCE_BATCH_MAX_ENTRIES: usize = 500;

/// The most files one stage batch carries, and the most ids one finalize
/// batch carries (the relay's `UPLOAD_BATCH_MAX_ITEMS` default).
pub const UPLOAD_BATCH_MAX_ITEMS: usize = 256;

/// The most decoded content bytes one stage batch carries (the relay's
/// `UPLOAD_BATCH_MAX_BYTES` default, 1 MiB). Base64 and the per-file fields
/// keep a full batch well under the relay's 2 MiB body cap.
pub const UPLOAD_BATCH_MAX_BYTES: usize = 1 << 20;

/// The `POST /api/v1/sync/announce/batch` request: each entry is exactly the
/// single route's [`AnnounceRequest`]. The relay runs them one transaction
/// each, in array order.
#[derive(Debug, Serialize)]
pub struct AnnounceBatchRequest<'a> {
    pub entries: Vec<&'a AnnounceRequest>,
}

/// One file of a `POST /api/v1/uploads/batch` (stage) request: a file of at
/// most one block, sent whole. `file_size` is the plaintext size; `file_hash`
/// and `content` are the wire bytes (ciphertext in an encrypted folder).
#[derive(Debug, Clone, Serialize)]
pub struct StageItem {
    pub folder_id: String,
    pub file_identity_id: String,
    pub file_path: String,
    pub old_path: String,
    pub event_type: String,
    pub file_hash: String,
    pub file_size: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_modified: String,
    /// The version this upload was made from, as on the chunked init.
    pub base_content_seq: i64,
    /// The wire bytes, standard base64 on the wire.
    #[serde(serialize_with = "as_base64")]
    pub content: Vec<u8>,
    /// The files this file replaced, as on the chunked init. Omitted when
    /// empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ReplacedIdentity>,
    /// The folder the file goes in, as on the chunked init.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_identity_id: Option<String>,
    /// The ordering this device holds for the file, as on the chunked init.
    pub held_change_seq: i64,
}

/// The `POST /api/v1/uploads/batch` (stage) request.
#[derive(Debug, Serialize)]
pub struct StageBatchRequest<'a> {
    pub device_id: &'a str,
    pub items: Vec<&'a StageItem>,
}

/// A staged file's `ok` result: the upload session now holding its block.
/// `stored` is false when the session already held it (a resumed stage).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StageResult {
    #[serde(default)]
    pub upload_id: String,
    #[serde(default)]
    pub stored: bool,
}

/// The `POST /api/v1/uploads/batch/finalize` request: the staged sessions to
/// publish, each finalized exactly as the single finalize route would.
#[derive(Debug, Serialize)]
pub struct FinalizeBatchRequest<'a> {
    pub upload_ids: Vec<&'a str>,
}

/// The `200` answer of every batch route: exactly one result per request
/// element, in request order. Required: a request always carries at least one
/// element, so a missing or `null` list is a malformed answer.
#[derive(Debug, Deserialize)]
pub struct BatchResponse<T> {
    pub results: Vec<BatchItemResult<T>>,
}

/// What the relay did with one element of a batch, tagged by `result`: `ok`
/// carries the single route's success fields, `error` the failure the single
/// route would have answered. An unknown tag fails the decode.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum BatchItemResult<T> {
    Ok(T),
    Error(BatchItemError),
}

/// A failed batch element: `http_status` is what the single route would have
/// answered, `code` the stable machine reason and `error` the human text.
#[derive(Debug, Clone, Deserialize)]
pub struct BatchItemError {
    pub http_status: u16,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub error: String,
}

/// `serialize_with` helper: bytes as a standard-alphabet, padded base64 string
/// (Go's `encoding/json` form for `[]byte`).
fn as_base64<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    use base64::Engine as _;
    serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// `skip_serializing_if` helper: omit a zero `i64`.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires a &T predicate"
)]
fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// `skip_serializing_if` helper: omit a `false` bool.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires a &T predicate"
)]
fn is_false(v: &bool) -> bool {
    !*v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_request_serializes_with_populated_platform_fields() {
        let req = DeviceRegistration {
            device_id: "abc123def456".to_owned(),
            hostname: "host-a".to_owned(),
            os: "darwin".to_owned(),
            arch: "arm64".to_owned(),
            folders: vec!["folder1".to_owned()],
        };
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
        assert_eq!(v["device_id"], "abc123def456");
        assert!(
            v.get("ip_address").is_none(),
            "the relay observes the address"
        );
        assert_eq!(v["hostname"], "host-a");
        assert_eq!(v["os"], "darwin");
        assert_eq!(v["arch"], "arm64");
        assert_eq!(v["folders"][0], "folder1");
    }

    #[test]
    fn empty_platform_fields_are_omitted_but_folders_is_always_present() {
        let req = DeviceRegistration {
            device_id: "d".to_owned(),
            hostname: String::new(),
            os: String::new(),
            arch: String::new(),
            folders: vec![],
        };
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
        let obj = v.as_object().unwrap();
        assert!(!obj.contains_key("hostname"), "empty hostname omitted");
        assert!(!obj.contains_key("os"), "empty os omitted");
        assert!(!obj.contains_key("arch"), "empty arch omitted");
        assert!(obj.contains_key("folders"), "folders always present");
        assert!(v["folders"].as_array().unwrap().is_empty(), "empty -> []");
    }

    #[test]
    fn register_response_deserializes_tolerantly() {
        let r: RegisterResponse =
            serde_json::from_str(r#"{"status":"registered","device_id":"d","extra":1}"#).unwrap();
        assert_eq!(r.status, "registered");
        assert_eq!(r.device_id, "d");
    }

    #[test]
    fn structured_device_limit_403_deserializes() {
        let e: DeviceLimitErrorResponse = serde_json::from_str(
            r#"{"error":"device limit exceeded","code":"device_limit_exceeded","current":5,"max":5}"#,
        )
        .unwrap();
        assert_eq!(e.code, "device_limit_exceeded");
        assert_eq!(e.current, 5);
        assert_eq!(e.max, 5);
    }

    #[test]
    fn a_plain_403_deserializes_with_defaults() {
        // The human `error` string is present on the wire but ignored (tolerant
        // deserialize), so a plain body still maps with empty code/zero counts.
        let e: DeviceLimitErrorResponse = serde_json::from_str(r#"{"error":"forbidden"}"#).unwrap();
        assert!(e.code.is_empty(), "no code on a plain 403 body");
        assert_eq!(e.current, 0);
        assert_eq!(e.max, 0);
    }

    #[test]
    fn upload_init_response_decodes_null_needed_blocks_as_empty() {
        // For a 0-byte file the relay returns `needed_blocks: null`.
        let r: ChunkedUploadInitResponse =
            serde_json::from_str(r#"{"upload_id":"u","needed_blocks":null,"reused_blocks":0}"#)
                .unwrap();
        assert_eq!(r.upload_id, "u");
        assert!(r.needed_blocks.is_empty(), "null -> empty needed_blocks");
        assert_eq!(r.reused_blocks, 0);
    }

    #[test]
    fn upload_init_response_decodes_present_needed_blocks() {
        let r: ChunkedUploadInitResponse =
            serde_json::from_str(r#"{"upload_id":"u","needed_blocks":[0,2],"reused_blocks":1}"#)
                .unwrap();
        assert_eq!(r.needed_blocks, vec![0, 2]);
    }

    #[test]
    fn upload_init_response_decodes_missing_needed_blocks_as_empty() {
        let r: ChunkedUploadInitResponse = serde_json::from_str(r#"{"upload_id":"u"}"#).unwrap();
        assert!(r.needed_blocks.is_empty(), "missing -> empty needed_blocks");
    }

    #[test]
    fn manifest_response_decodes_null_files_as_empty() {
        let r: ManifestResponse =
            serde_json::from_str(r#"{"folder_id":"f","files":null,"next_cursor":""}"#).unwrap();
        assert!(r.files.is_empty(), "null -> empty files");
    }

    #[test]
    fn notifications_response_decodes_null_notifications_as_empty() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":null,"next_since":7}"#).unwrap();
        assert!(r.notifications.is_empty(), "null -> empty notifications");
        assert_eq!(r.next_since, 7);
    }

    #[test]
    fn block_manifest_response_decodes_null_blocks_as_empty() {
        let r: BlockManifestResponse =
            serde_json::from_str(r#"{"file_id":"x","file_size":0,"block_size":0,"blocks":null}"#)
                .unwrap();
        assert!(r.blocks.is_empty(), "null -> empty blocks");
    }

    #[test]
    fn notifications_response_decodes_settings_versions_map() {
        let r: SyncNotificationsResponse = serde_json::from_str(
            r#"{"notifications":[],"next_since":3,"settings_versions":{"user":2,"folder:main":1}}"#,
        )
        .unwrap();
        assert_eq!(r.settings_versions.get("user"), Some(&2));
        assert_eq!(r.settings_versions.get("folder:main"), Some(&1));
    }

    #[test]
    fn notifications_response_missing_settings_versions_is_empty_map() {
        // A relay that omits the field decodes to an empty map.
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3}"#).unwrap();
        assert!(r.settings_versions.is_empty());
    }

    #[test]
    fn notifications_response_decodes_peer_count() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3,"peer_count":4}"#).unwrap();
        assert_eq!(r.peer_count, 4);
    }

    #[test]
    fn notifications_response_missing_peer_count_is_zero() {
        // Absent and "no peers" are the same number here: the status surface
        // shows 0 until a poll says otherwise.
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3}"#).unwrap();
        assert_eq!(r.peer_count, 0);
    }

    #[test]
    fn the_poll_answer_decodes_max_file_size() {
        let r: SyncNotificationsResponse = serde_json::from_str(
            r#"{"notifications":[],"next_since":3,"max_file_size":1048576,"upgrade_raises_max_file_size":true}"#,
        )
        .unwrap();
        assert_eq!(r.max_file_size, Some(1_048_576));
        assert!(r.upgrade_raises_max_file_size);
    }

    #[test]
    fn a_published_zero_max_file_size_is_no_limit_not_unknown() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3,"max_file_size":0}"#)
                .unwrap();
        assert_eq!(r.max_file_size, Some(0));
    }

    #[test]
    fn a_missing_max_file_size_reads_as_unknown() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3}"#).unwrap();
        assert_eq!(r.max_file_size, None);
        assert!(!r.upgrade_raises_max_file_size);
    }

    #[test]
    fn notifications_response_decodes_the_cursor_reset() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":91,"reset":true}"#).unwrap();
        assert!(r.reset);
        assert_eq!(r.next_since, 91);
    }

    #[test]
    fn notifications_response_missing_reset_is_false() {
        let r: SyncNotificationsResponse =
            serde_json::from_str(r#"{"notifications":[],"next_since":3}"#).unwrap();
        assert!(!r.reset);
    }

    #[test]
    fn settings_get_response_decodes_patterns_and_tolerates_null() {
        let r: SettingsGetResponse = serde_json::from_str(
            r#"{"scope":"user","version":4,"payload":{"patterns":["*.log","build/"]}}"#,
        )
        .unwrap();
        assert_eq!(r.version, 4);
        assert_eq!(r.payload.patterns, vec!["*.log", "build/"]);

        // Absent scope shape: version 0, empty payload object.
        let empty: SettingsGetResponse =
            serde_json::from_str(r#"{"scope":"user","version":0,"payload":{}}"#).unwrap();
        assert_eq!(empty.version, 0);
        assert!(empty.payload.patterns.is_empty());

        // A null patterns array coerces to empty (Go nil-slice tolerance).
        let nulled: SettingsGetResponse =
            serde_json::from_str(r#"{"scope":"user","version":1,"payload":{"patterns":null}}"#)
                .unwrap();
        assert!(nulled.payload.patterns.is_empty());
    }

    #[test]
    fn settings_put_request_serializes_expected_version_and_payload() {
        let req = SettingsPutRequest {
            expected_version: 2,
            payload: SettingsPayload {
                patterns: vec!["*.tmp".to_owned()],
                ..SettingsPayload::default()
            },
        };
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
        assert_eq!(v["expected_version"], 2);
        assert_eq!(v["payload"]["patterns"][0], "*.tmp");
        assert!(
            v["payload"].get("mode").is_none() && v["payload"].get("include").is_none(),
            "an except document holds its patterns alone: {v}"
        );
    }

    #[test]
    fn the_payload_keeps_fields_it_does_not_know() {
        let stored = r#"{"patterns":["*.tmp"],"mode":"only","include":["*.sav"],"later":{"x":1}}"#;
        let payload: SettingsPayload = serde_json::from_str(stored).unwrap();
        assert_eq!(payload.mode, FolderMode::Only);
        assert_eq!(payload.include, ["*.sav"]);
        assert_eq!(payload.unknown["later"]["x"], 1);
        let written: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&payload).unwrap()).unwrap();
        let read: serde_json::Value = serde_json::from_str(stored).unwrap();
        assert_eq!(written, read, "a round trip writes back every key");
    }

    #[test]
    fn a_null_key_in_the_payload_reads_as_its_default() {
        let payload: SettingsPayload =
            serde_json::from_str(r#"{"patterns":null,"mode":null,"include":null}"#).unwrap();
        assert_eq!(payload, SettingsPayload::default());
    }

    /// The announce status vocabulary is the relay's, spelled out: a rename on
    /// either side must fail here rather than in the field, where the delete
    /// path branches on it.
    #[test]
    fn announce_status_decodes_the_whole_closed_set() {
        for (wire, want) in [
            ("announced", AnnounceStatus::Announced),
            ("already_deleted", AnnounceStatus::AlreadyDeleted),
            ("unknown_identity", AnnounceStatus::UnknownIdentity),
            ("superseded", AnnounceStatus::Superseded),
            ("parent_unknown", AnnounceStatus::ParentUnknown),
        ] {
            let body = format!(r#"{{"status":"{wire}","change_seq":7}}"#);
            let resp: AnnounceResponse = serde_json::from_str(&body).unwrap();
            assert_eq!(resp.status, want, "status {wire}");
            assert_eq!(resp.status.as_str(), wire, "as_str round-trips {wire}");
            assert_eq!(resp.change_seq, 7);
        }
    }

    /// An unknown status and a missing status both fail the decode.
    #[test]
    fn announce_status_has_no_fallback_and_no_default() {
        assert!(
            serde_json::from_str::<AnnounceResponse>(r#"{"status":"weird","change_seq":0}"#)
                .is_err(),
            "an unknown status must not decode"
        );
        assert!(
            serde_json::from_str::<AnnounceResponse>(r#"{"change_seq":0}"#).is_err(),
            "a missing status must not decode"
        );
    }

    /// The one result of a single-element batch answer, which must be `ok`.
    fn only_ok<T: std::fmt::Debug>(r: BatchResponse<T>) -> T {
        assert_eq!(r.results.len(), 1, "one result per element");
        let ok = match r.results.into_iter().next() {
            Some(BatchItemResult::Ok(v)) => Some(v),
            _ => None,
        };
        ok.expect("an ok result")
    }

    /// The one result of a single-element batch answer, which must be `error`.
    fn only_error<T: std::fmt::Debug>(r: BatchResponse<T>) -> BatchItemError {
        assert_eq!(r.results.len(), 1, "one result per element");
        let err = match r.results.into_iter().next() {
            Some(BatchItemResult::Error(e)) => Some(e),
            _ => None,
        };
        err.expect("an error result")
    }

    #[test]
    fn a_batch_ok_result_carries_the_single_routes_fields() {
        let r: BatchResponse<AnnounceResponse> = serde_json::from_str(
            r#"{"results":[{"result":"ok","status":"announced","change_seq":12}]}"#,
        )
        .unwrap();
        let resp = only_ok(r);
        assert_eq!(resp.status, AnnounceStatus::Announced);
        assert_eq!(resp.change_seq, 12);
    }

    #[test]
    fn a_batch_error_result_carries_the_single_routes_status_and_code() {
        let r: BatchResponse<StageResult> = serde_json::from_str(
            r#"{"results":[{"result":"error","http_status":413,"code":"storage_quota_exceeded","error":"quota"}]}"#,
        )
        .unwrap();
        let e = only_error(r);
        assert_eq!(e.http_status, 413);
        assert_eq!(e.code, "storage_quota_exceeded");
        assert_eq!(e.error, "quota");
    }

    #[test]
    fn a_batch_finalize_ok_result_decodes_the_finalize_fields() {
        let r: BatchResponse<FinalizeUploadResponse> = serde_json::from_str(
            r#"{"results":[{"result":"ok","status":"completed","file_id":"f1","file_size":3,"manifest_updated":true,"change_seq":9,"content_seq":8}]}"#,
        )
        .unwrap();
        let fin = only_ok(r);
        assert_eq!(fin.file_id, "f1");
        assert!(fin.manifest_updated);
        assert_eq!(fin.change_seq, 9);
        assert_eq!(fin.content_seq, 8);
    }

    #[test]
    fn a_batch_stage_ok_result_decodes_the_session() {
        let r: BatchResponse<StageResult> = serde_json::from_str(
            r#"{"results":[{"result":"ok","upload_id":"u1","stored":false}]}"#,
        )
        .unwrap();
        let staged = only_ok(r);
        assert_eq!(staged.upload_id, "u1");
        assert!(!staged.stored);
    }

    #[test]
    fn a_batch_result_with_an_unknown_tag_fails_to_decode() {
        assert!(
            serde_json::from_str::<BatchResponse<StageResult>>(
                r#"{"results":[{"result":"maybe","upload_id":"u1"}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn a_batch_announce_result_with_an_unknown_status_fails_to_decode() {
        assert!(
            serde_json::from_str::<BatchResponse<AnnounceResponse>>(
                r#"{"results":[{"result":"ok","status":"weird","change_seq":1}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn a_stage_item_sends_its_content_as_standard_base64() {
        let item = StageItem {
            folder_id: "f".to_owned(),
            file_identity_id: "id".to_owned(),
            file_path: "a.txt".to_owned(),
            old_path: String::new(),
            event_type: "created".to_owned(),
            file_hash: "h".to_owned(),
            file_size: 3,
            last_modified: String::new(),
            base_content_seq: 0,
            content: vec![0xfb, 0xff, 0x00],
            replaces: Vec::new(),
            parent_identity_id: None,
            held_change_seq: 0,
        };
        let v: serde_json::Value = serde_json::to_value(&item).unwrap();
        assert_eq!(v["content"], "+/8A");
        assert_eq!(v["old_path"], "", "old_path is always present");
        assert_eq!(
            v["base_content_seq"], 0,
            "a base of none is sent, not omitted"
        );
        assert_eq!(
            v["held_change_seq"], 0,
            "an ordering of none is sent, not omitted"
        );
        assert!(
            v.get("last_modified").is_none(),
            "an unset mtime is omitted"
        );
        assert!(
            v.get("replaces").is_none(),
            "a write that replaced nothing omits the list"
        );
        assert!(
            v.get("parent_identity_id").is_none(),
            "a file placed by its path names no folder"
        );
    }

    /// The folder root is a folder named, not an absence: `""` is sent, so the
    /// relay places the file at the root instead of walking its path.
    #[test]
    fn a_stage_item_at_the_root_names_the_root() {
        let item = StageItem {
            folder_id: "f".to_owned(),
            file_identity_id: "id".to_owned(),
            file_path: "a.txt".to_owned(),
            old_path: String::new(),
            event_type: "created".to_owned(),
            file_hash: "h".to_owned(),
            file_size: 0,
            last_modified: String::new(),
            base_content_seq: 0,
            content: Vec::new(),
            replaces: Vec::new(),
            parent_identity_id: Some(String::new()),
            held_change_seq: 3,
        };
        let v: serde_json::Value = serde_json::to_value(&item).unwrap();
        assert_eq!(v["parent_identity_id"], "");
        assert_eq!(v["held_change_seq"], 3);
    }

    #[test]
    fn a_replaced_file_travels_with_its_identity_and_held_content() {
        let v = serde_json::to_value(ReplacedIdentity {
            file_identity_id: "id-draft".to_owned(),
            held_content_seq: 7,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"file_identity_id": "id-draft", "held_content_seq": 7})
        );
    }

    /// `change_seq` is optional on the wire because only `announced` carries
    /// one; the no-op statuses answer without it and must decode to zero.
    #[test]
    fn a_status_without_an_ordering_decodes_to_zero() {
        let resp: AnnounceResponse =
            serde_json::from_str(r#"{"status":"already_deleted"}"#).unwrap();
        assert_eq!(resp.status, AnnounceStatus::AlreadyDeleted);
        assert_eq!(resp.change_seq, 0);
    }
}
