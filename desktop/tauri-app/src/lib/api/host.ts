// Host-local command results, produced by the Tauri host itself rather than
// the daemon, so they are not part of the generated IPC contract.
// Defined in: src-tauri/src/updater.rs (UpdateInfo), src-tauri/src/native.rs
// (Environment), src-tauri/src/state.rs (DaemonPhase),
// src-tauri/src/window_visibility.rs (WindowVisibility),
// src-tauri/src/commands.rs (DashboardPage).

// A web dashboard page the app links to: "Manage devices" opens `devices`,
// "Manage plan" opens `plan`.
export type DashboardPage = 'devices' | 'plan'

// Payload of the host event `window:visibility`: whether the window is on
// screen and not minimized. The host publishes it after every focus or resize
// event because the page's own `visibilityState` is unreliable in Tauri.
export interface WindowVisibility {
  // On screen and not minimized.
  visible: boolean
  // The window is the active one.
  focused: boolean
}

// Payload of the host event `daemon:version-mismatch`: the daemon answering
// the event stream is not this build's (it was swapped underneath the running
// app). Never cleared; Relaunch resolves it.
export interface VersionMismatch {
  daemon: string
  gui: string
}

// Where the host stands with the daemon: `starting` while a
// service attempt (the launch, or a Retry) runs; `ready` once a compatible
// daemon answered; `unavailable` with the attempt's reason otherwise.
export type DaemonPhase =
  | { phase: 'starting' }
  | { phase: 'ready' }
  | { phase: 'unavailable'; detail: string }

export interface UpdateInfo {
  available: boolean
  version: string
  url: string
}

export interface Environment {
  // `darwin`, `windows` or `linux`.
  platform: string
}
