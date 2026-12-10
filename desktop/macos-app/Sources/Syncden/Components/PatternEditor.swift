import SwiftUI
import SyncdenKit

/// Saved rules as text areas, one pattern per line, with Save and Revert
/// under them. A later line wins, so each list is edited as text and the rules
/// are saved whole. With `choosesMode` it also offers the Exclude or Include mode.
struct PatternEditor<Header: View>: View {
    let rules: PatternRules
    /// Offers the Exclude / Include choice. The global list
    /// has no mode, so it never does.
    var choosesMode = false
    /// A save is out: Save waits.
    var busy = false
    /// Saves the areas' lines as they are; blank lines count, so the daemon's
    /// "line N" names the line on screen. The drafts drop back onto the saved
    /// rules once it returns true, so refused rules stay to be fixed.
    let onSave: (PatternRules) async -> Bool
    /// The card's header, by the mode on screen: a folder's title follows the
    /// choice before it is saved.
    @ViewBuilder let header: (FolderMode) -> Header

    @State private var draft = PatternRulesDraft()

    private var mode: FolderMode { draft.mode(over: rules) }

    private var dirty: Bool { draft.isDirty(over: rules) }

    private var canSave: Bool { draft.canSave(over: rules, busy: busy) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header(mode)
            PatternRulesFields(
                mode: Binding(get: { mode }, set: { draft.mode = $0 }),
                include: text(\.include, rules.include),
                ignore: text(\.ignore, rules.ignore),
                choosesMode: choosesMode,
                actions: {
                    if dirty {
                        Button(ContractCopy.foldersPatternRevert) { draft = PatternRulesDraft() }
                            .buttonStyle(GhostButtonStyle())
                            .disabled(busy)
                    }
                    Button(ContractCopy.foldersPatternSave, action: save)
                        .buttonStyle(SecondaryButtonStyle())
                        .disabled(!canSave)
                }
            )
        }
        // A draft with no edit of its own follows a change from elsewhere.
        .onChange(of: rules) { old, new in draft.follow(from: old, to: new) }
    }

    /// An area's text: its draft, else the saved list.
    private func text(_ part: WritableKeyPath<PatternRulesDraft, String?>, _ saved: [String]) -> Binding<String> {
        Binding(get: { draft.text(part, saved: saved) }, set: { draft[keyPath: part] = $0 })
    }

    private func save() {
        guard canSave else { return }
        let sent = draft
        Task { if await onSave(sent.rules(over: rules)), draft == sent { draft = PatternRulesDraft() } }
    }
}

/// The rules' controls without a save: the mode choice when offered, then in
/// Include the include area over the skip area, each under its label, or
/// the skip area alone. `notice` sits under the areas, then a row of the
/// "?" help button and `actions`. The Add folder sheet stages a new folder's
/// rules in it bare; `PatternEditor` adds the save.
struct PatternRulesFields<Notice: View, Actions: View>: View {
    @Binding var mode: FolderMode
    @Binding var include: String
    @Binding var ignore: String
    var choosesMode = true
    /// Disables the choice and both areas, never the help button.
    var disabled = false
    @ViewBuilder var notice: () -> Notice
    @ViewBuilder var actions: () -> Actions

    init(
        mode: Binding<FolderMode>,
        include: Binding<String>,
        ignore: Binding<String>,
        choosesMode: Bool = true,
        disabled: Bool = false,
        @ViewBuilder notice: @escaping () -> Notice = { EmptyView() },
        @ViewBuilder actions: @escaping () -> Actions = { EmptyView() }
    ) {
        _mode = mode
        _include = include
        _ignore = ignore
        self.choosesMode = choosesMode
        self.disabled = disabled
        self.notice = notice
        self.actions = actions
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            controls.disabled(disabled)
            notice()
            HStack(spacing: 8) {
                PatternHelpButton(mode: mode)
                Spacer(minLength: 8)
                actions()
            }
        }
    }

    @ViewBuilder private var controls: some View {
        VStack(alignment: .leading, spacing: 8) {
            if choosesMode {
                SegmentedPicker([FolderMode.except, .only], selection: $mode) { option in
                    switch option {
                    case .except: return ContractCopy.foldersModeExcept
                    case .only: return ContractCopy.foldersModeOnly
                    }
                }
            }
            if mode == .only {
                FormField(label: ContractCopy.foldersIncludeLabel) {
                    PatternTextArea(text: $include, placeholder: ContractCopy.foldersIncludePlaceholder,
                                    label: ContractCopy.foldersIncludeLabel)
                }
                FormField(label: ContractCopy.foldersExceptLabel) {
                    PatternTextArea(text: $ignore, label: ContractCopy.foldersExceptLabel)
                }
            } else {
                PatternTextArea(text: $ignore)
            }
        }
    }
}

/// The "?" beside the rules: a popover saying how the lists on screen work,
/// with a whole example list and what it does, Include's words in Include,
/// Exclude's otherwise.
struct PatternHelpButton: View {
    @Environment(\.tokens) private var tokens
    let mode: FolderMode
    @State private var shown = false

    var body: some View {
        Button { shown.toggle() } label: {
            Icon(name: .help, size: 15)
                .foregroundStyle(tokens.textMuted)
                .frame(width: 24, height: 24)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(ContractCopy.foldersHelp)
        .accessibilityLabel(ContractCopy.foldersHelp)
        .popover(isPresented: $shown, arrowEdge: .top) {
            VStack(alignment: .leading, spacing: 8) {
                Text(mode == .only ? ContractCopy.foldersHelpOnly : ContractCopy.foldersHelpExcept)
                    .foregroundStyle(tokens.textPrimary)
                example
                Text(mode == .only ? ContractCopy.foldersHelpOnlyMeaning : ContractCopy.foldersHelpExceptMeaning)
                    .foregroundStyle(tokens.textPrimary)
                Text(ContractCopy.foldersHelpShared)
                    .foregroundStyle(tokens.textMuted)
            }
            .font(.system(size: Metrics.fontBody))
            .fixedSize(horizontal: false, vertical: true)
            .frame(width: 280, alignment: .leading)
            .padding(12)
        }
    }

    /// The example as the areas would hold it: in Include each list under its
    /// label, otherwise the one list.
    private var example: some View {
        VStack(alignment: .leading, spacing: 6) {
            if mode == .only {
                exampleList(ContractCopy.foldersHelpOnlyExampleInclude, label: ContractCopy.foldersIncludeLabel)
                exampleList(ContractCopy.foldersHelpOnlyExampleExcept, label: ContractCopy.foldersExceptLabel)
            } else {
                exampleList(ContractCopy.foldersHelpExceptExample)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(8)
        .background(tokens.bgPrimary)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
        .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl).stroke(tokens.surfaceBorderStrong, lineWidth: 1))
    }

    private func exampleList(_ lines: String, label: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            if let label {
                Text(label)
                    .font(.system(size: Metrics.fontLabel, weight: .medium))
                    .foregroundStyle(tokens.textSecondary)
            }
            Text(lines)
                .font(.system(size: Metrics.fontBody, design: .monospaced))
                .foregroundStyle(tokens.textPrimary)
        }
    }
}

/// The monospaced text area itself, with its placeholder while empty.
/// `label` names it for VoiceOver.
struct PatternTextArea: View {
    @Environment(\.tokens) private var tokens
    @Binding var text: String
    var placeholder = ContractCopy.foldersPatternPlaceholder
    var label = ContractCopy.settingsIgnoreTitle

    var body: some View {
        TextEditor(text: $text)
            .font(.system(size: Metrics.fontBody, design: .monospaced))
            .scrollContentBackground(.hidden)
            .autocorrectionDisabled()
            .accessibilityLabel(label)
            .padding(.horizontal, 4).padding(.vertical, 5)
            .frame(minHeight: 96, maxHeight: 220)
            .overlay(alignment: .topLeading) {
                if text.isEmpty {
                    Text(placeholder)
                        .font(.system(size: Metrics.fontBody, design: .monospaced))
                        .foregroundStyle(tokens.textFaint)
                        .padding(.horizontal, 9).padding(.vertical, 5)
                        .allowsHitTesting(false)
                }
            }
            .background(tokens.bgPrimary)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
            .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl).stroke(tokens.surfaceBorderStrong, lineWidth: 1))
    }
}
