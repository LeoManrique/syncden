import SwiftUI
import SyncdenKit

/// The Files page: every synced file, one group per folder in the config's
/// order, with the same search, filters and details as a folder's Files tab.
struct FilesView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: Metrics.stackSpacing) {
            SectionHeader(icon: .file, title: ContractCopy.shellPageFiles, subtitle: ContractCopy.filesSubtitleAll)
            FileBrowser(scope: .all)
                .frame(maxHeight: .infinity)
        }
        // The delete's question counts the folder's devices.
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }
}
