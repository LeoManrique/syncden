import Foundation
import Observation

/// The account's plan and usage, read-only.
@MainActor @Observable
public final class BillingStore {
    private let client: IPCClient
    private let relay: RelayStore
    /// The poll pauses while the app is not in front of the user.
    private let visibility: any AppPresence

    public var me: BillingMeResponse?
    public var loading = true
    public var error: String?
    @ObservationIgnored private var pollTimer: Timer?
    /// Requests in flight; a tick never stacks on one.
    @ObservationIgnored private var inFlight = 0
    /// Bumped by `forget()`: a response from before it belongs to the account
    /// that was signed out and must not land.
    @ObservationIgnored private var epoch = 0
    public init(client: IPCClient, relay: RelayStore, visibility: any AppPresence) {
        self.client = client
        self.relay = relay
        self.visibility = visibility
    }

    public var storagePercent: Double {
        guard let me, me.storage_bytes_quota > 0 else { return 0 }
        return min(100, Double(me.storage_bytes_used) / Double(me.storage_bytes_quota) * 100)
    }

    public var devicesPercent: Double {
        guard let me, me.devices_quota > 0 else { return 0 }
        return min(100, Double(me.devices_used) / Double(me.devices_quota) * 100)
    }

    public var storageWarning: Bool { storagePercent >= Double(ContractPolicy.storageWarningPercent) }

    public var isPaid: Bool {
        guard let id = me?.plan_id, !id.isEmpty else { return false }
        return id != "free"
    }

    public var trialDaysLeft: Int? {
        guard me?.subscription_status == "trialing", let end = me?.current_period_end else { return nil }
        let remainingMs = Double(end) * 1000 - Date().timeIntervalSince1970 * 1000
        if remainingMs <= 0 { return 0 }
        return Int(ceil(remainingMs / 86_400_000))
    }

    /// Polls billing while the app is visible and the user is signed in,
    /// refreshing at once when both start to hold.
    public func start() {
        visibility.onChange { [weak self] in self?.reconcilePoll() }
        // Coming back to the front refreshes at once.
        visibility.onActivate { [weak self] in self?.pollTick() }
        relay.onSignInChange { [weak self] in self?.reconcilePoll() }
        reconcilePoll()
    }

    private func reconcilePoll() {
        let signedIn = relay.authenticated
        if !signedIn { forget() }
        setPolling(signedIn && visibility.visible)
    }

    private func setPolling(_ on: Bool) {
        if on, pollTimer == nil {
            launchRefresh()
            pollTimer = Timer.scheduledTimer(
                withTimeInterval: ContractPolicy.billingPollInterval, repeats: true
            ) { [weak self] _ in
                Task { @MainActor [weak self] in self?.pollTick() }
            }
        } else if !on, let timer = pollTimer {
            timer.invalidate()
            pollTimer = nil
        }
    }

    /// A tick never stacks a second request on one in flight, and never runs
    /// while the poll is paused.
    private func pollTick() {
        guard pollTimer != nil, inFlight == 0 else { return }
        launchRefresh()
    }

    /// Counts the request from this very turn, so a tick landing before the
    /// task body runs still sees it in flight.
    private func launchRefresh() {
        inFlight += 1
        Task {
            await fetch()
            inFlight -= 1
        }
    }

    /// Drops the signed-out account's billing, including any response still
    /// in flight.
    private func forget() {
        epoch += 1
        me = nil
        error = nil
        loading = true
    }

    private func fetch() async {
        let epoch = self.epoch
        do {
            let me = try await client.getBillingMe()
            guard epoch == self.epoch else { return }
            self.me = me
            error = nil
        } catch {
            guard epoch == self.epoch else { return }
            Log.warn("billing refresh: \(error)")
            self.error = String(describing: error)
        }
        loading = false
    }
}
