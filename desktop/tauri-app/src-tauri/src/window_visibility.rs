//! The window's visibility and focus as one host-published fact.
//!
//! The webview cannot reliably tell whether its window is visible, so the
//! host reads the window and publishes `window:visibility { visible, focused }`.
//! Tauri has no event for every hide, so the window is also read on a slow
//! clock; a focus or resize event makes the next read immediate. A sample
//! equal to the last published one is not emitted again.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Window, WindowEvent};

use crate::MAIN_WINDOW;

/// Host event carrying [`WindowVisibility`].
pub const WINDOW_VISIBILITY: &str = "window:visibility";

/// `window:visibility` payload: the window is on screen and not minimized;
/// the window is the active one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WindowVisibility {
    pub visible: bool,
    pub focused: bool,
}

/// How often the window is read without an event prompting it.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The last published sample (managed state).
#[derive(Default)]
struct Published(Mutex<Option<WindowVisibility>>);

/// Starts the slow clock. Called once from the app's setup.
pub fn start(app: &AppHandle) {
    app.manage(Published::default());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL_INTERVAL).await;
            let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
                break;
            };
            publish(&window.as_ref().window());
        }
    });
}

/// Reads the window at once after an event that can change what it shows.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if matches!(event, WindowEvent::Focused(_) | WindowEvent::Resized(_)) {
        publish(window);
    }
}

/// The window as it is now. Also the `get_window_visibility` command's
/// answer: the event goes out on change only, so a store reads the current
/// sample once its listener is live.
pub fn sample(window: &Window) -> WindowVisibility {
    WindowVisibility {
        visible: window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false),
        focused: window.is_focused().unwrap_or(false),
    }
}

fn publish(window: &Window) {
    let sample = sample(window);
    let Some(published) = window.try_state::<Published>() else {
        return;
    };
    {
        let mut last = published.0.lock().unwrap_or_else(PoisonError::into_inner);
        if *last == Some(sample) {
            return;
        }
        *last = Some(sample);
    }
    // Not under the lock: the emit crosses to the event loop, which may be
    // the thread waiting for the lock. A failed emit clears the latch so the
    // next read goes out again.
    if let Err(e) = window.emit(WINDOW_VISIBILITY, sample) {
        tracing::warn!("emit {WINDOW_VISIBILITY}: {e}");
        *published.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}
