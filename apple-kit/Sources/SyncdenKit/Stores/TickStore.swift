import Foundation
import Observation

/// The shared clock the relative-time labels ("2m ago") read, ticking every
/// `tickInterval`.
@MainActor @Observable
public final class TickStore {
    public var now = Date()
    private var started = false

    public init() {}

    public func start() {
        guard !started else { return }
        started = true
        Timer.scheduledTimer(withTimeInterval: ContractPolicy.tickInterval, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.now = Date() }
        }
    }
}
