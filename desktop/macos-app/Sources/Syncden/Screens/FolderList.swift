import SwiftUI
import SyncdenKit

// MARK: - Folders

/// Home's Folders container: the header with Pause all and
/// Add folder, one row per folder in config order, then a row for each
/// folder only other devices sync, with "Add here". While the status card
/// shows an issue that touches some folders, the others fade.
struct FolderList: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        let damaged = model.config.damage != nil
        let folders = model.config.folders
        // Read once per render: the issues are derived from every queue row.
        let issueIds = model.focusedIssue?.folderIds
        VStack(spacing: 0) {
            header(damaged: damaged, empty: folders.isEmpty)
            divider
            if damaged {
                note(ContractCopy.foldersHidden)
            } else {
                if folders.isEmpty {
                    note(ContractCopy.foldersEmpty)
                } else {
                    ForEach(Array(folders.enumerated()), id: \.element.id) { index, folder in
                        if index > 0 { divider }
                        FolderRow(folder: folder, faded: issueIds.map { !$0.contains(folder.id) } ?? false)
                    }
                }
                ForEach(model.devices.remoteOnlyFolders(local: Set(folders.map(\.id)))) { remote in
                    divider
                    RemoteFolderRow(remote: remote)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(tokens)
        // The poll that keeps "Also on …" and "Add here" current runs while
        // the list shows.
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }

    private var divider: some View {
        Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
    }

    /// A damaged configuration refuses every change, so no control shows
    /// until it is repaired. Add folder is the primary button while the list
    /// is empty, since it is the one thing to do.
    private func header(damaged: Bool, empty: Bool) -> some View {
        HStack(spacing: 8) {
            Icon(name: .folder, size: 13).foregroundStyle(tokens.textMuted)
            Text(ContractCopy.foldersTitle)
                .font(.system(size: Metrics.fontBody, weight: .semibold))
                .foregroundStyle(tokens.textPrimary)
            Spacer(minLength: 8)
            if !damaged {
                if !empty { pauseAll }
                addFolder(prominent: empty)
            }
        }
        .padding(.leading, 16).padding(.trailing, 12).padding(.vertical, 10)
    }

    /// Pauses every running folder, or resumes them all once every one is
    /// paused. Each folder's request fails on its own, under its row.
    @ViewBuilder
    private var pauseAll: some View {
        let folders = model.config.folders.map(\.id)
        let paused = folders.filter { model.watchStatus.watch(for: $0)?.status == "paused" }
        let busy = folders.contains { model.config.isBusy(.folder($0)) }
        if paused.count == folders.count {
            Button { Task { await model.config.setPaused(paused, false) } } label: {
                label(ContractCopy.foldersResumeAll, icon: .play)
            }
            .buttonStyle(GhostButtonStyle())
            .disabled(busy)
        } else {
            let running = folders.filter { !paused.contains($0) }
            Button { Task { await model.config.setPaused(running, true) } } label: {
                label(ContractCopy.foldersPauseAll, icon: .pause)
            }
            .buttonStyle(GhostButtonStyle())
            .disabled(busy)
        }
    }

    @ViewBuilder
    private func addFolder(prominent: Bool) -> some View {
        let button = Button { model.nav.present(.addFolder(joining: nil)) } label: {
            label(ContractCopy.foldersAddFolder, icon: .plus)
        }
        if prominent {
            button.buttonStyle(PrimaryButtonStyle())
        } else {
            button.buttonStyle(SecondaryButtonStyle())
        }
    }

    private func label(_ title: String, icon: IconName) -> some View {
        HStack(spacing: 6) {
            Icon(name: icon, size: 11)
            Text(title)
        }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: Metrics.fontLabel))
            .foregroundStyle(tokens.textMuted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
    }
}

// MARK: - Folder row

/// One folder as a full-width row: a folder tile, three lines (name; where it
/// lives; files, size, last change and the other devices that have it), then
/// the state, Pause or Resume, and a chevron that turns into the "…" menu under
/// the pointer. A click anywhere else opens the folder's page.
private struct FolderRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo
    let faded: Bool
    @State private var hovered = false

    var body: some View {
        let mark = model.folderMark(folder.id)
        let error = model.config.mutationErrors[.folder(folder.id)]
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 12) {
                FolderTile()
                VStack(alignment: .leading, spacing: 0) {
                    Text(folder.name)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(mark.dimsName ? tokens.textSecondary : tokens.textPrimary)
                        .lineLimit(1).truncationMode(.middle)
                        .help(folder.name)
                    Text(folder.path)
                        .font(.system(size: Metrics.fontCaption))
                        .foregroundStyle(tokens.textFaint)
                        .lineLimit(1).truncationMode(.middle)
                        .help(folder.path)
                        .padding(.top, 5)
                    FolderFactsLine(folderId: folder.id)
                        .padding(.top, 3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                FolderStateLabel(mark: mark)
                    .padding(.leading, 8)
                controls
            }
            if let error { InlineError(message: error).padding(.leading, 46) }
        }
        .padding(.leading, 16).padding(.trailing, 12).padding(.vertical, 12)
        .background(hovered ? tokens.surfaceHover : .clear)
        .opacity(faded ? 0.4 : 1)
        .contentShape(Rectangle())
        .onHover { hovered = $0 }
        .onTapGesture { model.nav.openFolder(folder.id) }
        .contextMenu { FolderActions(folder: folder, includesPause: true) }
    }

    private var paused: Bool { model.watchStatus.watch(for: folder.id)?.status == "paused" }

    /// Pause / Resume, then the chevron, which the "…" replaces under the
    /// pointer: the highlight already says the row opens.
    private var controls: some View {
        HStack(spacing: 4) {
            PauseButton(folder: folder, paused: paused)
            ZStack {
                if hovered {
                    Menu {
                        FolderActions(folder: folder, includesPause: false)
                    } label: {
                        Icon(name: .more, size: 13)
                    }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .tint(tokens.textSecondary)
                    .foregroundStyle(tokens.textSecondary)
                    .help(fillCopy(ContractCopy.foldersMoreHelp, ["name": folder.name]))
                } else {
                    Icon(name: .chevronRight, size: 10).foregroundStyle(tokens.textFaint)
                }
            }
            .frame(width: 24, height: 24)
        }
        .padding(.leading, 10)
    }
}

/// The row's Pause / Resume: Resume in the accent, since it is the way out.
/// Off while a request on the folder is out.
private struct PauseButton: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo
    let paused: Bool

    var body: some View {
        Button {
            Task { await model.config.setPaused([folder.id], !paused) }
        } label: {
            Icon(name: paused ? .play : .pause, size: 12)
                .foregroundStyle(paused ? tokens.accentPrimary : tokens.textSecondary)
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(model.config.isBusy(.folder(folder.id)))
        .help(fillCopy(paused ? ContractCopy.foldersResumeHelp : ContractCopy.foldersPauseHelp, ["name": folder.name]))
    }
}

/// The folder's own actions, for the row's "…" and its context menu. The
/// context menu repeats Pause; the "…" sits beside the Pause button.
private struct FolderActions: View {
    @Environment(AppModel.self) private var model
    let folder: FolderInfo
    let includesPause: Bool

    var body: some View {
        if includesPause {
            let paused = model.watchStatus.watch(for: folder.id)?.status == "paused"
            Button(paused ? ContractCopy.homeResume : ContractCopy.foldersPause) {
                Task { await model.config.setPaused([folder.id], !paused) }
            }
            .disabled(model.config.isBusy(.folder(folder.id)))
        }
        Button(ContractCopy.foldersOpenInFinder) { openInFinder(folder) }
        Button(ContractCopy.folderPageTabChanges) { model.nav.openFolder(folder.id, tab: .changes) }
        Button(ContractCopy.folderPageOptions) { model.nav.openFolder(folder.id, tab: .options) }
    }
}

/// The row's left anchor: a neutral folder glyph on a quiet tile, dashed for
/// a folder this device does not have. Not coloured, so the state words stay
/// the only colour on a row.
private struct FolderTile: View {
    @Environment(\.tokens) private var tokens
    var dashed = false

    var body: some View {
        ZStack {
            let shape = RoundedRectangle(cornerRadius: Metrics.radiusControl + 2, style: .continuous)
            if dashed {
                shape.strokeBorder(tokens.surfaceBorderStrong, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
            } else {
                shape.fill(tokens.surfaceHover)
            }
            Icon(name: .folder, size: 14).foregroundStyle(tokens.textMuted)
        }
        .frame(width: 34, height: 34)
    }
}

/// A folder another device syncs and this one does not: the dashed tile, its
/// id, where it is, and "Add here", which opens Add folder joining it.
private struct RemoteFolderRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let remote: RemoteFolder

    var body: some View {
        HStack(spacing: 12) {
            FolderTile(dashed: true)
            VStack(alignment: .leading, spacing: 3) {
                Text(remote.id)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(tokens.textSecondary)
                    .lineLimit(1).truncationMode(.middle)
                Text(fillCopy(ContractCopy.foldersOnlyOn, ["names": joinNames(remote.devices.map(model.devices.name))]))
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 8)
            Button(ContractCopy.foldersAddHere) { model.nav.present(.addFolder(joining: remote.id)) }
                .buttonStyle(SecondaryButtonStyle())
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
    }
}

// MARK: - Shared with the folder page

/// The state's small mark and its words.
struct FolderStateLabel: View {
    @Environment(\.tokens) private var tokens
    let mark: FolderMark

    var body: some View {
        HStack(spacing: 6) {
            Group {
                if case .syncing = mark {
                    SpinnerIcon(size: 10)
                } else {
                    Icon(name: mark.icon, size: 10, weight: .semibold)
                }
            }
            .foregroundStyle(tokens[keyPath: mark.color])
            .frame(width: 16, height: 16)
            Text(mark.words)
                .font(.system(size: Metrics.fontLabel))
                .foregroundStyle(tokens[keyPath: mark.wordsColor])
                .lineLimit(1)
        }
        .fixedSize()
    }
}

/// "245 files · 268.6 MB · Changed 19m ago", then the other devices that
/// have the folder when any do: "Also on POCO F9 Ultra · seen 1h ago". When
/// the line is too long, the device part drops "seen …" first, then the
/// names. Blank, keeping its height, until the folder's summary lands.
struct FolderFactsLine: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folderId: String

    var body: some View {
        let now = model.tick.now
        let summary = model.summary.byFolder[folderId]
        let changed = summary?.last_changed_at.map { formatTimeAgo($0, now: now) }
        let base = [FolderCopy.sizeLine(summary), changedLine(changed)].compactMap { $0 }.joined(separator: " · ")
        let others = model.devices.others(having: folderId)
        ViewThatFits(in: .horizontal) {
            ForEach(alsoOnForms(others, now: now), id: \.self) { devices in
                line(base, tooltip: changed?.tooltip, others: others, devices: devices, now: now)
            }
            Text(base.isEmpty ? " " : base).lineLimit(1).truncationMode(.tail)
        }
        .font(.system(size: Metrics.fontCaption))
        .foregroundStyle(tokens.textMuted)
    }

    private func changedLine(_ changed: RelativeTimestamp?) -> String? {
        guard let changed, !changed.label.isEmpty else { return nil }
        return fillCopy(ContractCopy.foldersChanged, ["time": changed.label])
    }

    private func line(_ base: String, tooltip: String?, others: [AccountDevice], devices: String,
                      now: Date) -> some View {
        HStack(spacing: 6) {
            if !base.isEmpty {
                Text(base).help(tooltip ?? "")
                Text("·").foregroundStyle(tokens.textFaint)
            }
            DeviceGlyphs(devices: others)
            Text(devices).help(deviceTooltip(others, now: now))
        }
        .lineLimit(1)
        .fixedSize()
    }

    /// The device part's forms, longest first; none when no other device has
    /// the folder.
    private func alsoOnForms(_ others: [AccountDevice], now: Date) -> [String] {
        guard let first = others.first else { return [] }
        let name = model.devices.name(first)
        var forms: [String] = []
        switch others.count {
        case 1:
            let seen = formatTimeAgo(first.last_seen, now: now).label
            if !first.online, !seen.isEmpty {
                forms.append(fillCopy(ContractCopy.foldersAlsoOnSeen, ["name": name, "time": seen]))
            }
            forms.append(fillCopy(ContractCopy.foldersAlsoOn, ["name": name]))
        case 2:
            forms.append(fillCopy(ContractCopy.foldersAlsoOnTwo, ["first": name, "second": model.devices.name(others[1])]))
            forms.append(fillCopy(ContractCopy.foldersAlsoOnCount, ["count": "2"]))
        default:
            forms.append(fillCopy(ContractCopy.foldersAlsoOnMore, ["first": name, "count": "\(others.count - 1)"]))
            forms.append(fillCopy(ContractCopy.foldersAlsoOnCount, ["count": "\(others.count)"]))
        }
        return forms
    }

    /// Each device on its own line, with its system and presence.
    private func deviceTooltip(_ others: [AccountDevice], now: Date) -> String {
        others.map { device in
            let values = ["name": model.devices.name(device), "os": DeviceCopy.osName(device.os)]
            let seen = formatTimeAgo(device.last_seen, now: now).label
            if device.online || seen.isEmpty { return fillCopy(ContractCopy.foldersDeviceOnline, values) }
            return fillCopy(ContractCopy.foldersDeviceSeen, values.merging(["time": seen]) { $1 })
        }.joined(separator: "\n")
    }
}

/// Up to three device glyphs, each with a presence dot (green online, grey
/// offline).
private struct DeviceGlyphs: View {
    @Environment(\.tokens) private var tokens
    let devices: [AccountDevice]

    var body: some View {
        HStack(spacing: 5) {
            ForEach(devices.prefix(3)) { device in
                Icon(name: DeviceCopy.icon(device.os), size: 11)
                    .foregroundStyle(tokens.textMuted)
                    .overlay(alignment: .bottomTrailing) {
                        Circle()
                            .fill(device.online ? tokens.statusSuccess : tokens.textFaint)
                            .frame(width: 5, height: 5)
                            .overlay(Circle().stroke(tokens.bgSecondary, lineWidth: 1))
                            .offset(x: 2, y: 1)
                    }
            }
        }
    }
}

/// Opens the folder itself in Finder: the row's menus and the folder page's
/// header. A refused native open is logged, not shown.
func openInFinder(_ folder: FolderInfo) {
    let path = folder.path
    let id = folder.id
    Task {
        do { try await Native.openFile(path) }
        catch { Log.warn("open folder \(id): \(error)") }
    }
}
