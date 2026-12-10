import SwiftUI
import SyncdenKit
import UniformTypeIdentifiers

/// A folder's page: its state with its files and size, where it is, Pause
/// or Resume, what needs a look (a watch that can't run, files that keep
/// failing or wait for a larger plan), a way back to it when the phone lost
/// access, and its latest changes. Options holds the rest.
struct FolderPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let id: String
    @State private var confirmingRejoin = false
    @State private var choosing = false
    @State private var pickError: String?
    @State private var picked: String?

    var body: some View {
        if let folder = model.config.folders.first(where: { $0.id == id }) {
            content(folder)
        } else if model.folders.rejoining != id {
            // Removed: nothing is left to show.
            Color.clear.onAppear { dismiss() }
        } else {
            ProgressView()
        }
    }

    private func content(_ folder: FolderInfo) -> some View {
        let lost = model.lostAccess(id)
        return List {
            header(folder, lost: lost)
            if lost {
                rejoinSection
            } else {
                attention
            }
            FolderChangesSection(id: id, picked: $picked)
        }
        .navigationTitle(model.config.name(of: id))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button(ContractCopy.folderPageTabOptions) { model.nav.push(.folderOptions(id)) }
            }
        }
        .changeSheet(picked: $picked, in: model.changes.feed.folder == id ? model.changes.feed.events : [], showsFolder: false)
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
        .confirmationDialog(PhoneCopy.pickAgain, isPresented: $confirmingRejoin, titleVisibility: .visible) {
            Button(PhoneCopy.pickAgain) { choosing = true }
            Button(ContractCopy.folderPageCancel, role: .cancel) {}
        } message: {
            Text(PhoneCopy.rejoinNoteLast)
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.folder]) { result in
            rejoin(result)
        }
    }

    /// The state's words with the files and size, the path, and Pause or
    /// Resume, its failure under it until the next attempt.
    private func header(_ folder: FolderInfo, lost: Bool) -> some View {
        let mark = model.folderMark(id)
        let paused = model.watchStatus.watch(for: id)?.status == "paused"
        let busy = model.config.isBusy(.folder(id))
        return Section {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    if lost {
                        Text(PhoneCopy.accessLost).foregroundStyle(.red)
                    } else {
                        Text(mark.words).foregroundStyle(FolderMarkStyle.color(mark))
                    }
                    if let size = FolderCopy.sizeLine(model.summary.byFolder[id]) {
                        Text("· \(size)").foregroundStyle(.secondary)
                    }
                }
                Text(folder.path)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(3)
                    .textSelection(.enabled)
            }
            if !lost {
                Button {
                    Task { await model.config.setPaused([id], !paused) }
                } label: {
                    Label(
                        paused ? ContractCopy.homeResume : ContractCopy.foldersPause,
                        systemImage: (paused ? IconName.play : .pause).systemName
                    )
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .tint(paused ? .accentColor : .secondary)
                .disabled(busy)
                if let error = model.config.mutationErrors[.folder(id)] {
                    Text(error).font(.footnote).foregroundStyle(.red)
                }
            }
        }
    }

    /// Why the folder can't be watched, and the files that keep failing or
    /// wait for a larger plan, each with the way to them in Sync details.
    @ViewBuilder
    private var attention: some View {
        let watch = model.watchStatus.watch(for: id)
        let explanation = WatchStatusCopy.explanation(status: watch?.status, reason: watch?.reason)
        let rows = model.queue.rows(of: id)
        let stuck = model.folderMark(id).isStuckRows
        if explanation != nil || (stuck && (rows.retrying > 0 || rows.tooLarge > 0)) {
            Section {
                if let explanation {
                    Text(explanation)
                        .font(.footnote)
                        .foregroundStyle(FolderCopy.onlyScans(watch?.status) ? .orange : .red)
                }
                if stuck, rows.retrying > 0 {
                    stuckLine(FolderCopy.failedLine(rows.retrying), color: .red)
                }
                if stuck, rows.tooLarge > 0 {
                    stuckLine(FolderCopy.tooLargeLine(rows.tooLarge), color: .orange)
                }
            }
        }
    }

    private func stuckLine(_ text: String, color: Color) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(text).font(.footnote).foregroundStyle(color)
            Spacer(minLength: 8)
            Button(ContractCopy.folderPageShow) { model.nav.push(.syncDetails) }
                .font(.footnote.weight(.semibold))
                .buttonStyle(.borderless)
        }
    }

    /// The way back to a folder whose access was lost, and what picking it
    /// again does with its files.
    private var rejoinSection: some View {
        Section {
            Text(PhoneCopy.accessLostBody).font(.footnote)
            Text(rejoinNote).font(.footnote).foregroundStyle(.secondary)
            Button(model.folders.rejoining == id ? PhoneCopy.adding : PhoneCopy.pickAgain) {
                pickError = nil
                model.folders.dismissRejoinError(id)
                // On the folder's only device the pick replaces the relay's
                // copy, so that is confirmed first.
                if otherDevices == 0 {
                    confirmingRejoin = true
                } else {
                    choosing = true
                }
            }
            .disabled(model.folders.busy)
            if let error = pickError ?? model.folders.rejoinError[id] {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
        }
    }

    /// How many other devices sync the folder; nil until the list is read.
    private var otherDevices: Int? {
        model.devices.known ? model.devices.others(having: id).count : nil
    }

    /// What picking the folder again does with what it holds, by the same
    /// count.
    private var rejoinNote: String {
        switch otherDevices {
        case nil: PhoneCopy.rejoinNoteUnknown
        case 0: PhoneCopy.rejoinNoteLast
        default: PhoneCopy.rejoinNoteOthers
        }
    }

    private func rejoin(_ result: Result<URL, any Error>) {
        do {
            let picked = try model.access.stage(result.get())
            Task { await model.folders.rejoin(id: id, picked: picked) }
        } catch CocoaError.userCancelled {
            return
        } catch {
            pickError = PhoneCopy.couldNot(PhoneCopy.addFolder, error.localizedDescription)
        }
    }
}

/// The folder's latest changes, from any device, as Activity groups them
/// but with the directory instead of the folder, and the way to the rest on
/// the Activity tab. The feed is read each time the page shows and kept
/// current while it does; it never pauses.
private struct FolderChangesSection: View {
    @Environment(AppModel.self) private var model
    let id: String
    @Binding var picked: String?

    var body: some View {
        let feed = model.changes.feed
        Section(ContractCopy.folderPageTabChanges) {
            if feed.folder != id || !feed.loaded {
                FeedPlaceholder(feed: feed)
            } else {
                let latest = ActivityGrouping.latest(feed.events, thisDevice: model.devices.thisDeviceId)
                if latest.groups.isEmpty {
                    Text(ContractCopy.activityChangesEmptyTitle).foregroundStyle(.secondary)
                }
                ForEach(latest.groups) { group in
                    ChangeGroupRows(group: group, showsFolder: false, picked: picked) { picked = $0 }
                }
                if latest.more {
                    Button(ContractCopy.activitySeeAll) { model.showActivity(folder: id) }
                }
            }
        }
        .task { await model.changes.open(id) }
        .onDisappear { model.changes.close(id) }
    }
}
