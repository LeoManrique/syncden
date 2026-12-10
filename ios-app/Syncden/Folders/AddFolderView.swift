import SwiftUI
import SyncdenKit
import UniformTypeIdentifiers

/// Add folder: the folders the other devices sync come first, so a vault the
/// Mac already syncs is joined under its id rather than added as a new
/// folder, then a new folder. Either way the folder is picked in Files, then
/// named, given its rules and added.
struct AddFolderView: View {
    @Environment(AppModel.self) private var model
    /// What the next pick is for: a folder to join by its id, or a new one.
    @State private var picking: AddTarget?
    @State private var choosing = false
    @State private var draft: AddDraft?
    @State private var pickError: String?

    var body: some View {
        // One container, so the page's appear and disappear are its own and
        // not each child's: leaving the choices for the form leaves the page
        // on screen.
        VStack(spacing: 0) {
            if let draft {
                AddFolderForm(draft: draft) { self.draft = nil }
            } else {
                choices
            }
        }
        .navigationTitle(ContractCopy.addFolderTitle)
        .navigationBarTitleDisplayMode(.inline)
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.folder]) { result in
            picked(result)
        }
        .onAppear { model.devices.watch() }
        .onDisappear {
            model.devices.unwatch()
            // The pick is given up when the page is left, not when another
            // tab hides it.
            if let draft, !model.nav.holds(.addFolder) { model.access.discard(draft.picked) }
        }
    }

    private var choices: some View {
        let remote = model.devices.remoteOnlyFolders(local: Set(model.config.folders.map(\.id)))
        return List {
            Section {
                Text(ContractCopy.addFolderSubtitle).foregroundStyle(.secondary)
            }
            if !model.devices.known || !remote.isEmpty {
                Section(ContractCopy.addFolderOtherDevices) {
                    if !model.devices.known {
                        Text(ContractCopy.devicesUnknown).foregroundStyle(.secondary)
                    }
                    ForEach(remote) { folder in
                        Button {
                            pick(.join(folder.id))
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(folder.id)
                                Text(fillCopy(ContractCopy.addFolderOnDevices, ["names": joinNames(folder.devices.map(model.devices.name))]))
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
            Section {
                Button(PhoneCopy.newFolder) { pick(.new) }
                if let pickError {
                    Text(pickError).font(.footnote).foregroundStyle(.red)
                }
            }
        }
    }

    private func pick(_ target: AddTarget) {
        pickError = nil
        picking = target
        choosing = true
    }

    private func picked(_ result: Result<URL, any Error>) {
        guard let target = picking else { return }
        picking = nil
        do {
            let picked = try model.access.stage(result.get())
            model.config.dismissMutationError(.addForm)
            draft = AddDraft(target: target, picked: picked)
        } catch CocoaError.userCancelled {
            return
        } catch {
            pickError = PhoneCopy.couldNot(PhoneCopy.addFolder, error.localizedDescription)
        }
    }
}

/// What a pick is for.
enum AddTarget: Equatable {
    /// The folder the other devices sync under this id.
    case join(String)
    case new
}

/// A picked folder on its way to being added.
struct AddDraft {
    let target: AddTarget
    let picked: PickedFolder

    /// The id of the folder being joined; nil for a new folder.
    var joining: String? {
        if case let .join(id) = target { id } else { nil }
    }
}

/// The folder's id, name and rules, then Add. A joined folder's id is the
/// one the other devices use, and its rules start as theirs, read again on
/// every configuration change (`AddFolderRules`); a new folder's id is
/// proposed from its name.
private struct AddFolderForm: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let draft: AddDraft
    /// Back to the choices; the pick is given up.
    let cancel: () -> Void
    @State private var id = ""
    @State private var name = ""
    @State private var rules: AddFolderRules

    init(draft: AddDraft, cancel: @escaping () -> Void) {
        self.draft = draft
        self.cancel = cancel
        _rules = State(initialValue: AddFolderRules(joining: draft.joining != nil))
    }

    var body: some View {
        let joining = draft.joining != nil
        let adding = model.folders.busy
        Form {
            Section(ContractCopy.addFolderPathLabel) {
                Text(basename(draft.picked.path))
            }
            Section {
                TextField(ContractCopy.addFolderIdPlaceholder, text: $id)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .disabled(joining)
            } header: {
                Text(ContractCopy.addFolderIdLabel)
            } footer: {
                Text(joining ? ContractCopy.addFolderIdHintJoin : ContractCopy.addFolderIdHint)
            }
            Section(ContractCopy.addFolderNameLabel) {
                TextField(ContractCopy.addFolderNamePlaceholder, text: $name)
            }
            RuleFields(
                mode: Binding(get: { rules.mode }, set: { rules.draft.mode = $0 }),
                include: Binding(get: { rules.includeText }, set: { rules.draft.include = $0 }),
                ignore: Binding(get: { rules.ignoreText }, set: { rules.draft.ignore = $0 }),
                choosesMode: true,
                editable: !adding && !rules.loading
            ) {
                HStack {
                    Text(rules.label).fontWeight(.medium)
                    Spacer()
                    PatternHelpButton(mode: rules.mode)
                }
                if let note = rules.stored?.note {
                    Text(note).font(.footnote).foregroundStyle(.secondary)
                }
            } footer: {
                EmptyView()
            }
            Section {
                Button(adding ? PhoneCopy.adding : ContractCopy.addFolderSubmit) {
                    Task { await submit() }
                }
                .disabled(adding || id.trimmingCharacters(in: .whitespaces).isEmpty || !rules.complete)
                Button(ContractCopy.addFolderCancel, role: .cancel) {
                    model.access.discard(draft.picked)
                    cancel()
                }
                .disabled(adding)
                if let error = model.config.mutationErrors[.addForm] {
                    Text(error).font(.footnote).foregroundStyle(.red)
                }
            }
        }
        .navigationTitle(joining ? fillCopy(ContractCopy.addFolderTitleJoin, ["id": id]) : ContractCopy.addFolderTitle)
        // The add answers on this page.
        .navigationBarBackButtonHidden(adding)
        // Proposed once: a return from another tab keeps an edited id.
        .onAppear {
            guard id.isEmpty else { return }
            switch draft.target {
            case let .join(folderId): id = folderId
            case .new: id = slugifyFolderId(draft.picked.path)
            }
        }
        .task { await readStored() }
        .onChange(of: model.config.revision) { Task { await readStored() } }
    }

    /// Read the joined folder's stored rules (`AddFolderRules.land`).
    private func readStored() async {
        guard let joining = draft.joining else { return }
        let read = rules.startRead()
        let answer = await model.config.storedRules(of: joining)
        rules.land(answer, read: read)
    }

    private func submit() async {
        let description = name.trimmingCharacters(in: .whitespaces)
        let (sent, replace) = rules.outgoing
        guard await model.folders.add(
            id: id, picked: draft.picked, description: description, rules: sent, replace: replace
        ) else { return }
        // Added: the access is the folder's now, so the pick is not given up.
        cancel()
        dismiss()
    }
}
