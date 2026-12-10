import SwiftUI
import SyncdenKit

/// The Activity tab: the changes of every folder, or of the one its filter
/// picks, grouped under their day, newest first, live. Pause freezes the
/// list and counts what arrives; Clear empties what the filter shows. A
/// change opens its details sheet.
struct ActivityPage: View {
    @Environment(AppModel.self) private var model
    @State private var picked: String?

    var body: some View {
        let activity = model.activity
        let feed = activity.feed
        List {
            if let error = activity.clearError {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
            if !feed.loaded {
                FeedPlaceholder(feed: feed)
            } else if !feed.events.isEmpty {
                days
            }
        }
        .overlay {
            if feed.loaded, feed.events.isEmpty {
                ContentUnavailableView(
                    ContractCopy.activityEmptyTitle,
                    systemImage: IconName.activity.systemName,
                    description: Text(ContractCopy.activityEmptyBody)
                )
            }
        }
        .safeAreaBar(edge: .top) { folderFilter }
        .navigationTitle(ContractCopy.shellPageActivity)
        .navigationSubtitle(subtitle)
        .toolbar { controls }
        .changeSheet(picked: $picked, in: feed.events, showsFolder: true)
        // A filter change drops the pick, since the new filter may hide it.
        .onChange(of: activity.folder) { _, _ in picked = nil }
        // Rows name the other devices that made a change.
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }

    /// The groups under their day's heading.
    private var days: some View {
        let activity = model.activity
        let groups = ActivityGrouping.groups(activity.feed.events, thisDevice: model.devices.thisDeviceId)
        return ForEach(ActivityGrouping.days(groups, now: model.tick.now), id: \.title) { day in
            Section(day.title) {
                ForEach(day.groups) { group in
                    ChangeGroupRows(group: group, showsFolder: activity.folder == nil, picked: picked) { picked = $0 }
                }
            }
        }
    }

    /// Live, or paused with " · N new" once something arrived.
    private var subtitle: String {
        let activity = model.activity
        guard activity.paused else { return ContractCopy.activitySubtitleLive }
        return activity.pendingCount > 0
            ? fillCopy(ContractCopy.activityPausedNew, ["count": "\(activity.pendingCount)"])
            : ContractCopy.activityPaused
    }

    @ToolbarContentBuilder
    private var controls: some ToolbarContent {
        let activity = model.activity
        ToolbarItemGroup(placement: .primaryAction) {
            Button(
                activity.paused ? ContractCopy.activityResume : ContractCopy.activityPause,
                systemImage: (activity.paused ? IconName.play : .pause).systemName
            ) {
                activity.togglePaused()
            }
            .accessibilityHint(activity.paused ? ContractCopy.activityResumeHelp : ContractCopy.activityPauseHelp)
            Button(ContractCopy.activityClear, systemImage: IconName.trash.systemName) {
                Task { await activity.clear() }
            }
            .disabled(activity.feed.events.isEmpty || activity.clearing)
            .accessibilityHint(activity.folder.map {
                fillCopy(ContractCopy.activityClearFolderHelp, ["name": model.config.name(of: $0)])
            } ?? ContractCopy.activityClearHelp)
        }
    }

    /// "All folders", then each folder by name.
    private var folderFilter: some View {
        let activity = model.activity
        return FilterChips {
            FilterChip(label: ContractCopy.activityAllFolders, selected: activity.folder == nil) {
                activity.show(folder: nil)
            }
            ForEach(model.config.folders, id: \.id) { folder in
                FilterChip(label: model.config.name(of: folder.id), selected: activity.folder == folder.id) {
                    activity.show(folder: folder.id)
                }
            }
        }
    }
}
