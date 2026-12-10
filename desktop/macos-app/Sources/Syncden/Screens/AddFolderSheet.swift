import AppKit
import SwiftUI
import SyncdenKit

/// Shows the navigator's sheet over the shell. Each presentation is a fresh
/// view, so a sheet opened again starts over, nothing typed in it kept.
struct SheetHost: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let presented = model.nav.sheet {
            Group {
                switch presented.sheet {
                case let .addFolder(joining):
                    AddFolderSheet(presentation: presented.id, joining: joining)
                }
            }
            .id(presented.id)
        }
    }
}

/// Add folder: picks a local folder, proposes its ID from the folder's name,
/// and starts syncing it with the staged rules. `joining` is the ID of a folder
/// another device syncs, which fixes the ID and starts from its stored rules.
/// The sheet closes and the folder's page opens only once the add succeeds.
private struct AddFolderSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    /// The presentation this sheet is, so a reply that lands after the user
    /// closed it acts on nothing.
    let presentation: Int
    let joining: String?

    @State private var path = ""
    @State private var id: String
    /// The user typed an ID: the path stops proposing one.
    @State private var idEdited: Bool
    @State private var name = ""
    @State private var rules: AddFolderRules
    @State private var showsPatterns = false

    init(presentation: Int, joining: String?) {
        self.presentation = presentation
        self.joining = joining
        _id = State(initialValue: joining ?? "")
        _idEdited = State(initialValue: joining != nil)
        _rules = State(initialValue: AddFolderRules(joining: joining != nil))
    }

    private var busy: Bool { model.config.isBusy(.addForm) }

    /// The trimmed ID and path are both present; the name is optional. The
    /// staged rules must be complete.
    private var canSubmit: Bool {
        !busy && !id.trimmingCharacters(in: .whitespaces).isEmpty
            && !path.trimmingCharacters(in: .whitespaces).isEmpty
            && rules.complete
    }

    var body: some View {
        SheetContainer(
            title: joining.map { fillCopy(ContractCopy.addFolderTitleJoin, ["id": $0]) } ?? ContractCopy.addFolderTitle,
            subtitle: joining == nil ? ContractCopy.addFolderSubtitle : ContractCopy.addFolderSubtitleJoin,
            onClose: close
        ) {
            field(ContractCopy.addFolderPathLabel) {
                HStack(spacing: 8) {
                    TextField(ContractCopy.addFolderPathPlaceholder, text: $path)
                        .tokenFieldStyle(tokens)
                        .onSubmit(submit)
                        .onChange(of: path) { _, newPath in
                            if !idEdited { id = slugifyFolderId(newPath) }
                        }
                    Button(ContractCopy.addFolderBrowse, action: browse).buttonStyle(SecondaryButtonStyle())
                }
            }
            if let joining {
                field(ContractCopy.addFolderIdLabel, hint: ContractCopy.addFolderIdHintJoin) {
                    Text(joining)
                        .font(.system(size: Metrics.fontBody, design: .monospaced))
                        .foregroundStyle(tokens.textSecondary)
                        .lineLimit(1).truncationMode(.middle)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 8).padding(.vertical, 5)
                        .background(tokens.surfaceHover)
                        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
                }
            } else {
                otherDevices
                field(ContractCopy.addFolderIdLabel, hint: ContractCopy.addFolderIdHint) {
                    TextField(ContractCopy.addFolderIdPlaceholder,
                              text: Binding(get: { id }, set: { id = $0; idEdited = true }))
                        .tokenFieldStyle(tokens)
                        .font(.system(size: Metrics.fontBody, design: .monospaced))
                        .onSubmit(submit)
                }
            }
            field(ContractCopy.addFolderNameLabel) {
                TextField(ContractCopy.addFolderNamePlaceholder, text: $name)
                    .tokenFieldStyle(tokens)
                    .onSubmit(submit)
            }
            DisclosureGroup(isExpanded: $showsPatterns) {
                PatternRulesFields(
                    mode: Binding(get: { rules.mode }, set: { rules.draft.mode = $0 }),
                    include: Binding(get: { rules.includeText }, set: { rules.draft.include = $0 }),
                    ignore: Binding(get: { rules.ignoreText }, set: { rules.draft.ignore = $0 }),
                    disabled: busy || rules.loading,
                    notice: {
                        if let note = rules.stored?.note {
                            Text(note)
                                .font(.system(size: Metrics.fontCaption))
                                .foregroundStyle(tokens.textMuted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                )
                .padding(.top, 8)
            } label: {
                Text(rules.label)
                    .font(.system(size: Metrics.fontLabel, weight: .medium))
                    .foregroundStyle(tokens.textSecondary)
            }
            // Folded, the section hides why Add is off, so the reason shows
            // under it.
            if !showsPatterns && !rules.complete {
                Text(ContractCopy.foldersIncludeEmpty)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.statusWarning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = model.config.mutationErrors[.addForm] { InlineError(message: error) }
        } footer: {
            Button(ContractCopy.addFolderCancel, action: close).buttonStyle(GhostButtonStyle())
            // No `.defaultAction`: a default button takes Return from every
            // field, the pattern area's included, where it must break the
            // line, so each field submits on its own instead.
            Button(ContractCopy.addFolderSubmit, action: submit)
                .buttonStyle(PrimaryButtonStyle(disabled: !canSubmit))
                .disabled(!canSubmit)
        }
        // A message left by an earlier sheet (closed while its add was out,
        // or replaced by a chip) does not belong to this one.
        .onAppear { if !busy { model.config.dismissMutationError(.addForm) } }
        .task { await readStored() }
        .onChange(of: model.config.revision) { Task { await readStored() } }
    }

    /// Read the joined folder's stored rules (`AddFolderRules.land`). The
    /// section opens the first time the rules hold something.
    private func readStored() async {
        guard let joining else { return }
        let read = rules.startRead()
        let answer = await model.config.storedRules(of: joining)
        if rules.land(answer, read: read) { showsPatterns = true }
    }

    /// The folders other devices sync and this one does not: one click
    /// switches the sheet to joining one.
    @ViewBuilder
    private var otherDevices: some View {
        let remote = model.devices.remoteOnlyFolders(local: Set(model.config.folders.map(\.id)))
        if !remote.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text(ContractCopy.addFolderOtherDevices)
                    .font(.system(size: Metrics.fontLabel, weight: .medium))
                    .foregroundStyle(tokens.textSecondary)
                FlowLayout(spacing: 6) {
                    ForEach(remote) { folder in
                        Button { model.nav.present(.addFolder(joining: folder.id)) } label: {
                            Text(fillCopy(ContractCopy.addFolderJoinChip, ["id": folder.id]))
                                .font(.system(size: Metrics.fontLabel))
                                .foregroundStyle(tokens.textSecondary)
                                .padding(.horizontal, 10).padding(.vertical, 4)
                                .overlay(Capsule().stroke(tokens.surfaceBorderStrong, lineWidth: 1))
                                .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .help(fillCopy(ContractCopy.addFolderOnDevices,
                                       ["names": joinNames(folder.devices.map(model.devices.name))]))
                    }
                }
            }
        }
    }

    private func field<Content: View>(_ label: String, hint: String? = nil,
                                      @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .font(.system(size: Metrics.fontLabel, weight: .medium))
                .foregroundStyle(tokens.textSecondary)
            content()
            if let hint {
                Text(hint)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// The system's folder picker; a cancel changes nothing.
    private func browse() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.title = "Select Sync Folder"
        if panel.runModal() == .OK, let picked = panel.url?.path { path = picked }
    }

    /// A field's Return reaches here whatever the button's state, so the
    /// guard is repeated. On success the config is re-read before the page
    /// opens, so the page never waits on the push that lists the folder. A
    /// failure that lands after this sheet closed takes its message with it.
    private func submit() {
        guard canSubmit else { return }
        let id = id.trimmingCharacters(in: .whitespaces)
        let path = path, name = name
        let (rules, replace) = rules.outgoing
        Task {
            guard await model.config.addFolder(id: id, path: path, description: name, rules: rules, replace: replace) else {
                if model.nav.sheet?.id != presentation { model.config.dismissMutationError(.addForm) }
                return
            }
            await model.config.refresh()
            guard model.nav.sheet?.id == presentation else { return }
            model.nav.dismissSheet()
            model.nav.openFolder(id)
        }
    }

    /// The form's message goes with the form.
    private func close() {
        model.config.dismissMutationError(.addForm)
        model.nav.dismissSheet()
    }
}
