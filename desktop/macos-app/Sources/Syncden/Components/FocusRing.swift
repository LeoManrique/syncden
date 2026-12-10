import AppKit
import SwiftUI
import SyncdenKit

/// Whether the last input came from the keyboard (a key press sets it, a mouse
/// press clears it), like the web's `:focus-visible`. Two app-local event
/// monitors, alive for the process.
@MainActor @Observable
final class InputModality {
    static let shared = InputModality()

    private(set) var keyboard = false
    private var monitors: [Any] = []

    private init() {
        monitors = [
            NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                self?.set(keyboard: true)
                return event
            },
            NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
                self?.set(keyboard: false)
                return event
            },
        ].compactMap { $0 }
    }

    /// Monitors run on the main thread; hop onto the actor for the mutation.
    private nonisolated func set(keyboard: Bool) {
        MainActor.assumeIsolated { self.keyboard = keyboard }
    }
}

extension View {
    /// A custom focusable row's focus ring: a 2 pt accent ring drawn only while
    /// `focused` and the last input was the keyboard, in place of the system
    /// ring. Inset into the row's bounds, so a scroll view cannot clip it.
    func keyboardFocusRing(_ focused: Bool) -> some View {
        focusEffectDisabled()
            .overlay { if focused { KeyboardFocusRing() } }
    }
}

private struct KeyboardFocusRing: View {
    @Environment(\.tokens) private var tokens

    var body: some View {
        if InputModality.shared.keyboard {
            RoundedRectangle(cornerRadius: Metrics.radiusChip, style: .continuous)
                .strokeBorder(tokens.accentPrimary, lineWidth: 2)
                .allowsHitTesting(false)
        }
    }
}
