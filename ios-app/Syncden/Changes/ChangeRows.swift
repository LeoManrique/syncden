import SwiftUI
import SyncdenKit

/// The glyph and colour of a change's kind.
enum ChangeStyle {
    static func icon(_ kind: FileEventType) -> IconName {
        switch kind {
        case .created: .created
        case .modified: .modified
        case .deleted: .deleted
        case .renamed: .renamed
        }
    }

    static func color(_ kind: FileEventType) -> Color {
        switch kind {
        case .created: .green
        case .modified: .orange
        case .deleted: .red
        case .renamed: .blue
        }
    }
}

/// One group of changes as list rows: "Modified 3 files", where, the other
/// device that made them and when. A lone change is picked by a tap; a
/// group unfolds into a row per change, each picked the same way. The
/// picked change is highlighted.
struct ChangeGroupRows: View {
    @Environment(AppModel.self) private var model
    let group: ChangeGroup
    /// Activity names the folder; a folder's own page names the directory.
    let showsFolder: Bool
    let picked: String?
    let pick: (String) -> Void
    @State private var expanded = false

    var body: some View {
        Button {
            if group.isSingle {
                pick(group.newest.event_id)
            } else {
                withAnimation(.snappy(duration: 0.2)) { expanded.toggle() }
            }
        } label: {
            summary
        }
        .tint(.primary)
        .listRowBackground(group.isSingle && picked == group.newest.event_id ? Color.accentColor.opacity(0.15) : nil)
        .accessibilityValue(group.isSingle ? "" : expanded ? PhoneCopy.expanded : PhoneCopy.collapsed)
        if expanded {
            ForEach(group.events, id: \.event_id) { event in
                Button { pick(event.event_id) } label: { line(event) }
                    .tint(.primary)
                    .listRowBackground(picked == event.event_id ? Color.accentColor.opacity(0.15) : nil)
            }
        }
    }

    private var summary: some View {
        let location = group.location(showsFolder: showsFolder, nameOf: model.config.name(of:))
        return HStack(spacing: 12) {
            Image(systemName: ChangeStyle.icon(group.kind).systemName)
                .foregroundStyle(ChangeStyle.color(group.kind))
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text("\(Text(ChangeCopy.past(group.kind)).foregroundStyle(.secondary)) \(group.object)")
                    .lineLimit(1)
                let origin = group.origin.map { model.devices.deviceLabel($0).short }
                let under = [location, origin].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
                if !under.isEmpty {
                    Text(under).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            Text(formatTimeAgo(group.newest.created_at, now: model.tick.now).label)
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)
            if !group.isSingle {
                Image(systemName: IconName.chevronRight.systemName)
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(expanded ? 90 : 0))
            }
        }
    }

    /// One change of an unfolded group, with its own time: a file rewritten
    /// several times has a line per write.
    private func line(_ event: FileEventInfo) -> some View {
        HStack(spacing: 8) {
            Image(systemName: (event.is_directory ? IconName.folder : ChangeStyle.icon(event.event_type)).systemName)
                .font(.footnote)
                .foregroundStyle(ChangeStyle.color(event.event_type))
                .frame(width: 24)
            Text(ChangeGroup.pathText(event))
                .font(.footnote)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 8)
            Text(formatTimeAgo(event.created_at, now: model.tick.now).label)
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)
        }
        .padding(.leading, 20)
    }
}

/// A feed with nothing to list yet: a spinner while its first read is out,
/// or the failure with Retry.
struct FeedPlaceholder: View {
    let feed: EventFeed

    var body: some View {
        if feed.failed {
            VStack(alignment: .leading, spacing: 8) {
                Text(ContractCopy.activityLoadFailed).foregroundStyle(.red)
                Button(ContractCopy.filesRetry) { Task { await feed.retry() } }
                    .disabled(feed.loading)
            }
        } else {
            ProgressView().frame(maxWidth: .infinity)
        }
    }
}

extension View {
    /// The picked change's details as a sheet, while the list still holds
    /// it: a change the feed no longer holds shows none. Closing the sheet
    /// drops the pick.
    func changeSheet(picked: Binding<String?>, in events: [FileEventInfo], showsFolder: Bool) -> some View {
        modifier(ChangeSheet(picked: picked, events: events, showsFolder: showsFolder))
    }
}

/// The change sheet's presentation. Show in Files closes it first and opens
/// the Files tab on the file once it is gone, since one sheet can't come up
/// while another is leaving; returning finds the list without the sheet.
private struct ChangeSheet: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var picked: String?
    let events: [FileEventInfo]
    let showsFolder: Bool
    /// The file Show in Files asked for, while the sheet leaves.
    @State private var leavingFor: FileRef?
    /// The change the sheet shows, kept while it slides away after the pick
    /// is dropped.
    @State private var shown: FileEventInfo?

    func body(content: Content) -> some View {
        let event = events.first { $0.event_id == picked }
        content
            .onChange(of: event, initial: true) { _, event in
                if let event { shown = event }
            }
            .sheet(
                isPresented: Binding(get: { event != nil }, set: { if !$0 { picked = nil } }),
                onDismiss: {
                    guard let file = leavingFor else { return }
                    leavingFor = nil
                    model.nav.showFile(file)
                }
            ) {
                if let event = event ?? shown {
                    ChangeDetails(event: event, showsFolder: showsFolder) { file in
                        leavingFor = file
                        picked = nil
                    }
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
                }
            }
    }
}

/// A change as the feed recorded it: what happened to which item, when, on
/// which device, and its size then, with the way to the file as it is now
/// on the Files tab (not for a directory or a delete, nor while the folder
/// is not configured).
private struct ChangeDetails: View {
    @Environment(AppModel.self) private var model
    let event: FileEventInfo
    let showsFolder: Bool
    let showInFiles: (FileRef) -> Void

    var body: some View {
        let device = model.devices.deviceLabel(event.from_device ?? model.devices.thisDeviceId)
        NavigationStack {
            List {
                Section {
                    HStack(spacing: 12) {
                        Image(systemName: (event.is_directory ? IconName.folder : .file).systemName)
                            .font(.title2)
                            .foregroundStyle(.secondary)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(basename(event.relative_path)).font(.headline).textSelection(.enabled)
                            Text(inspectorLocation(of: event.relative_path)).font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    Text(ChangeCopy.past(event.event_type))
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(ChangeStyle.color(event.event_type))
                }
                Section {
                    LabeledContent(ContractCopy.changeWhen, value: formatDateTime(event.created_at))
                    LabeledContent(ContractCopy.changeDevice, value: device.short)
                    if showsFolder {
                        LabeledContent(ContractCopy.changeFolder, value: model.config.name(of: event.sync_folder))
                    }
                    // A delete records no size, and a directory has none of
                    // its own.
                    if !event.is_directory, event.event_type != .deleted {
                        LabeledContent(ContractCopy.filesSize, value: formatSize(event.file_size))
                    }
                }
                if event.event_type == .renamed, let old = event.old_path, !old.isEmpty {
                    Section(ContractCopy.changeRenamedFrom) {
                        Text(old).font(.footnote).textSelection(.enabled)
                    }
                    Section(ContractCopy.changeRenamedTo) {
                        Text(event.relative_path).font(.footnote).textSelection(.enabled)
                    }
                }
                if ChangeCopy.showsInFiles(event, configured: model.config.folders.contains { $0.id == event.sync_folder }) {
                    Section {
                        Button {
                            showInFiles(FileRef(folderId: event.sync_folder, path: event.relative_path))
                        } label: {
                            Label(ContractCopy.changeShowInFiles, systemImage: IconName.file.systemName)
                                .frame(maxWidth: .infinity)
                        }
                    }
                }
            }
            .navigationTitle(ContractCopy.homeDetails)
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}
