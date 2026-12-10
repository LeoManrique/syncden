import SwiftUI
import SyncdenKit

/// A folder's options, pushed from its page: its name, its id and
/// location, the way to its own rules, the devices it syncs with, and
/// stopping it on this device, which asks first.
struct FolderOptionsPage: View {
    @Environment(AppModel.self) private var model
    let id: String

    var body: some View {
        if let folder = model.config.folders.first(where: { $0.id == id }) {
            List {
                NameSection(folder: folder)
                Section {
                    LabeledContent(ContractCopy.addFolderIdLabel) {
                        Text(folder.id).font(.body.monospaced()).textSelection(.enabled)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(ContractCopy.folderPageLocationLabel)
                        Text(folder.path).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
                    }
                }
                Section {
                    let row = FolderCopy.rulesRow(folder.rules)
                    NavigationLink(value: Route.folderRules(id)) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.title).lineLimit(1).truncationMode(.tail)
                            Text(row.detail).font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                }
                SyncedWithSection(id: id)
                RemoveSection(id: id)
            }
            .navigationTitle(ContractCopy.folderPageTabOptions)
            .navigationBarTitleDisplayMode(.inline)
            .onAppear { model.devices.watch() }
            .onDisappear { model.devices.unwatch() }
        }
    }
}

/// The name (the core's description; the id stands in while it is
/// empty), edited in place. Save shows once the text differs and waits for
/// its request; the typed name stays until a save lands, and leaving the
/// page drops it and its failure together.
private struct NameSection: View {
    @Environment(AppModel.self) private var model
    let folder: FolderInfo
    @State private var draft: String?

    var body: some View {
        let target = MutationTarget.folderName(folder.id)
        let value = draft ?? folder.description
        let busy = model.config.isBusy(target)
        Section(ContractCopy.folderPageNameLabel) {
            HStack {
                TextField(folder.id, text: Binding(get: { value }, set: { draft = $0 }))
                    .submitLabel(.done)
                    .onSubmit(save)
                if value != folder.description {
                    Button(ContractCopy.folderPageSave, action: save)
                        .buttonStyle(.borderless)
                        .disabled(busy)
                }
            }
            if let error = model.config.mutationErrors[target] {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
        }
        .onDisappear { model.config.dismissMutationError(target) }
    }

    /// The keyboard's Done bypasses the button, so its guards are repeated.
    private func save() {
        let value = draft ?? folder.description
        guard value != folder.description, !model.config.isBusy(.folderName(folder.id)) else { return }
        Task {
            if await model.config.updateFolder(id: folder.id, description: value), draft == value { draft = nil }
        }
    }
}

/// This device, then the other devices that have the folder, online first
/// then by name. Until the devices are read it says so rather than guess.
private struct SyncedWithSection: View {
    @Environment(AppModel.self) private var model
    let id: String

    var body: some View {
        let this = model.devices.thisDevice
        let others = model.devices.others(having: id)
        Section {
            if let this {
                ForEach([this] + others, id: \.device_id) { DeviceRow(device: $0, showsFolders: false) }
            } else {
                Text(ContractCopy.devicesUnknown).foregroundStyle(.secondary)
            }
        } header: {
            Text(ContractCopy.folderPageDevicesTitle)
        } footer: {
            if let subtitle = FolderCopy.devicesSubtitle(otherDevices: this == nil ? nil : others.count) {
                Text(subtitle)
            }
        }
    }
}

/// Stops syncing the folder on this device, after a confirmation. The files
/// stay; once the folder is gone its pages close. The note says what is
/// left by how many other devices have it.
private struct RemoveSection: View {
    @Environment(AppModel.self) private var model
    let id: String
    @State private var confirming = false

    var body: some View {
        let target = MutationTarget.folderRemoval(id)
        let note = FolderCopy.removeNote(otherDevices: model.devices.known ? model.devices.others(having: id).count : nil)
        Section {
            Text(note).font(.footnote).foregroundStyle(.secondary)
            Button(model.config.isBusy(target) ? PhoneCopy.removing : ContractCopy.folderPageRemove, role: .destructive) {
                confirming = true
            }
            .disabled(model.folders.busy)
            if let error = model.config.mutationErrors[target] {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
        } header: {
            Text(ContractCopy.folderPageRemoveTitle)
        }
        .confirmationDialog(ContractCopy.folderPageRemoveTitle, isPresented: $confirming, titleVisibility: .visible) {
            // Removed, the folder's pages leave the stack.
            Button(ContractCopy.folderPageConfirm, role: .destructive) {
                Task { await model.folders.remove(id: id) }
            }
            Button(ContractCopy.folderPageCancel, role: .cancel) {
                model.config.dismissMutationError(target)
            }
        } message: {
            Text(note)
        }
    }
}
