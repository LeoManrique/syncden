import SwiftUI
import SyncdenKit

/// A folder page's Options tab: the folder's name with its fixed ID and
/// location, the devices that sync it, which of its files sync, and removing
/// it from this device. Each card shows its own failure.
struct FolderOptions: View {
    let folder: FolderInfo

    var body: some View {
        ColumnsLayout(minColumnWidth: ContractLayout.optionsColumnMinWidth, spacing: Metrics.stackSpacing) {
            NameCard(folder: folder)
            RulesCard(folder: folder)
            DevicesCard(folderId: folder.id)
            RemoveCard(folder: folder)
        }
    }
}

/// The editable name (the daemon's description: the page shows the ID while
/// it is empty), and the ID and location, which can't change. Save waits
/// while the name is unchanged or its save is out; Return saves too. The
/// typed name stays until a save lands; leaving the tab drops it and its
/// message together.
private struct NameCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo
    @State private var draft: String?

    var body: some View {
        let value = draft ?? folder.description
        let busy = model.config.isBusy(.folderName(folder.id))
        CardSection {
            FormField(label: ContractCopy.folderPageNameLabel) {
                HStack(spacing: 8) {
                    TextField(folder.id, text: Binding(get: { value }, set: { draft = $0 }))
                        .tokenFieldStyle(tokens)
                        .onSubmit(save)
                    Button(ContractCopy.folderPageSave, action: save)
                        .buttonStyle(SecondaryButtonStyle())
                        .disabled(busy || value == folder.description)
                }
            }
            if let error = model.config.mutationErrors[.folderName(folder.id)] { InlineError(message: error) }
            FormField(label: ContractCopy.addFolderIdLabel) { ReadOnlyField(value: folder.id, mono: true) }
            FormField(label: ContractCopy.folderPageLocationLabel) {
                ReadOnlyField(value: folder.path)
            }
        }
        .onDisappear { model.config.dismissMutationError(.folderName(folder.id)) }
    }

    /// Return bypasses the disabled button, so its guards are repeated.
    private func save() {
        let value = draft ?? folder.description
        guard value != folder.description, !model.config.isBusy(.folderName(folder.id)) else { return }
        Task {
            if await model.config.updateFolder(id: folder.id, description: value), draft == value { draft = nil }
        }
    }
}

/// The devices that sync the folder, this one first, from the account's
/// device list. Until the list is known it says so rather than guess.
private struct DevicesCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folderId: String

    var body: some View {
        let thisDevice = model.devices.thisDevice
        let others = model.devices.others(having: folderId)
        ListCard(
            icon: .device, title: ContractCopy.folderPageDevicesTitle,
            subtitle: FolderCopy.devicesSubtitle(otherDevices: thisDevice == nil ? nil : others.count)
        ) {
            if let thisDevice {
                DividedRows(items: [thisDevice] + others, id: \.device_id) { DeviceRow(device: $0) }
            } else {
                Text(ContractCopy.devicesUnknown)
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.textFaint)
                    .padding(.horizontal, 16).padding(.vertical, 12)
            }
        }
    }
}

/// The folder's own rules, saved whole: Sync everything except its skip
/// list, or Sync only what its include list matches, minus the skip list.
/// The header follows the choice on screen. Under them, the way to the skip
/// list every folder shares.
private struct RulesCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo

    var body: some View {
        let target = MutationTarget.folderRules(folder.id)
        CardSection {
            PatternEditor(
                rules: folder.rules,
                choosesMode: true,
                busy: model.config.isBusy(target),
                onSave: { rules in await model.config.saveFolderRules(folderId: folder.id, rules) }
            ) { mode in
                switch mode {
                case .except:
                    SectionHeader(icon: .forbid, title: ContractCopy.folderPageIgnoreTitle,
                                  subtitle: ContractCopy.folderPageIgnoreSubtitle)
                case .only:
                    SectionHeader(icon: .sync, title: ContractCopy.folderPageOnlyTitle,
                                  subtitle: ContractCopy.folderPageOnlySubtitle)
                }
            }
            if let error = model.config.mutationErrors[target] { InlineError(message: error) }
            HStack(spacing: 4) {
                Text(globalPatterns)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                LinkButton(ContractCopy.folderPageEdit) { model.nav.go(.settings) }
            }
        }
        // Leaving the tab drops the editor's drafts, so its message goes too.
        .onDisappear { model.config.dismissMutationError(target) }
    }

    private var globalPatterns: String { FolderCopy.globalPatternsNote(model.config.globalIgnore.count) }
}

/// Stops syncing the folder on this device, after a confirm. The files stay;
/// once the folder is gone its page closes. The confirm stays up while its
/// request is out and while a refusal's message shows, so Cancel is always
/// there to take the message with it.
private struct RemoveCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo
    @State private var confirming = false

    var body: some View {
        let target = MutationTarget.folderRemoval(folder.id)
        let busy = model.config.isBusy(target)
        let error = model.config.mutationErrors[target]
        CardSection {
            Text(ContractCopy.folderPageRemoveTitle)
                .font(.system(size: Metrics.fontBody, weight: .medium))
                .foregroundStyle(tokens.textPrimary)
            Text(note)
                .font(.system(size: Metrics.fontLabel))
                .foregroundStyle(tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if confirming || busy || error != nil {
                HStack(spacing: 8) {
                    Button(ContractCopy.folderPageConfirm) {
                        Task { await model.config.removeFolder(id: folder.id) }
                    }
                    .buttonStyle(DangerButtonStyle())
                    .disabled(busy)
                    Button(ContractCopy.folderPageCancel) {
                        confirming = false
                        model.config.dismissMutationError(target)
                    }
                    .buttonStyle(GhostButtonStyle())
                    .disabled(busy)
                }
            } else {
                Button { confirming = true } label: {
                    IconLabel(ContractCopy.folderPageRemove, icon: .trash)
                }
                .buttonStyle(DangerButtonStyle())
            }
            if let error { InlineError(message: error) }
        }
    }

    private var note: String {
        FolderCopy.removeNote(otherDevices: model.devices.known ? model.devices.others(having: folder.id).count : nil)
    }
}
