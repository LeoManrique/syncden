import AppKit
import SwiftUI
import SyncdenKit

/// App root: applies the active tokens to the environment and shows the one
/// screen the gating precedence picks.
struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ZStack {
            model.tokens.bgPrimary.ignoresSafeArea()
            screen
        }
        .environment(\.tokens, model.tokens)
        .preferredColorScheme(model.theme.current == .light ? .light : .dark)
        .task { model.start() }
        // The next account starts on Home, not on the page the last one
        // signed out from.
        .onChange(of: model.notOnboarded) { _, signedOut in
            if signedOut { model.nav.go(.home) }
        }
    }

    @ViewBuilder
    private var screen: some View {
        switch model.rootScreen {
        case let .daemonUnavailable(detail):
            ErrorGate(
                title: ContractCopy.gatesServiceTitle,
                message: ContractCopy.gatesServiceBody,
                detail: detail,
                retry: { model.retryDaemonConnection() }
            )
        case let .loading(label):
            LoadingGate(label: label)
        case let .configError(error):
            ErrorGate(
                title: ContractCopy.gatesConfigTitle,
                message: ContractCopy.gatesConfigBody,
                detail: error,
                retry: { model.config.retryInitialLoad() }
            )
        case .signIn:
            LoginScreen()
        case .shell:
            MainShell()
        }
    }
}

/// The authenticated two-region shell: the sidebar, and the content column
/// with the current page. A pushed page has a back link over it. While a sheet is up, the shell behind it takes no
/// clicks and is hidden from accessibility.
struct MainShell: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        let sheetUp = model.nav.sheet != nil
        ZStack {
            shell
                .allowsHitTesting(!sheetUp)
                .accessibilityHidden(sheetUp)
            SheetHost()
        }
    }

    private var shell: some View {
        HStack(spacing: 0) {
            Sidebar()
            page
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(tokens.bgPrimary)
        }
    }

    /// Every page sits in a page column.
    @ViewBuilder
    private var page: some View {
        switch model.nav.page {
        case .home: PageColumn { HomeView() }
        // Its browser fills the window's height, beside the picked file's
        // details.
        case .files: PageColumn(scrolls: false) { FilesView() }
        // Its list scrolls under its header, beside the picked change's details.
        case .activity: PageColumn(scrolls: false) { ActivityView() }
        case .account: PageColumn { AccountView() }
        case .settings: PageColumn { SettingsView() }
        case .syncDetails:
            PageColumn {
                BackLink()
                SyncDetailsView()
            }
        case let .folder(id):
            PageColumn {
                BackLink()
                // One identity per folder, so no tab state outlives its folder.
                FolderPage(folderId: id).id(id)
            }
        }
    }
}

/// "‹ Home" over a pushed page: back to the page it was opened from.
private struct BackLink: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    /// A folder's page goes by its folder's name, which only the config knows.
    private var parentTitle: String {
        if case let .folder(id) = model.nav.parent { return model.config.name(of: id) }
        return model.nav.parent.title
    }

    var body: some View {
        Button { model.nav.pop() } label: {
            HStack(spacing: 4) {
                Icon(name: .chevronLeft, size: 10)
                Text(parentTitle)
            }
            .font(.system(size: Metrics.fontLabel, weight: .medium))
            .foregroundStyle(tokens.textSecondary)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// A page's column: padded, its sections stacked, and no wider than the
/// contract's `pageWidth`, centred in a wider window. It scrolls as a whole,
/// unless the page scrolls a part of itself (`scrolls: false`) and fills the
/// window's height instead.
struct PageColumn<Content: View>: View {
    var scrolls = true
    @ViewBuilder var content: () -> Content

    var body: some View {
        Group {
            if scrolls {
                ScrollView {
                    column.padding(.bottom, Metrics.pagePadding)
                }
            } else {
                column
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private var column: some View {
        VStack(alignment: .leading, spacing: Metrics.stackSpacing) { content() }
            .padding(Metrics.pagePadding)
            .frame(maxWidth: ContractLayout.pageWidth, maxHeight: scrolls ? nil : .infinity, alignment: .topLeading)
            .frame(maxWidth: .infinity)
    }
}

/// The contract's install one-liner as a wrapping code chip, which one click
/// selects whole for a manual copy. Settings and the sign-in screen's update
/// notice show it.
struct InstallCommand: View {
    @Environment(\.tokens) private var tokens

    var body: some View {
        SelectAllText(
            text: ContractPolicy.installCommand,
            font: .monospacedSystemFont(ofSize: Metrics.fontLabel, weight: .regular),
            color: NSColor(tokens.textMuted),
            tooltip: ContractCopy.shellSelectToCopyHelp,
            wraps: true
        )
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(tokens.bgPrimary)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusChip, style: .continuous))
    }
}
