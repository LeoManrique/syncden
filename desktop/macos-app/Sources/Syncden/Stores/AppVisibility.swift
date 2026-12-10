import AppKit
import Observation
import SyncdenKit

/// Whether the app is in front of the user, from AppKit: the macOS app's
/// `AppPresence`.
@MainActor @Observable
final class AppVisibility: AppPresence {
    /// The app is not hidden and the system can draw one of its windows.
    private(set) var visible = true

    /// Whether the app is hidden (⌘H), from AppKit's own hide notifications:
    /// Apple documents occlusion for minimized, covered and off-Space windows,
    /// not for a hidden app, so hiding is tracked on its own.
    @ObservationIgnored private var hidden = false
    @ObservationIgnored private var observers: [NSObjectProtocol] = []
    @ObservationIgnored private var changeObservers: [@MainActor () -> Void] = []
    @ObservationIgnored private var activateObservers: [@MainActor () -> Void] = []

    func onChange(_ observer: @escaping @MainActor () -> Void) {
        changeObservers.append(observer)
    }

    func onActivate(_ observer: @escaping @MainActor () -> Void) {
        activateObservers.append(observer)
    }

    func start() {
        guard observers.isEmpty else { return }
        hidden = NSApplication.shared.isHidden
        visible = Self.drawable(hidden: hidden)
        let center = NotificationCenter.default
        let observe = { (name: Notification.Name, handler: @escaping @MainActor () -> Void) in
            center.addObserver(forName: name, object: nil, queue: .main) { _ in
                Task { @MainActor in handler() }
            }
        }
        observers = [
            observe(NSApplication.didChangeOcclusionStateNotification) { [weak self] in
                self?.update()
            },
            observe(NSApplication.didHideNotification) { [weak self] in
                self?.hidden = true
                self?.update()
            },
            observe(NSApplication.didUnhideNotification) { [weak self] in
                self?.hidden = false
                self?.update()
            },
            observe(NSApplication.didBecomeActiveNotification) { [weak self] in
                self?.activateObservers.forEach { $0() }
            },
        ]
    }

    /// Drawable unless hidden or occluded (minimized, fully covered, on another
    /// Space, or behind the screen saver). Exact app-wide only because the app
    /// owns no status item.
    private static func drawable(hidden: Bool) -> Bool {
        !hidden && NSApplication.shared.occlusionState.contains(.visible)
    }

    private func update() {
        let now = Self.drawable(hidden: hidden)
        guard now != visible else { return }
        visible = now
        changeObservers.forEach { $0() }
    }
}
