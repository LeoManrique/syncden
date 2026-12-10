//! Local daemon IPC: the socket/pipe HTTP client and the SSE event forwarder.
//! Every route, event and DTO comes from `syncden-ipc-contract`, the crate the
//! webview's `types.ts` is also generated from.

pub mod client;
pub mod events;

pub use client::IpcClient;
