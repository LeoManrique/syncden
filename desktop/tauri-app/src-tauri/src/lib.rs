//! The Syncden Tauri host: it owns the window, launches or connects to the
//! `syncdend` daemon, exposes the command surface, forwards daemon SSE events
//! onto the Tauri event bus, and persists window geometry. The webview UI is
//! the shared Svelte frontend.

mod commands;
mod ipc;
mod native;
mod paths;
mod service;
mod spawn;
mod state;
mod updater;
mod window_state;
mod window_visibility;

use syncden_ipc_contract::client_layout::{WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH};
use syncden_ipc_contract::client_policy::{GUI_LOG_FILE, roll_log_at_boot};
use tauri::{LogicalPosition, LogicalSize, Manager, WindowEvent};

use state::AppState;
use window_state::WindowState;

/// App version surfaced by `get_version` and shown beside the logo.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Label of the one window (`tauri.conf.json`).
pub(crate) const MAIN_WINDOW: &str = "main";

/// Entry point invoked by `main.rs`.
///
/// # Panics
/// Panics if the Tauri runtime fails to initialize.
pub fn run() {
    init_logging();

    let socket_path = match paths::socket_path() {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("resolve socket path: {e}");
            // A best-effort default, so the UI still opens and shows the error.
            paths::config_dir().map_or_else(
                |_| std::path::PathBuf::from("daemon.sock"),
                |d| d.join("daemon.sock"),
            )
        }
    };

    let saved = WindowState::load();

    tauri::Builder::default()
        // Registered first, as the plugin requires: a second launch exits and
        // brings the existing window to the front.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            focus_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new(socket_path, VERSION.to_string()))
        .setup(move |app| {
            apply_window_geometry(app, &saved);
            window_visibility::start(app.handle());
            service::start(app);
            Ok(())
        })
        .on_window_event(|window, event| {
            window_visibility::on_window_event(window, event);
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                // Snapshot geometry while the window is still alive. The
                // detached daemon keeps running.
                save_window_geometry(window);
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::await_daemon,
            commands::retry_daemon,
            commands::get_config,
            commands::get_account_devices,
            commands::add_folder,
            commands::folder_rules,
            commands::update_folder,
            commands::remove_folder,
            commands::replace_ignore,
            commands::get_all_folder_watch_statuses,
            commands::get_tracked_files,
            commands::get_sync_stats,
            commands::open_file_in_explorer,
            commands::open_folder,
            commands::get_remote_files,
            commands::delete_remote_file,
            commands::get_recent_events,
            commands::clear_events,
            commands::get_pending_uploads,
            commands::get_pending_downloads,
            commands::pause_folder,
            commands::resume_folder,
            commands::login,
            commands::cancel_login,
            commands::logout,
            commands::open_web_dashboard,
            commands::get_relay_status,
            commands::get_billing_me,
            commands::open_folder_dialog,
            commands::open_config_file,
            commands::show_logs,
            commands::open_external_url,
            commands::get_environment,
            commands::get_version,
            commands::check_for_update,
            commands::relaunch,
            commands::get_version_mismatch,
            commands::get_window_visibility,
            commands::report_error,
            commands::is_autostart_enabled,
            commands::set_autostart_enabled,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Syncden");
}

/// Brings the existing window to the front (a second launch).
fn focus_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Restores saved window geometry and applies the layout contract's minimum
/// size. The window always shows.
fn apply_window_geometry(app: &tauri::App, saved: &WindowState) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let _ = window.set_min_size(Some(LogicalSize::new(
        f64::from(WINDOW_MIN_WIDTH),
        f64::from(WINDOW_MIN_HEIGHT),
    )));
    let _ = window.set_size(LogicalSize::new(
        f64::from(saved.width),
        f64::from(saved.height),
    ));
    if saved.has_position() {
        let _ = window.set_position(LogicalPosition::new(f64::from(saved.x), f64::from(saved.y)));
    }
}

/// Persists the window's current logical geometry to `window-state.yaml`.
fn save_window_geometry(window: &tauri::Window) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let pos = pos.to_logical::<i32>(scale);
    let size = size.to_logical::<i32>(scale);
    let geometry = WindowState {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
    };
    if let Err(e) = geometry.save() {
        tracing::warn!("save window geometry: {e}");
    }
}

/// Logs to an append-mode `syncden-gui.log` in the config dir, rolled aside at
/// boot when too large, and to stderr. The file writer is synchronous because
/// Tauri exits through `std::process::exit`. When the file cannot be opened
/// the process logs to stderr alone and says so.
fn init_logging() {
    use tracing_appender::rolling::{RollingFileAppender, Rotation};
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::fmt::writer::MakeWriterExt;

    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    let opened = paths::ensure_config_dir().and_then(|dir| {
        let path = dir.join(GUI_LOG_FILE);
        roll_log_at_boot(&path);
        let file = RollingFileAppender::builder()
            .rotation(Rotation::NEVER)
            .filename_prefix(GUI_LOG_FILE)
            .build(&dir)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        Ok((file, path))
    });

    match opened {
        Ok((file, path)) => {
            tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_ansi(false)
                .with_writer(std::io::stderr.and(file))
                .init();
            tracing::info!(version = VERSION, path = %path.display(), "Syncden GUI starting");
        }
        Err(reason) => {
            tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_ansi(false)
                .with_writer(std::io::stderr)
                .init();
            tracing::warn!(
                version = VERSION,
                "Syncden GUI starting; no log file ({reason})"
            );
        }
    }
}
