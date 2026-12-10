import SwiftUI
import SyncdenKit
import UIKit

/// Settings, pushed from Account or from the card's Connection details:
/// whether iOS lets the app sync in the background, the patterns every
/// folder ignores, the connection, and the version.
struct SettingsPage: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        List {
            BackgroundSyncSection()
            Section {
                NavigationLink(value: Route.globalRules) {
                    Text("\(ContractCopy.settingsIgnoreTitle) (\(model.config.globalIgnore.count))")
                }
            }
            ConnectionSection()
            AboutSection()
        }
        .navigationTitle(ContractCopy.shellPageSettings)
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// Background App Refresh as iOS reports it for the app, with the way to
/// the app's own page in the Settings app when it is off, and Low Power
/// Mode, which holds background runs back. Both are read again whenever
/// the app comes back to the front, and when iOS says they changed.
private struct BackgroundSyncSection: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var scenePhase
    @State private var refresh = UIApplication.shared.backgroundRefreshStatus
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled

    var body: some View {
        Section(PhoneCopy.backgroundSync) {
            LabeledContent(PhoneCopy.backgroundRefresh, value: refresh == .available ? PhoneCopy.on : PhoneCopy.off)
            Text(note).font(.footnote).foregroundStyle(.secondary)
            if refresh == .denied, let url = URL(string: UIApplication.openSettingsURLString) {
                Button(PhoneCopy.openSettings) { openURL(url) }
            }
            if lowPower {
                Text(PhoneCopy.lowPowerNote).font(.footnote).foregroundStyle(.orange)
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { read() }
        }
        .task {
            for await _ in NotificationCenter.default.notifications(
                named: UIApplication.backgroundRefreshStatusDidChangeNotification
            ) { read() }
        }
        .task {
            for await _ in NotificationCenter.default.notifications(named: .NSProcessInfoPowerStateDidChange) {
                read()
            }
        }
    }

    /// What the state means for sync. A restriction is the device's own
    /// (Screen Time or a management profile), so it is only named.
    private var note: String {
        switch refresh {
        case .available: PhoneCopy.refreshOnNote
        case .denied: PhoneCopy.refreshOffNote
        case .restricted: PhoneCopy.refreshRestrictedNote
        @unknown default: PhoneCopy.refreshOffNote
        }
    }

    private func read() {
        refresh = UIApplication.shared.backgroundRefreshStatus
        lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    }
}

/// The relay's status in a word, why it is offline or refused, its address
/// and this device's identity, all read-only. A value not known yet leaves
/// its row out.
private struct ConnectionSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let status = model.relay.status
        let pill = RelayCopy.pill(status)
        let url = status?.relay_url ?? ""
        let deviceName = model.devices.thisDevice.map(model.devices.name) ?? ""
        let deviceId = status?.device_id ?? ""
        let lastSync = status?.last_sync ?? ""
        Section(ContractCopy.settingsConnectionTitle) {
            if status == nil {
                Text(PhoneCopy.connectionUnread).foregroundStyle(.secondary)
            } else {
                LabeledContent(ContractCopy.settingsConnectionTitle) {
                    Label(pill.label, systemImage: "circle.fill")
                        .labelStyle(ToneLabelStyle(tone: pill.tone))
                }
                ConnectionBox(status: status)
            }
            if !url.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    LabeledContent(ContractCopy.settingsServer) {
                        Text(url).textSelection(.enabled)
                    }
                    Text(ContractCopy.settingsServerNote).font(.footnote).foregroundStyle(.secondary)
                }
            }
            if !deviceName.isEmpty {
                LabeledContent(ContractCopy.settingsDeviceName, value: deviceName)
            }
            if !deviceId.isEmpty {
                LabeledContent(ContractCopy.settingsDeviceId) {
                    Text(deviceId).font(.footnote.monospaced()).textSelection(.enabled)
                }
            }
            if !lastSync.isEmpty {
                LabeledContent(ContractCopy.settingsLastSync, value: formatDateTime(lastSync))
            }
        }
    }
}

/// The connection's box: why it is offline (a supported mode, never red),
/// or the relay's refusal, its own words when they add to the headline and
/// its detail; nothing otherwise.
private struct ConnectionBox: View {
    let status: RelayStatusInfo?

    var body: some View {
        switch status?.status {
        case "offline":
            VStack(alignment: .leading, spacing: 4) {
                Text(RelayCopy.offlineBody(status?.offline_reason)).font(.footnote)
                if let since = RelayCopy.offlineSince(status?.offline_since) {
                    Text(fillCopy(ContractCopy.settingsOfflineSince, ["time": since]))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .listRowBackground(Color.orange.opacity(0.12))
        case "error":
            let headline = RelayCopy.errorHeadline(status?.error?.code)
            let message = status?.error?.message ?? ""
            let detail = status?.error?.detail ?? ""
            VStack(alignment: .leading, spacing: 4) {
                Text(headline).font(.footnote.weight(.medium)).foregroundStyle(.red)
                // The relay's message only when it adds to the headline
                // (the "3/3" count, say).
                if !message.isEmpty, message != headline {
                    Text(message).font(.footnote)
                }
                if !detail.isEmpty {
                    Text(detail).font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }
            .listRowBackground(Color.red.opacity(0.10))
        default:
            EmptyView()
        }
    }
}

/// A word with its tone's dot before it.
private struct ToneLabelStyle: LabelStyle {
    let tone: StatusTone

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 6) {
            configuration.icon.font(.system(size: 8)).foregroundStyle(tone.color)
            configuration.title.foregroundStyle(.secondary)
        }
    }
}

/// The version, which is the core's too: the core is part of the app.
private struct AboutSection: View {
    @Environment(AppModel.self) private var model
    @State private var version: String?

    var body: some View {
        Section(PhoneCopy.about) {
            if let version {
                LabeledContent(ContractCopy.settingsVersion) {
                    Text("v\(version)").textSelection(.enabled)
                }
            }
        }
        .task {
            do {
                version = try await model.client.pingVersion(timeout: ContractPolicy.requestTimeout)
            } catch {
                Log.warn("version read: \(error)")
            }
        }
    }
}
