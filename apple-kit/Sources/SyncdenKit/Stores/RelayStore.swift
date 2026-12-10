import Foundation
import Observation

/// The sign-out's copy.
public enum SignOutCopy {
    public static func failed(_ detail: String) -> String { "Couldn't sign out: \(detail)" }
}

@MainActor @Observable
public final class RelayStore {
    private let client: IPCClient
    private let bus: EventBus

    public var status: RelayStatusInfo? {
        didSet {
            guard oldValue?.authenticated != status?.authenticated else { return }
            // A session boundary retires the last sign-out failure.
            signOutError = nil
            for observer in signInObservers { observer() }
        }
    }
    /// Whether the first relay-status fetch has completed. Until it has,
    /// `authenticated` is only its default `false`, not a known "signed out".
    public var loaded = false
    /// A sign-out is in flight: the Sign Out button is inert meanwhile.
    public var signingOut = false
    /// The last sign-out's failure; cleared by the next attempt and whenever
    /// `authenticated` changes.
    public var signOutError: String?

    /// Called on every change of `authenticated`, whatever path changed it.
    @ObservationIgnored private var signInObservers: [@MainActor () -> Void] = []

    public init(client: IPCClient, bus: EventBus) {
        self.client = client
        self.bus = bus
    }

    public var authenticated: Bool { status?.authenticated ?? false }

    /// The largest file the relay takes from this account, once a poll has
    /// published a limit; nil while none is known or when there is none (0).
    public var maxFileSize: Int64? {
        guard let size = status?.max_file_size, size > 0 else { return nil }
        return size
    }

    /// Whether another plan would take a larger file, so a file over the
    /// limit is worth an upgrade.
    public var upgradeRaisesMaxFileSize: Bool { status?.upgrade_raises_max_file_size ?? false }

    public func onSignInChange(_ observer: @escaping @MainActor () -> Void) {
        signInObservers.append(observer)
    }

    public func start() {
        bus.subscribe(.relayStatusChanged) { [weak self] data in
            guard let self else { return }
            if let status = decode(RelayStatusInfo.self, data) { self.status = status }
            else { Task { await self.refresh() } }
        }
        // `auth:changed` comes paired with `relay:status-changed`; re-pulling
        // on it too covers a dropped pair.
        bus.subscribe(.authChanged) { [weak self] _ in
            Task { await self?.refresh() }
        }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in
            Task { await self?.refresh() }
        }
        Task { await loadInitial() }
    }

    /// The gating first read, through `firstLoad`. A read that fails for good
    /// is logged and leaves `status` nil.
    private func loadInitial() async {
        do {
            status = try await firstLoad { try await self.client.getRelayStatus() }
        } catch {
            Log.error("relay status first load: \(error)")
        }
        loaded = true
    }

    /// A re-read. On failure it keeps the last-known status, so a transient
    /// error never reads as a sign-out.
    public func refresh() async {
        do {
            status = try await client.getRelayStatus()
        } catch {
            Log.warn("relay status refresh: \(error)")
        }
    }

    /// The sign-out: `logout`, then a re-read. A failure sets `signOutError`
    /// and re-reads nothing.
    public func signOut() async {
        guard !signingOut else { return }
        signingOut = true
        signOutError = nil
        defer { signingOut = false }
        do {
            try await client.logout()
            await refresh()
        } catch {
            Log.error("logout: \(error)")
            signOutError = SignOutCopy.failed(IPCError.userDetail(of: error))
        }
    }
}
