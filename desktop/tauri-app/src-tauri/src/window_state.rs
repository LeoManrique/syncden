//! Window geometry persistence to `<configdir>/window-state.yaml`. The default
//! and minimum sizes are the layout contract's (`client_layout`);
//! `tauri.conf.json` holds a hand copy pinned by a test.

use std::fs;

use serde::{Deserialize, Serialize};
use syncden_ipc_contract::client_layout::{
    WINDOW_DEFAULT_HEIGHT, WINDOW_DEFAULT_WIDTH, WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH,
};

use crate::paths;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Default for WindowState {
    fn default() -> Self {
        // x/y = -1 means "let the window manager center the window".
        Self {
            x: -1,
            y: -1,
            width: WINDOW_DEFAULT_WIDTH,
            height: WINDOW_DEFAULT_HEIGHT,
        }
    }
}

impl WindowState {
    /// Loads geometry, falling back to defaults on any error (missing, parse,
    /// permission). Width/height are clamped to the window minimum so a
    /// corrupt file cannot produce a window smaller than it could be dragged
    /// to.
    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    fn try_load() -> Option<Self> {
        let path = paths::window_state_path().ok()?;
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            // The first launch; anything else is worth a line.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                tracing::warn!("window state read: {e}");
                return None;
            }
        };
        let mut state: Self = match serde_yaml::from_str(&raw) {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!("window state parse: {e}");
                return None;
            }
        };
        state.clamp();
        Some(state)
    }

    fn clamp(&mut self) {
        self.width = self.width.max(WINDOW_MIN_WIDTH);
        self.height = self.height.max(WINDOW_MIN_HEIGHT);
    }

    /// True when a real saved position exists and should be restored. A default
    /// (-1) position means "let the OS center".
    pub fn has_position(&self) -> bool {
        self.x >= 0 && self.y >= 0
    }

    /// Persists geometry, creating the config dir if needed.
    pub fn save(&self) -> Result<(), String> {
        paths::ensure_config_dir()?;
        let path = paths::window_state_path()?;
        let yaml = serde_yaml::to_string(self).map_err(|e| format!("marshal window state: {e}"))?;
        fs::write(&path, yaml).map_err(|e| format!("write window state: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tauri.conf.json` cannot import the crate, so its window block is a
    /// hand copy of `client_layout`, pinned here.
    #[test]
    fn the_config_window_block_mirrors_the_layout_contract() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("tauri.conf.json parses");
        let window = &conf["app"]["windows"][0];
        assert_eq!(window["width"], i64::from(WINDOW_DEFAULT_WIDTH));
        assert_eq!(window["height"], i64::from(WINDOW_DEFAULT_HEIGHT));
        assert_eq!(window["minWidth"], i64::from(WINDOW_MIN_WIDTH));
        assert_eq!(window["minHeight"], i64::from(WINDOW_MIN_HEIGHT));
    }

    #[test]
    fn a_restored_size_is_clamped_to_the_window_minimum() {
        let mut state = WindowState {
            x: 10,
            y: 10,
            width: 1,
            height: 1,
        };
        state.clamp();
        assert_eq!(
            (state.width, state.height),
            (WINDOW_MIN_WIDTH, WINDOW_MIN_HEIGHT)
        );
    }
}
