import AppKit
import Foundation
import Network
import Observation
import SyncdenKit

// MARK: - theme

@MainActor @Observable
final class ThemeStore {
    private static let key = "syncden.theme"

    /// Resolved from the persisted value at init, so the first frame and the
    /// native window colour are already the user's theme.
    var current: Theme = ThemeStore.persisted() {
        didSet { for observer in observers { observer(current) } }
    }

    /// Native window concerns follow the theme (the window colour); they
    /// register here and are called on the main actor after every change.
    @ObservationIgnored private var observers: [@MainActor (Theme) -> Void] = []

    private static func persisted() -> Theme {
        guard let raw = UserDefaults.standard.string(forKey: key), let theme = Theme(rawValue: raw) else {
            return .dark
        }
        return theme
    }

    func onChange(_ observer: @escaping @MainActor (Theme) -> Void) {
        observers.append(observer)
    }

    func set(_ theme: Theme) {
        guard theme != current else { return }
        current = theme
        UserDefaults.standard.set(theme.rawValue, forKey: Self.key)
    }
}

// MARK: - update

/// One-shot update check. A failed check reads as "already current", so the
/// store re-checks when the network comes back, at most
/// `ContractPolicy.updateMaxRechecks` times to spare GitHub's rate limit.
@MainActor @Observable
final class UpdateStore {
    var info: UpdateInfo?
    var dismissed = false

    private var rechecks = 0
    private var checking = false
    private var monitor: NWPathMonitor?
    /// The last path status the monitor reported, so a re-check fires on the
    /// unsatisfied→satisfied edge only; `nil` until the first report.
    private var lastStatus: NWPath.Status?
    /// The re-check waiting out [`settleDelay`](x-source-tag://settleDelay).
    private var pendingRecheck: Task<Void, Never>?
    /// How long a fresh `.satisfied` must hold before it counts as the network
    /// coming back, since path signals are transient around an interface
    /// switch, a VPN coming up or a wake from sleep.
    private static let settleDelay: Duration = .milliseconds(500)

    func start() {
        Task {
            await check()
            // The check is one-shot, so an app launched offline watches for
            // the network to come back.
            if info == nil { watchForNetwork() }
        }
    }

    private func check() async {
        checking = true
        defer { checking = false }
        let result = await Updater.checkForUpdate(current: AppInfo.version)
        guard result.available else { return }
        info = result
        stopWatching()
    }

    /// Watches for the network coming back: only a transition into
    /// `.satisfied` counts, and the monitor's first report is a sample. The
    /// monitor runs on the main queue, so its reports reach the actor in order.
    private func watchForNetwork() {
        guard monitor == nil else { return }
        let monitor = NWPathMonitor()
        self.monitor = monitor
        monitor.pathUpdateHandler = { [weak self] path in
            MainActor.assumeIsolated { self?.pathChanged(to: path.status) }
        }
        monitor.start(queue: .main)
    }

    private func pathChanged(to status: NWPath.Status) {
        let previous = lastStatus
        lastStatus = status
        guard let previous, previous != .satisfied, status == .satisfied else { return }
        pendingRecheck?.cancel()
        pendingRecheck = Task { [weak self] in
            try? await Task.sleep(for: Self.settleDelay)
            // A path that dipped again meanwhile is not the network back.
            guard !Task.isCancelled, let self, self.monitor?.currentPath.status == .satisfied else { return }
            // Past the settle: a later edge must not cancel the request.
            self.pendingRecheck = nil
            await self.recheck()
        }
    }

    /// One re-check per edge, never overlapping a check in flight (a link
    /// that flaps during the request would otherwise spend two of the
    /// contract's re-checks on one reconnect); the watch ends with the budget.
    private func recheck() async {
        guard info == nil, !checking, rechecks < ContractPolicy.updateMaxRechecks else { return }
        rechecks += 1
        await check()
        if rechecks >= ContractPolicy.updateMaxRechecks { stopWatching() }
    }

    private func stopWatching() {
        pendingRecheck?.cancel()
        pendingRecheck = nil
        monitor?.cancel()
        monitor = nil
    }

    /// A newer version is out and its notice was not closed: Home's foot
    /// line and the sign-in screen show it.
    var showsNotice: Bool { info?.available == true && !dismissed }

    func dismiss() { dismissed = true }
}

// MARK: - login

/// Where the sign-in flow stands.
enum LoginPhase: Equatable {
    /// Nothing in flight: the card offers the Google button.
    case idle
    /// The blocking `login` call is out; the daemon is fetching the OAuth
    /// client from the relay and has not reached its browser step.
    case starting
    /// `auth:login-started` arrived: the browser was opened (or the open
    /// failed) and the daemon waits on its loopback redirect.
    case browser
}

/// The sign-in card's copy.
enum LoginCopy {
    static let inProgress = "A sign-in is already in progress. Finish it in your browser, or cancel it and try again."
    static let timedOut = "Sign-in timed out. Try again."
    static func failed(_ detail: String) -> String { "Sign-in failed: \(detail)" }
    static func cancelFailed(_ detail: String) -> String { "Couldn't cancel: \(detail)" }
    static func dashboardFailed(_ detail: String) -> String { "Couldn't open dashboard: \(detail)" }

    /// The daemon's own timeout (`OAuthError::Timeout`, "login timed out
    /// after 5 minutes"), which arrives as a 500 like every other flow
    /// failure; matched by prefix, and rendered as the client deadline is.
    private static let daemonTimeoutPrefix = "login timed out"

    /// The one error-to-copy mapping: a 409 is another attempt in flight,
    /// the daemon's timeout and the client's deadline read the same, any
    /// other daemon reply shows its parsed `error` (never the raw
    /// `ipc: <status> …`), and an unreachable daemon or an oversized reply
    /// the fixed copy (`IPCError.userDetail`).
    static func failure(_ error: Error) -> String {
        guard let ipc = error as? IPCError else { return failed(String(describing: error)) }
        switch ipc {
        case .timeout:
            return timedOut
        case .api(status: 409, _):
            return inProgress
        case let .api(_, message):
            return message.hasPrefix(daemonTimeoutPrefix) ? timedOut : failed(message)
        case .transport, .tooLarge:
            return failed(ipc.userDetail)
        }
    }
}

/// The sign-in flow: one blocking `login` call whose browser step the daemon
/// announces over the stream, a Cancel that ends it, and the copy the card
/// renders. A store because its state comes from both the call and a push event.
@MainActor @Observable
final class LoginStore {
    private let client: IPCClient
    private let bus: EventBus
    private let relay: RelayStore

    var phase: LoginPhase = .idle
    /// The authorization URL from `auth:login-started`, the "didn't open?"
    /// fallback; set with `.browser`, cleared when the call comes back.
    var authURL: String?
    /// A cancel request is out (its button disables); cleared when the
    /// blocking call comes back, or when the cancel itself failed.
    var cancelling = false
    var error: String?
    var deviceLimit: DeviceLimitDetail?

    var inFlight: Bool { phase != .idle }

    init(client: IPCClient, bus: EventBus, relay: RelayStore) {
        self.client = client
        self.bus = bus
        self.relay = relay
    }

    func start() {
        // Only an attempt this client is awaiting moves to the browser step.
        // On a decode miss the card stays starting until the call ends.
        bus.subscribe(.authLoginStarted) { [weak self] data in
            guard let self, phase == .starting else { return }
            if let started = decode(LoginStartedInfo.self, data) {
                authURL = started.auth_url
                phase = .browser
            }
        }
    }

    /// The blocking sign-in: held open by the daemon for the browser callback
    /// (`ContractPolicy.loginDeadline`). Exactly one outcome ends it: signed
    /// in (the relay status re-read flips the gate), the device cap, a cancel
    /// (nothing changed), or a failure mapped to copy. Whatever the outcome
    /// the card returns to idle.
    func login() async {
        guard !inFlight else { return }
        phase = .starting
        error = nil
        deviceLimit = nil
        defer { phase = .idle }
        do {
            let result = try await client.login()
            leaveBrowserStep()
            if let limit = result.device_limit {
                deviceLimit = limit
            } else if result.cancelled == true {
                // The daemon did cancel: a cancel whose own reply was lost
                // must not leave its message on the idle card.
                error = nil
            } else {
                await relay.refresh()
            }
        } catch {
            leaveBrowserStep()
            Log.warn("login: \(error)")
            self.error = LoginCopy.failure(error)
        }
    }

    /// The attempt is over the moment the call returns: the browser step
    /// (the link, a live Cancel) must not outlive it across the relay
    /// re-read, so the card shows the in-flight button for that round-trip.
    private func leaveBrowserStep() {
        phase = .starting
        authURL = nil
        cancelling = false
    }

    /// Ends the browser step: the daemon closes its loopback listener and the
    /// blocking call comes back `cancelled`, which returns the card to idle
    /// (this request's own reply does not).
    func cancel() async {
        guard phase == .browser, !cancelling else { return }
        cancelling = true
        do {
            try await client.cancelLogin()
        } catch {
            Log.warn("login cancel: \(error)")
            cancelling = false
            self.error = LoginCopy.cancelFailed(String(describing: error))
        }
    }

    /// "Manage devices" (the device-limit branch): opens
    /// the dashboard's Devices page; a refused open (a URL that is not a web
    /// address, no browser) is shown on the card like a failed cancel.
    func manageDevices() async {
        do {
            try await client.openWebDashboard(.devices)
        } catch {
            Log.warn("manage devices: \(error)")
            self.error = LoginCopy.dashboardFailed(String(describing: error))
        }
    }
}
