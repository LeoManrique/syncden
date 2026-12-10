//! The IPC wire contract between `syncdend` and its GUIs.
//!
//! Every route path, push-event name, request body and response body that
//! crosses the local IPC endpoint (HTTP, JSON and SSE over a Unix socket or a
//! Windows named pipe) is defined here, so a field added or dropped on one side
//! is a compile error on the other. The web UI, the Swift apps and the Android
//! app use generated files (`scripts/gen_ipc_contract.sh` lists every file):
//!
//! - the wire types, by `typeshare`: `types.ts`, `Contract.swift`,
//!   `Contract.kt`;
//! - the [`client_policy`] constants, the [`client_layout`] tokens and the
//!   [`client_copy`] text, by the `ipc-contract-constants` bin: `policy.ts`,
//!   `layout.ts`, `copy.ts`, and `Contract{Policy,Layout,Copy}` in Swift and
//!   Kotlin;
//! - the [`routes`] paths and query names, by the same bin: `ContractRoutes` in
//!   Swift and Kotlin only, since the webview invokes host commands, not paths.
//!
//! Generated files are never edited by hand.
//!
//! # Conventions
//!
//! - Field names are the JSON wire names (`snake_case`), kept verbatim by the
//!   generated clients.
//! - A field the daemon may omit is `Option<T>` with
//!   `skip_serializing_if = "Option::is_none"`, never an empty string.
//! - Lists are always arrays (`[]`, never `null`).
//! - Timestamps are `RFC3339Nano` UTC strings; byte sizes and counters are 64-bit.
//! - String vocabularies (`relay_status`, `watch_status`, ...) are `pub const`
//!   literals next to the type that carries them.
//! - Every wire type carries `#[typeshare]`, except the SSE envelope
//!   ([`events::Event`]), whose payload is untyped JSON; clients get the
//!   [`events::EventKind`] vocabulary and each payload's own type instead.

/// A 64-bit signed wire integer (byte sizes, counters, epoch seconds).
///
/// Plain `i64` to Rust. The alias exists for `typeshare`, which refuses bare
/// 64-bit primitives (JavaScript numbers hold 53 bits); `typeshare.toml` maps
/// this name to `number` in TypeScript and `Int64` in Swift.
pub type Int64 = i64;
/// A 64-bit unsigned wire integer (ids, drop counters). See [`Int64`].
pub type UInt64 = u64;

pub mod activity;
pub mod auth;
pub mod autostart;
pub mod billing;
pub mod client_copy;
pub mod client_layout;
pub mod client_policy;
pub mod control;
pub mod events;
pub mod files;
pub mod folders;
pub mod queue;
pub mod relay;
pub mod routes;
pub mod sync_activity;

/// Shared `serde` helpers for the omit-when-empty wire conventions.
mod serde_util {
    /// `skip_serializing_if` predicate: omit an absent or empty string. Used
    /// where the daemon decodes a value from the relay (which may send `""`)
    /// and the IPC wire must render absence, not an empty string.
    #[expect(
        clippy::ref_option,
        reason = "serde's skip_serializing_if passes the field by reference"
    )]
    pub(crate) fn none_or_empty(value: &Option<String>) -> bool {
        value.as_deref().is_none_or(str::is_empty)
    }
}
