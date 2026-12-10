import SwiftUI
import SyncdenKit

/// The signed-in app: the tab bar over each tab's own stack. The Home tab
/// carries a badge while an error needs the user; warnings and work show on
/// Home's card, as iOS keeps the red badge for what is critical.
struct ShellView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        TabView(selection: model.nav.selection) {
            Tab(ContractCopy.shellPageHome, systemImage: IconName.home.systemName, value: AppTab.home) {
                TabStack(tab: .home) { HomeView() }
            }
            .badge(model.status.dot == .error ? Text(PhoneCopy.errorBadge) : nil)
            Tab(ContractCopy.shellPageFiles, systemImage: IconName.file.systemName, value: AppTab.files) {
                TabStack(tab: .files) { FilesPage().noticeBanner() }
            }
            Tab(ContractCopy.shellPageActivity, systemImage: IconName.activity.systemName, value: AppTab.activity) {
                TabStack(tab: .activity) { ActivityPage().noticeBanner() }
            }
            Tab(ContractCopy.shellPageAccount, systemImage: "person.crop.circle", value: AppTab.account) {
                TabStack(tab: .account) { AccountView().noticeBanner() }
            }
        }
    }
}

/// One tab's navigation stack: its root, and every page it can push, each
/// with the app-wide notice over it.
private struct TabStack<Root: View>: View {
    @Environment(AppModel.self) private var model
    let tab: AppTab
    @ViewBuilder let root: () -> Root

    var body: some View {
        NavigationStack(path: model.nav.path(tab)) {
            root().navigationDestination(for: Route.self) { route in
                page(route).noticeBanner()
            }
        }
    }

    @ViewBuilder
    private func page(_ route: Route) -> some View {
        switch route {
        case let .folder(id): FolderPage(id: id)
        case let .folderOptions(id): FolderOptionsPage(id: id)
        case let .folderRules(id): RulesPage(folderId: id)
        case .globalRules: RulesPage(folderId: nil)
        case .addFolder: AddFolderView()
        case .syncDetails: SyncDetailsPage()
        case .devices: DevicesPage()
        case .settings: SettingsPage()
        }
    }
}
