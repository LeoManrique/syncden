import SwiftUI
import SyncdenKit

/// A list of changes with the picked one's details beside it. `events` are the
/// changes the list shows; a pick that is no longer among them shows no details.
struct ChangeSplit<ListContent: View>: View {
    let events: [FileEventInfo]
    @Binding var selection: String?
    let showsFolder: Bool
    @ViewBuilder var list: () -> ListContent

    var body: some View {
        let picked = events.first { $0.event_id == selection }
        InspectorSplit(showsInspector: picked != nil) {
            list()
        } inspector: {
            if let picked {
                InspectorCard(onClose: { selection = nil }) {
                    ChangeInspector(event: picked, showsFolder: showsFolder).id(picked.event_id)
                }
            }
        }
    }
}

/// The picked change as the feed recorded it: what happened to which item,
/// when, on which device, and its size then. "Show in Files" opens the file
/// when the change did not delete it and this device still syncs its folder.
struct ChangeInspector: View {
    @Environment(AppModel.self) private var model
    let event: FileEventInfo
    /// The Activity page names the folder; a folder's own page doesn't.
    let showsFolder: Bool

    var body: some View {
        let device = model.devices.deviceLabel(event.from_device ?? model.devices.thisDeviceId)
        let ago = formatTimeAgo(event.created_at, now: model.tick.now)
        VStack(alignment: .leading, spacing: 16) {
            InspectorHeader(
                icon: event.is_directory ? .folder : .file,
                name: basename(event.relative_path),
                location: inspectorLocation(of: event.relative_path)
            )
            let kind = StatusStyles.activity(event.event_type)
            TokenPill(text: kind.label, color: kind.color, bg: kind.bgColor)
            VStack(alignment: .leading, spacing: 6) {
                KeyValueRow(ContractCopy.changeWhen, value: formatDateTime(event.created_at), tooltip: ago.label)
                KeyValueRow(ContractCopy.changeDevice, value: device.short, tooltip: device.full)
                if showsFolder {
                    KeyValueRow(ContractCopy.changeFolder, value: model.config.name(of: event.sync_folder))
                }
                // A delete records no size, and a directory has none of its own.
                if !event.is_directory, event.event_type != .deleted {
                    KeyValueRow(ContractCopy.filesSize, value: formatSize(event.file_size))
                }
            }
            if event.event_type == .renamed, let old = event.old_path, !old.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    RenamePath(title: ContractCopy.changeRenamedFrom, path: old)
                    RenamePath(title: ContractCopy.changeRenamedTo, path: event.relative_path)
                }
            }
            if showsFile {
                Button {
                    model.nav.showFile(FileRef(folderId: event.sync_folder, path: event.relative_path))
                } label: {
                    IconLabel(ContractCopy.changeShowInFiles, icon: .file).frame(maxWidth: .infinity)
                }
                .buttonStyle(SecondaryButtonStyle())
            }
        }
    }

    private var showsFile: Bool {
        ChangeCopy.showsInFiles(event, configured: model.config.folders.contains { $0.id == event.sync_folder })
    }
}

/// One end of a rename, its whole path from the folder's top under its
/// title: wrapped, never cut, so the two read one over the other.
private struct RenamePath: View {
    @Environment(\.tokens) private var tokens
    let title: String
    let path: String

    var body: some View {
        InspectorGroup(title) {
            Text(path)
                .font(.system(size: Metrics.fontLabel))
                .foregroundStyle(tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
    }
}
