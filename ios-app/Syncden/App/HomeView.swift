import SwiftUI
import SyncdenKit

/// The Home tab's root: the status card, then the folders this phone
/// syncs, each with its state, Add folder, and Sync now. Rows the card's
/// issue does not touch fade; a damaged configuration hides the list.
struct HomeView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let status = model.status
        let touched = status.focused(picked: model.nav.focusedIssue)?.folderIds
        List {
            StatusCard()
            RejoinErrors()
            if model.config.damage == nil {
                Section(ContractCopy.foldersTitle) {
                    if model.config.folders.isEmpty {
                        Text(ContractCopy.foldersEmpty).foregroundStyle(.secondary)
                    }
                    ForEach(model.config.folders, id: \.id) { folder in
                        NavigationLink(value: Route.folder(folder.id)) {
                            FolderRow(folder: folder)
                        }
                        .opacity(touched.map { $0.contains(folder.id) } ?? true ? 1 : 0.45)
                    }
                }
            }
        }
        .navigationTitle(PhoneCopy.appName)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button(PhoneCopy.syncNow, systemImage: IconName.sync.systemName, action: model.syncNow.start)
                    .disabled(model.config.folders.isEmpty)
            }
            ToolbarItem(placement: .primaryAction) {
                NavigationLink(value: Route.addFolder) {
                    Label(ContractCopy.foldersAddFolder, systemImage: IconName.plus.systemName)
                }
            }
        }
    }
}

/// A folder's row: its name, its state, and how many files it holds.
private struct FolderRow: View {
    @Environment(AppModel.self) private var model
    let folder: FolderInfo

    var body: some View {
        let mark = model.folderMark(folder.id)
        VStack(alignment: .leading, spacing: 2) {
            Text(folder.description.isEmpty ? folder.id : folder.description)
                .foregroundStyle(mark.dimsName ? .secondary : .primary)
            if model.lostAccess(folder.id) {
                Text(PhoneCopy.accessLost).font(.footnote).foregroundStyle(.red)
            } else {
                Text(mark.words).font(.footnote).foregroundStyle(FolderMarkStyle.color(mark))
            }
            if let stats = model.summary.byFolder[folder.id] {
                Text(fillCopy(ContractCopy.homeFileCount, ["count": "\(stats.total_files)"]))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

/// A folder picked again whose add failed after its removal: it is gone from
/// the list, so the reason shows here.
private struct RejoinErrors: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let errors = model.folders.rejoinError
            .filter { id, _ in !model.config.folders.contains { $0.id == id } }
            .sorted { $0.key < $1.key }
        if !errors.isEmpty {
            Section {
                ForEach(errors, id: \.key) { id, error in
                    HStack(alignment: .top) {
                        Text(error).font(.footnote).foregroundStyle(.red)
                        Spacer()
                        Button(ContractCopy.addFolderClose) { model.folders.dismissRejoinError(id) }
                            .font(.footnote)
                    }
                }
            }
        }
    }
}

/// How a folder's mark reads on the phone.
enum FolderMarkStyle {
    static func color(_ mark: FolderMark) -> Color {
        switch mark {
        case .upToDate, .stopped, .offline, .connecting, .disconnected: .secondary
        case .syncing: .accentColor
        case .waiting, .tooLarge, .paused, .limited: .orange
        case .failed, .missing, .unavailable: .red
        }
    }
}
