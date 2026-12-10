import SwiftUI
import SyncdenKit

/// The Settings page: General (appearance and start at login), the ignore
/// patterns of every folder, the connection, and About with troubleshooting.
/// The gear and ⌘, open it.
struct SettingsView: View {
    var body: some View {
        SectionHeader(icon: Page.settings.icon, title: Page.settings.title,
                      subtitle: "\(ContractCopy.shellSettingsSubtitle) · ⌘,")
        ColumnsLayout(minColumnWidth: ContractLayout.optionsColumnMinWidth, spacing: Metrics.stackSpacing) {
            GeneralSettingsCard()
            IgnoreSettingsCard()
            ConnectionSettingsCard()
            AboutSettingsCard()
        }
    }
}

/// Appearance and Start at login.
private struct GeneralSettingsCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    /// Launch at login, a switch over `GET`/`PATCH /api/autostart`; the daemon
    /// owns the preference. `nil` is unknown (no read has landed, or it failed)
    /// and renders the switch disabled.
    @State private var autostart: Bool?
    @State private var autostartBusy = false
    @State private var autostartError: String?
    /// Whether a read has completed since the page opened: the "couldn't
    /// read" copy is earned by a read that failed, never shown ahead of the
    /// first.
    @State private var autostartRead = false

    var body: some View {
        CardSection {
            SectionHeader(icon: .settings, title: ContractCopy.settingsGeneralTitle)
            HStack(spacing: 16) {
                Text(ContractCopy.settingsAppearance)
                    .font(.system(size: Metrics.fontBody))
                    .foregroundStyle(tokens.textPrimary)
                Spacer(minLength: 0)
                themePicker
            }
            TokenDivider()
            autostartRow
            Text(ContractCopy.settingsBackgroundNote)
                .font(.system(size: Metrics.fontCaption))
                .foregroundStyle(tokens.textFaint)
                .fixedSize(horizontal: false, vertical: true)
        }
        // The page only shows while the daemon is ready, so every visit reads.
        .task { await readAutostart() }
    }

    // MARK: Appearance

    private var themePicker: some View {
        HStack(spacing: 2) {
            ForEach(Theme.allCases) { segment($0) }
        }
        .padding(2)
        .background(tokens.bgPrimary)
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(tokens.surfaceBorder, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(ContractCopy.settingsAppearance)
    }

    private func segment(_ theme: Theme) -> some View {
        let selected = model.theme.current == theme
        return Button {
            model.theme.set(theme)
        } label: {
            Text(theme.displayName)
                .font(.system(size: Metrics.fontLabel, weight: selected ? .medium : .regular))
                .foregroundStyle(selected ? tokens.textPrimary : tokens.textMuted)
                .padding(.horizontal, 10).padding(.vertical, 3)
                .background(selected ? tokens.bgElevated : .clear)
                .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    // MARK: Launch at login

    private var autostartRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle(isOn: Binding(get: { autostart ?? false }, set: { write($0) })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(ContractCopy.settingsAutostart)
                        .font(.system(size: Metrics.fontBody))
                        .foregroundStyle(tokens.textPrimary)
                    Text(autostartHint)
                        .font(.system(size: Metrics.fontCaption))
                        .foregroundStyle(tokens.textMuted)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .toggleStyle(.switch)
            .disabled(autostart == nil || autostartBusy)
            if let error = autostartError {
                InlineError(message: error)
            }
        }
    }

    /// The plain description, or why the switch is unknown once a read has
    /// failed (while the first read is still out it stays the description).
    private var autostartHint: String {
        autostart == nil && autostartRead ? ContractCopy.settingsAutostartUnreadable : ContractCopy.settingsAutostartHint
    }

    /// A read the page's teardown cancelled writes nothing.
    private func readAutostart() async {
        let value = await model.client.getAutostart()
        guard !Task.isCancelled else { return }
        autostart = value
        autostartRead = true
    }

    /// One write at a time: the switch flips at once and the daemon is told.
    /// On a failure the stored value may still have changed, so it is re-read
    /// rather than reverted, and the error shows under the row.
    private func write(_ enabled: Bool) {
        guard !autostartBusy, autostart != nil else { return }
        autostart = enabled
        autostartBusy = true
        autostartError = nil
        Task {
            do {
                try await model.client.setAutostart(enabled)
            } catch {
                Log.error("settings: set autostart: \(error)")
                autostartError = MutationCopy.failed(MutationCopy.autostart, IPCError.userDetail(of: error))
                await readAutostart()
            }
            autostartBusy = false
        }
    }
}

/// The patterns every folder ignores, on every device of the account, saved
/// whole. A save is not optimistic: the list re-renders from the daemon's
/// config, and a failure shows under the editor. Leaving the page drops the
/// draft and its message together.
private struct IgnoreSettingsCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        CardSection {
            PatternEditor(
                rules: PatternRules(ignore: model.config.globalIgnore),
                busy: model.config.isBusy(.globalPatterns),
                onSave: { rules in await model.config.saveGlobalPatterns(rules.ignore) }
            ) { _ in
                SectionHeader(icon: .forbid, title: ContractCopy.settingsIgnoreTitle,
                              subtitle: ContractCopy.settingsIgnoreSubtitle)
            }
            if let error = model.config.mutationErrors[.globalPatterns] { InlineError(message: error) }
            Text(ContractCopy.settingsIgnoreFolderNote)
                .font(.system(size: Metrics.fontCaption))
                .foregroundStyle(tokens.textFaint)
        }
        .onDisappear { model.config.dismissMutationError(.globalPatterns) }
    }
}

/// The relay's status in a word, the reason it is offline or refused, its
/// address and this device's identity, all read-only. A value not known yet
/// leaves its row out.
private struct ConnectionSettingsCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        let status = model.relay.status
        let pill = RelayCopy.pill(status)
        let url = status?.relay_url ?? ""
        let deviceName = model.devices.thisDevice?.hostname ?? ""
        let deviceId = status?.device_id ?? ""
        let lastSync = status?.last_sync ?? ""
        CardSection {
            SectionHeader(icon: .server, title: ContractCopy.settingsConnectionTitle,
                          subtitle: ContractCopy.settingsConnectionSubtitle) {
                HStack(spacing: 5) {
                    ToneMark(tone: pill.tone)
                    Text(pill.label).font(.system(size: Metrics.fontCaption)).foregroundStyle(tokens.textMuted)
                }
            }
            ConnectionStatusBox(status: status)
            // The relay is pinned; only the `SYNCDEN_RELAY_URL` override re-points it.
            if !url.isEmpty {
                KeyValueRow(ContractCopy.settingsServer, value: url, selectable: true)
                Text(ContractCopy.settingsServerNote)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textFaint)
            }
            // The rule parts the relay from this device, so it needs both.
            if !url.isEmpty, !(deviceName.isEmpty && deviceId.isEmpty && lastSync.isEmpty) {
                TokenDivider()
            }
            if !deviceName.isEmpty {
                KeyValueRow(ContractCopy.settingsDeviceName, value: deviceName, selectable: true)
            }
            if !deviceId.isEmpty {
                KeyValueRow(ContractCopy.settingsDeviceId, value: deviceId, mono: true, selectable: true)
            }
            if !lastSync.isEmpty {
                KeyValueRow(ContractCopy.settingsLastSync, value: formatDateTime(lastSync))
            }
        }
    }
}

/// The connection card's box: a calm informational box while `offline`, a red
/// one for a terminal `error` (the headline, the daemon's message when it adds
/// to it, and the detail faint), nothing otherwise.
private struct ConnectionStatusBox: View {
    @Environment(\.tokens) private var tokens
    let status: RelayStatusInfo?

    var body: some View {
        switch status?.status {
        case "offline":
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 6) {
                    Icon(name: .info, size: 13).foregroundStyle(tokens.statusWarning)
                    Text(RelayCopy.offlineBody(status?.offline_reason))
                        .font(.system(size: Metrics.fontLabel)).foregroundStyle(tokens.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let since = RelayCopy.offlineSince(status?.offline_since) {
                    Text(fillCopy(ContractCopy.settingsOfflineSince, ["time": since]))
                        .font(.system(size: Metrics.fontCaption)).foregroundStyle(tokens.textMuted)
                        .padding(.leading, 19)
                }
            }
            .padding(8).frame(maxWidth: .infinity, alignment: .leading)
            .background(tokens.statusWarningBg).clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
        case "error":
            let message = status?.error?.message ?? ""
            let detail = status?.error?.detail ?? ""
            let headline = RelayCopy.errorHeadline(status?.error?.code)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 6) {
                    Icon(name: .alert, size: 13).foregroundStyle(tokens.statusError)
                    Text(headline)
                        .font(.system(size: Metrics.fontLabel, weight: .medium)).foregroundStyle(tokens.statusError)
                        .fixedSize(horizontal: false, vertical: true)
                }
                // The daemon's message only when it adds to the headline
                // (the "3/3" count, say).
                if !message.isEmpty, message != headline {
                    Text(message).font(.system(size: Metrics.fontCaption)).foregroundStyle(tokens.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.leading, 19)
                }
                if !detail.isEmpty {
                    Text(detail)
                        .font(.system(size: 10, design: .monospaced))
                        .foregroundStyle(tokens.textFaint)
                        .lineLimit(1).truncationMode(.middle)
                        .padding(.leading, 19)
                        .help(detail)
                }
            }
            .padding(8).frame(maxWidth: .infinity, alignment: .leading)
            .background(tokens.statusErrorBg).clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
        default:
            EmptyView()
        }
    }
}

/// The app's version, selectable for a bug report, with a badge and the
/// install command when a newer one is out (Home's foot line links here);
/// then the logs and the configuration file, each opened by the system. A
/// refused open is logged, not shown.
private struct AboutSettingsCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        CardSection {
            SectionHeader(icon: .info, title: ContractCopy.settingsAboutTitle)
            if !model.version.version.isEmpty {
                versionRow
            }
            if let info = model.update.info, info.available {
                VStack(alignment: .leading, spacing: 6) {
                    Text(fillCopy(ContractCopy.homeUpdateInstall, ["version": info.version]))
                        .font(.system(size: Metrics.fontCaption))
                        .foregroundStyle(tokens.textMuted)
                    InstallCommand()
                }
            }
            TokenDivider()
            toolRow(title: ContractCopy.settingsLogs, detail: ContractCopy.settingsLogsDetail,
                    button: ContractCopy.settingsShowLogs, icon: .configFile) {
                Native.revealLogs()
            }
            toolRow(title: ContractCopy.settingsConfigFile, detail: ContractCopy.settingsConfigFileDetail,
                    button: ContractCopy.settingsEditConfig, icon: .configFile) {
                Task {
                    do { try await Native.openFile(Paths.syncFolders().path) }
                    catch { Log.warn("open config file: \(error)") }
                }
            }
        }
    }

    private var versionRow: some View {
        HStack(spacing: 8) {
            Text(ContractCopy.settingsVersion)
                .font(.system(size: Metrics.fontLabel))
                .foregroundStyle(tokens.textMuted)
            Spacer(minLength: 0)
            Text("v\(model.version.version)")
                .font(.system(size: Metrics.fontLabel, design: .monospaced))
                .foregroundStyle(tokens.textSecondary)
                .textSelection(.enabled)
            if let info = model.update.info, info.available {
                Badge(text: fillCopy(ContractCopy.settingsUpdateAvailable, ["version": info.version]))
            }
        }
    }

    private func toolRow(title: String, detail: String, button: String, icon: IconName,
                         action: @escaping () -> Void) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: Metrics.fontBody)).foregroundStyle(tokens.textPrimary)
                Text(detail).font(.system(size: Metrics.fontCaption, design: .monospaced)).foregroundStyle(tokens.textMuted)
            }
            Spacer(minLength: 0)
            Button(action: action) { IconLabel(button, icon: icon) }
                .buttonStyle(SecondaryButtonStyle())
                .fixedSize()
        }
    }
}
