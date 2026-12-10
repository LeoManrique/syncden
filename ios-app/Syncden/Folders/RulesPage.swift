import SwiftUI
import SyncdenKit

/// Which files sync: one folder's own rules, or the skip list every folder
/// shares. Each list is one pattern per line, saved whole with Save; Revert
/// drops the edits, and a part with no edit follows its saved value.
struct RulesPage: View {
    @Environment(AppModel.self) private var model
    /// nil for the list every folder shares.
    let folderId: String?
    @State private var draft = PatternRulesDraft()

    var body: some View {
        if let folderId {
            if let folder = model.config.folders.first(where: { $0.id == folderId }) {
                editor(saved: folder.rules, target: .folderRules(folderId))
            }
        } else {
            editor(saved: PatternRules(ignore: model.config.globalIgnore), target: .globalPatterns)
        }
    }

    private func editor(saved: PatternRules, target: MutationTarget) -> some View {
        let mode = draft.mode(over: saved)
        let busy = model.config.isBusy(target)
        return List {
            RuleFields(
                mode: Binding(get: { mode }, set: { draft.mode = $0 }),
                include: text(\.include, saved.include),
                ignore: text(\.ignore, saved.ignore),
                choosesMode: folderId != nil,
                editable: !busy
            ) {
                Text(subtitle(mode)).foregroundStyle(.secondary)
            } footer: {
                if let error = model.config.mutationErrors[target] {
                    Text(error).foregroundStyle(.red)
                }
            }
            Section {
                HStack(spacing: 16) {
                    PatternHelpButton(mode: mode)
                    Spacer()
                    if draft.isDirty(over: saved) {
                        Button(ContractCopy.foldersPatternRevert) { draft = PatternRulesDraft() }
                            .buttonStyle(.borderless)
                            .disabled(busy)
                    }
                    Button(ContractCopy.foldersPatternSave) { save(saved: saved) }
                        .buttonStyle(.borderedProminent)
                        .disabled(!draft.canSave(over: saved, busy: busy))
                }
            }
            Section {
                if folderId != nil {
                    HStack {
                        Text(FolderCopy.globalPatternsNote(model.config.globalIgnore.count))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button(ContractCopy.folderPageEdit) { model.nav.push(.globalRules) }
                            .buttonStyle(.borderless)
                    }
                } else {
                    Text(ContractCopy.settingsIgnoreFolderNote).font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
        .navigationTitle(title(mode))
        .navigationBarTitleDisplayMode(.inline)
        // A part with no edit of its own follows a change from elsewhere.
        .onChange(of: saved) { old, new in draft.follow(from: old, to: new) }
        .onDisappear { model.config.dismissMutationError(target) }
    }

    private func title(_ mode: FolderMode) -> String {
        guard folderId != nil else { return ContractCopy.settingsIgnoreTitle }
        return mode == .only ? ContractCopy.folderPageOnlyTitle : ContractCopy.folderPageIgnoreTitle
    }

    private func subtitle(_ mode: FolderMode) -> String {
        guard folderId != nil else { return ContractCopy.settingsIgnoreSubtitle }
        return mode == .only ? ContractCopy.folderPageOnlySubtitle : ContractCopy.folderPageIgnoreSubtitle
    }

    /// An area's text: its edit, else the saved list.
    private func text(_ part: WritableKeyPath<PatternRulesDraft, String?>, _ saved: [String]) -> Binding<String> {
        Binding(get: { draft.text(part, saved: saved) }, set: { draft[keyPath: part] = $0 })
    }

    /// Sends every line of each area, blank ones included, so the core's
    /// "line N" names the line on screen. The edits drop once the core took
    /// the edits they still hold; a refused save keeps them to be fixed.
    private func save(saved: PatternRules) {
        guard draft.canSave(over: saved, busy: false) else { return }
        let sent = draft
        let rules = sent.rules(over: saved)
        Task {
            let accepted = if let folderId {
                await model.config.saveFolderRules(folderId: folderId, rules)
            } else {
                await model.config.saveGlobalPatterns(rules.ignore)
            }
            if accepted, draft == sent { draft = PatternRulesDraft() }
        }
    }
}

/// The "?" beside the rules: how the lists on screen work, with a whole
/// example list and what it does, Include's words in Include, Exclude's
/// otherwise.
struct PatternHelpButton: View {
    let mode: FolderMode
    @State private var shown = false

    var body: some View {
        Button(ContractCopy.foldersHelp, systemImage: IconName.help.systemName) { shown = true }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
            .popover(isPresented: $shown) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(mode == .only ? ContractCopy.foldersHelpOnly : ContractCopy.foldersHelpExcept)
                    if mode == .only {
                        example(ContractCopy.foldersHelpOnlyExampleInclude, label: ContractCopy.foldersIncludeLabel)
                        example(ContractCopy.foldersHelpOnlyExampleExcept, label: ContractCopy.foldersExceptLabel)
                    } else {
                        example(ContractCopy.foldersHelpExceptExample, label: nil)
                    }
                    Text(mode == .only ? ContractCopy.foldersHelpOnlyMeaning : ContractCopy.foldersHelpExceptMeaning)
                    Text(ContractCopy.foldersHelpShared).foregroundStyle(.secondary)
                }
                .font(.footnote)
                .padding()
                .frame(width: 300)
                .presentationCompactAdaptation(.popover)
            }
    }

    private func example(_ lines: String, label: String?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            if let label { Text(label).fontWeight(.medium) }
            Text(lines).monospaced()
        }
    }
}
