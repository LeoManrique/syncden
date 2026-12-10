import SwiftUI
import SyncdenKit

/// A folder page's Changes tab: the folder's latest changes as grouped
/// sentences, the picked change's details beside them, and a link to the
/// Activity page. Opens the changes store on its folder and closes it on exit.
struct FolderChanges: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo
    @State private var selection: String?

    var body: some View {
        let feed = model.changes.feed
        VStack(alignment: .leading, spacing: 10) {
            if feed.folder != folder.id || !feed.loaded {
                FeedPlaceholder(feed: feed)
            } else {
                let (shown, more) = ActivityGrouping.latest(feed.events, thisDevice: model.devices.thisDeviceId)
                if shown.isEmpty {
                    EmptyState(icon: .activity, title: ContractCopy.activityChangesEmptyTitle,
                               description: ContractCopy.activityChangesEmptyBody)
                        .card(tokens)
                } else {
                    ChangeSplit(events: shown.flatMap(\.events), selection: $selection, showsFolder: false) {
                        ScrollView {
                            ChangeList(groups: shown, place: .folderPage, selection: $selection)
                        }
                    }
                    .frame(height: ContractLayout.fileBrowserHeight)
                }
                if more {
                    LinkButton(ContractCopy.activitySeeAll) { model.showActivity(folder: folder.id) }
                        .padding(.leading, 4)
                }
            }
        }
        .task { await model.changes.open(folder.id) }
        .onDisappear { model.changes.close(folder.id) }
    }
}
