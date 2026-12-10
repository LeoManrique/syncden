//! Design tokens every GUI lays out identically: window geometry and the
//! fixed widths of the shared screens. The Tauri host reads these directly;
//! the other clients read the files the `ipc-contract-constants` bin generates
//! from this module.
//!
//! Every value is a logical pixel (a point on macOS).

/// The main window's first-launch size, and what a corrupt saved geometry
/// falls back to.
pub const WINDOW_DEFAULT_WIDTH: i32 = 1024;
/// See [`WINDOW_DEFAULT_WIDTH`].
pub const WINDOW_DEFAULT_HEIGHT: i32 = 768;

/// The smallest size the main window can be resized to. A restored geometry
/// is clamped to it as well, so the window never opens at a size it could not
/// be dragged to.
pub const WINDOW_MIN_WIDTH: i32 = 600;
/// See [`WINDOW_MIN_WIDTH`].
pub const WINDOW_MIN_HEIGHT: i32 = 400;

/// The navigation sidebar's fixed width.
pub const SIDEBAR_WIDTH: i32 = 224;

/// The folder page's Files tab: the file browser's fixed height, its tree
/// scrolling inside the card, and the inspector beside it scrolling on its
/// own.
pub const FILE_BROWSER_HEIGHT: i32 = 500;
/// The file inspector's width beside the file browser.
pub const FILE_INSPECTOR_WIDTH: i32 = 300;
/// The widest the file browser's search field grows.
pub const FILE_SEARCH_WIDTH: i32 = 240;
/// The widest the folder page's tab picker grows.
pub const FOLDER_TABS_WIDTH: i32 = 320;
/// The narrowest a card column gets (a folder's Options tab, Account,
/// Settings): a page narrower than two of them stacks the cards in one
/// column.
pub const OPTIONS_COLUMN_MIN_WIDTH: i32 = 280;
/// Horizontal indent per tree nesting level.
pub const TREE_INDENT_STEP: i32 = 20;
/// Horizontal indent of a root-level tree row.
pub const TREE_INDENT_BASE: i32 = 12;

/// The width of a centred card on a full-window screen: the sign-in card and
/// the startup-failure card.
pub const CENTERED_CARD_WIDTH: i32 = 384;

/// The width of the sign-in screen's notices over its card (a relaunch, an
/// update): wider than the card, so the install command wraps less.
pub const GATE_NOTICE_WIDTH: i32 = 520;

/// The widest a page's content column grows (Account, Settings). A wider
/// window leaves the rest as margin either side, so lines stay readable.
pub const PAGE_WIDTH: i32 = 880;

/// A sheet's panel (Add folder): centred over the shell, a scrim behind it.
pub const SHEET_WIDTH: i32 = 480;

// The default window fits the minimum, and every fixed width fits the smallest
// window: checked at compile time so a token edit cannot ship a layout that
// cannot be laid out.
const _: () = {
    assert!(WINDOW_DEFAULT_WIDTH >= WINDOW_MIN_WIDTH);
    assert!(WINDOW_DEFAULT_HEIGHT >= WINDOW_MIN_HEIGHT);
    assert!(SIDEBAR_WIDTH < WINDOW_MIN_WIDTH);
    assert!(CENTERED_CARD_WIDTH < WINDOW_MIN_WIDTH);
    assert!(GATE_NOTICE_WIDTH < WINDOW_MIN_WIDTH);
    assert!(SHEET_WIDTH < WINDOW_MIN_WIDTH);
    assert!(FILE_INSPECTOR_WIDTH < PAGE_WIDTH);
    assert!(2 * OPTIONS_COLUMN_MIN_WIDTH < PAGE_WIDTH);
};
