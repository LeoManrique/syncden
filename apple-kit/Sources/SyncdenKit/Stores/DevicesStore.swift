import Foundation
import Observation

/// A folder other devices sync and this one does not: Home's "Add here" row
/// and a chip of the Add folder sheet.
public struct RemoteFolder: Identifiable, Equatable {
    public let id: String
    /// The devices that have it, in the list's order.
    public let devices: [AccountDevice]
}

/// Every device on the account and the folders each syncs, this device first.
/// Re-read on config, relay and resync events, and polled every
/// `devicesPollInterval` while a page that shows it is visible. A failed read
/// keeps the last list; a sign-out forgets it.
@MainActor @Observable
public final class DevicesStore {
    private let client: IPCClient
    private let bus: EventBus
    private let relay: RelayStore
    private let visibility: any AppPresence
    // Lazy: a stored-property initializer cannot capture `self`.
    @ObservationIgnored private lazy var chain = ReloadChain { [weak self] _ in
        await self?.fetch()
    }

    public private(set) var devices: [AccountDevice] = []
    public private(set) var thisDeviceId = ""

    /// The pages on screen that show the list (`watch` / `unwatch`).
    @ObservationIgnored private var watchers = 0
    @ObservationIgnored private var pollTimer: Timer?
    /// Bumped by `forget()`: a response from before it belongs to the account
    /// that was signed out and must not land.
    @ObservationIgnored private var epoch = 0

    /// How many of a device id's first characters name a device that never
    /// reported a hostname.
    private static let shortDeviceId = 7

    public init(client: IPCClient, bus: EventBus, relay: RelayStore, visibility: any AppPresence) {
        self.client = client
        self.bus = bus
        self.relay = relay
        self.visibility = visibility
    }

    public func start() {
        // A folder added or removed here changes this device's own folders; a
        // relay status change can follow another device's; a dropped stream
        // heals on resync.
        bus.subscribe(.configChanged) { [weak self] _ in self?.reload() }
        bus.subscribe(.relayStatusChanged) { [weak self] _ in self?.reload() }
        bus.subscribe(EventBus.resyncEventName) { [weak self] _ in self?.reload() }
        visibility.onChange { [weak self] in self?.reconcilePoll() }
        // Back in front: a device added or removed elsewhere meanwhile.
        visibility.onActivate { [weak self] in
            guard let self, pollTimer != nil else { return }
            reload()
        }
        relay.onSignInChange { [weak self] in
            guard let self else { return }
            if relay.authenticated { reload() } else { forget() }
            reconcilePoll()
        }
        reload()
    }

    /// A page that shows the list appeared: the poll runs while one does.
    public func watch() {
        watchers += 1
        reconcilePoll()
    }

    public func unwatch() {
        watchers = max(0, watchers - 1)
        reconcilePoll()
    }

    /// This device's row; nil until the list's relay-backed load lands.
    public var thisDevice: AccountDevice? { devices.first { $0.this_device } }

    /// Whether the list was read: it always holds this device then.
    public var known: Bool { thisDevice != nil }

    /// A device's name: its hostname, else its id's first characters.
    public func name(_ device: AccountDevice) -> String {
        if let hostname = device.hostname, !hostname.isEmpty { return hostname }
        return String(device.device_id.prefix(Self.shortDeviceId))
    }

    /// The name the Activity chip gives a `from_device` id: "This device" for
    /// this device, then the device's hostname, else the id's first
    /// characters. `full` is the tooltip text.
    public func deviceLabel(_ id: String) -> (short: String, full: String) {
        if id == thisDeviceId { return ("This device", "this device") }
        if let hostname = devices.first(where: { $0.device_id == id })?.hostname, !hostname.isEmpty {
            return (hostname, hostname)
        }
        return (String(id.prefix(Self.shortDeviceId)), id)
    }

    /// The other devices that sync `folderId`, online ones first, then by
    /// name.
    public func others(having folderId: String) -> [AccountDevice] {
        devices
            .filter { !$0.this_device && $0.folder_ids.contains(folderId) }
            .sorted { a, b in
                if a.online != b.online { return a.online }
                return name(a).localizedStandardCompare(name(b)) == .orderedAscending
            }
    }

    /// How many devices sync `folderId`, this one included; nil when the list
    /// names none (it is empty until its relay-backed load lands), so the
    /// remote delete's copy names no number it cannot vouch for.
    public func deviceCount(_ folderId: String) -> Int? {
        let count = devices.filter { $0.folder_ids.contains(folderId) }.count
        return count > 0 ? count : nil
    }

    /// The folders other devices sync and `local` does not hold, by id.
    public func remoteOnlyFolders(local: Set<String>) -> [RemoteFolder] {
        let others = devices.filter { !$0.this_device }
        let ids = Set(others.flatMap(\.folder_ids)).subtracting(local)
        return ids.sorted().map { id in
            RemoteFolder(id: id, devices: others.filter { $0.folder_ids.contains(id) })
        }
    }

    private func reconcilePoll() {
        let on = watchers > 0 && visibility.visible && relay.authenticated
        if on, pollTimer == nil {
            reload()
            pollTimer = Timer.scheduledTimer(withTimeInterval: ContractPolicy.devicesPollInterval, repeats: true) {
                [weak self] _ in
                Task { @MainActor [weak self] in self?.reload() }
            }
        } else if !on, let timer = pollTimer {
            timer.invalidate()
            pollTimer = nil
        }
    }

    /// Through the chain: overlapping triggers are one round trip plus one
    /// trailing run, and an older answer never lands over a newer one. Signed
    /// out there is no account to list.
    private func reload() {
        guard relay.authenticated else { return }
        Task { await chain.request(silent: true) }
    }

    private func fetch() async {
        let epoch = self.epoch
        do {
            let response = try await client.getAccountDevices()
            guard epoch == self.epoch else { return }
            if response.devices != devices { devices = response.devices }
            if response.this_device_id != thisDeviceId { thisDeviceId = response.this_device_id }
        } catch {
            Log.warn("devices refresh: \(error)")
        }
    }

    /// Drops the signed-out account's devices, including any read in flight.
    private func forget() {
        epoch += 1
        devices = []
        thisDeviceId = ""
    }
}
