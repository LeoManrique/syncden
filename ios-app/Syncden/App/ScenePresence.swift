import SwiftUI
import SyncdenKit

/// Whether the app is in front, from its scene phase: the gate for the
/// polls that read the relay. An inactive scene (the app switcher, a system
/// sheet) still counts as in front, as it does for the core.
final class ScenePresence: AppPresence {
    private(set) var visible = false
    private var changeObservers: [@MainActor () -> Void] = []
    private var activateObservers: [@MainActor () -> Void] = []

    func onChange(_ observer: @escaping @MainActor () -> Void) {
        changeObservers.append(observer)
    }

    func onActivate(_ observer: @escaping @MainActor () -> Void) {
        activateObservers.append(observer)
    }

    func phaseChanged(_ phase: ScenePhase) {
        let nowVisible = phase != .background
        if nowVisible != visible {
            visible = nowVisible
            for observer in changeObservers { observer() }
        }
        if phase == .active {
            for observer in activateObservers { observer() }
        }
    }
}
