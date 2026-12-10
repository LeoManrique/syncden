import AppKit
import SwiftUI
import SyncdenKit

/// Owns native window concerns SwiftUI cannot express: the activation policy
/// (so an SPM executable shows its window), the window colour, the minimum
/// size, and saving the window geometry on close.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private var windowObserver: NSObjectProtocol?
    private var configured = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
        // The keyboard-vs-mouse tracker's event monitors must exist before
        // the first key press, or the first Tab into a tree draws no ring.
        _ = InputModality.shared
        // The WindowGroup creates its window on a later runloop turn, so
        // configure it on its first appearance.
        windowObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeKeyNotification, object: nil, queue: .main
        ) { [weak self] note in
            guard let window = note.object as? NSWindow else { return }
            MainActor.assumeIsolated { self?.configure(window) }
        }
        AppModel.shared.theme.onChange { theme in Self.paint(NSApp.windows, theme) }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    private func configure(_ window: NSWindow) {
        guard !configured else { return }
        configured = true
        if let windowObserver { NotificationCenter.default.removeObserver(windowObserver) }
        windowObserver = nil

        window.delegate = self
        window.minSize = NSSize(width: ContractLayout.windowMinWidth, height: ContractLayout.windowMinHeight)
        Self.paint([window], AppModel.shared.theme.current)
        window.title = "Syncden"

        let saved = WindowState.load()
        var frame = window.frame
        frame.size = NSSize(width: saved.width, height: saved.height)
        if saved.hasPosition {
            frame.origin = NSPoint(x: saved.x, y: saved.y)
            window.setFrame(frame, display: true)
        } else {
            window.setContentSize(frame.size)
            window.center()
        }
    }

    /// The native window colour is the theme's `--bg-primary`, so no frame is
    /// drawn in another theme's colour.
    private static func paint(_ windows: [NSWindow], _ theme: Theme) {
        let color = NSColor(Tokens.current(theme).bgPrimary)
        for window in windows { window.backgroundColor = color }
    }

    func windowWillClose(_ notification: Notification) {
        guard let window = notification.object as? NSWindow else { return }
        let frame = window.frame
        WindowState(
            x: Int(frame.origin.x),
            y: Int(frame.origin.y),
            width: Int(frame.size.width),
            height: Int(frame.size.height)
        ).save()
    }
}

@main
struct SyncdenApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    private let model: AppModel

    init() {
        // The log file opens before the model and its stores are built, so
        // every line they log is kept.
        Log.start()
        model = AppModel.shared
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .frame(minWidth: ContractLayout.windowMinWidth, minHeight: ContractLayout.windowMinHeight)
        }
        .commands {
            // Quit never stops the daemon, and there is no quit-and-stop item.
            // ⌘, toggles the Settings page, which lives in the main shell, so
            // the item is off on every gate.
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { model.nav.toggleSettings() }
                    .keyboardShortcut(",", modifiers: .command)
                    .disabled(model.rootScreen != .shell)
            }
            CommandGroup(replacing: .newItem) {}
        }
    }
}
