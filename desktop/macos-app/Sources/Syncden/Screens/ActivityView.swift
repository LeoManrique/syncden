import SwiftUI
import SyncdenKit

/// The Activity page: the live changes of every folder, or of the filtered
/// one, grouped under their day, newest first, with the picked change's
/// details beside them. Pause freezes the list; Clear empties what it shows.
struct ActivityView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    @State private var selection: String?

    var body: some View {
        let activity = model.activity
        let feed = activity.feed
        VStack(alignment: .leading, spacing: Metrics.stackSpacing) {
            SectionHeader(
                icon: .activity,
                title: ContractCopy.shellPageActivity,
                subtitle: activity.paused ? ContractCopy.activityPaused : ContractCopy.activitySubtitleLive
            ) { controls }
            if let error = activity.clearError { InlineError(message: error) }
            VStack(alignment: .leading, spacing: 10) {
                folderFilter
                if activity.paused { pausedLine }
                if !feed.loaded {
                    FeedPlaceholder(feed: feed)
                } else if feed.events.isEmpty {
                    EmptyState(icon: .activity, title: ContractCopy.activityEmptyTitle,
                               description: ContractCopy.activityEmptyBody)
                        .card(tokens)
                } else {
                    ChangeSplit(events: feed.events, selection: $selection, showsFolder: true) {
                        ScrollView { days }
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .top)
        }
        // A filter change drops the pick, since the new filter may hide it.
        .onChange(of: activity.folder) { _, _ in selection = nil }
        // Rows name the other devices that made a change.
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }

    /// The groups under their day's heading.
    private var days: some View {
        let activity = model.activity
        let groups = ActivityGrouping.groups(activity.feed.events, thisDevice: model.devices.thisDeviceId)
        return VStack(alignment: .leading, spacing: 10) {
            ForEach(ActivityGrouping.days(groups, now: model.tick.now), id: \.title) { day in
                Text(day.title)
                    .font(.system(size: Metrics.fontLabel, weight: .medium))
                    .foregroundStyle(tokens.textMuted)
                    .padding(.leading, 4).padding(.top, 6)
                ChangeList(groups: day.groups, place: .activity(showsFolder: activity.folder == nil), selection: $selection)
            }
        }
    }

    private var controls: some View {
        let activity = model.activity
        return HStack(spacing: 4) {
            Button { activity.togglePaused() } label: {
                IconLabel(activity.paused ? ContractCopy.activityResume : ContractCopy.activityPause,
                          icon: activity.paused ? .play : .pause)
            }
            .buttonStyle(GhostButtonStyle())
            .help(activity.paused ? ContractCopy.activityResumeHelp : ContractCopy.activityPauseHelp)
            Button { Task { await activity.clear() } } label: {
                IconLabel(ContractCopy.activityClear, icon: .trash)
            }
            .buttonStyle(GhostButtonStyle())
            .disabled(activity.feed.events.isEmpty || activity.clearing)
            .help(activity.folder.map {
                fillCopy(ContractCopy.activityClearFolderHelp, ["name": model.config.name(of: $0)])
            } ?? ContractCopy.activityClearHelp)
        }
    }

    /// "Updates paused", with " · N new" once something arrived.
    private var pausedLine: some View {
        let count = model.activity.pendingCount
        return HStack(spacing: 6) {
            PulseDot(color: tokens.statusWarning)
            Text(count > 0 ? fillCopy(ContractCopy.activityPausedNew, ["count": "\(count)"]) : ContractCopy.activityPaused)
        }
        .font(.system(size: Metrics.fontLabel))
        .foregroundStyle(tokens.statusWarning)
        .padding(.leading, 4)
    }

    private var folderFilter: some View {
        let activity = model.activity
        return ScrollView(.horizontal) {
            HStack(spacing: 6) {
                FilterChip(label: ContractCopy.activityAllFolders, selected: activity.folder == nil) {
                    activity.show(folder: nil)
                }
                ForEach(model.config.folders, id: \.id) { folder in
                    FilterChip(label: folder.name, selected: activity.folder == folder.id) {
                        activity.show(folder: folder.id)
                    }
                }
            }
        }
        .scrollIndicators(.never)
    }
}
