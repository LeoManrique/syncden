import SwiftUI
import SyncdenKit

/// A folder's rule fields as list sections: `lead` over the mode choice
/// (when `choosesMode`), the include area in Include, then the skip area with
/// `footer`. While not `editable` the choice and the areas are off; `lead` stays live.
struct RuleFields<Lead: View, Footer: View>: View {
    @Binding var mode: FolderMode
    @Binding var include: String
    @Binding var ignore: String
    let choosesMode: Bool
    let editable: Bool
    @ViewBuilder let lead: () -> Lead
    @ViewBuilder let footer: () -> Footer

    var body: some View {
        Section {
            lead()
            if choosesMode {
                Picker(ContractCopy.folderPageTabOptions, selection: $mode) {
                    Text(ContractCopy.foldersModeExcept).tag(FolderMode.except)
                    Text(ContractCopy.foldersModeOnly).tag(FolderMode.only)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .disabled(!editable)
            }
        }
        if mode == .only {
            Section(ContractCopy.foldersIncludeLabel) {
                PatternField(
                    text: $include,
                    placeholder: ContractCopy.foldersIncludePlaceholder,
                    label: ContractCopy.foldersIncludeLabel
                )
                .disabled(!editable)
            }
        }
        Section {
            PatternField(
                text: $ignore,
                placeholder: ContractCopy.foldersPatternPlaceholder,
                label: mode == .only ? ContractCopy.foldersExceptLabel : ContractCopy.settingsIgnoreTitle
            )
            .disabled(!editable)
        } header: {
            if mode == .only { Text(ContractCopy.foldersExceptLabel) }
        } footer: {
            footer()
        }
    }
}
