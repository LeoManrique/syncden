import SwiftUI
import SyncdenKit

/// A folder's page, pushed over Home by its row: the header with Pause or
/// Resume and Open in Finder, over the Files, Changes and Options tabs. The
/// selected tab is the navigator's.
struct FolderPage: View {
    @Environment(AppModel.self) private var model
    let folderId: String

    var body: some View {
        @Bindable var nav = model.nav
        if let folder = model.config.folders.first(where: { $0.id == folderId }) {
            VStack(alignment: .leading, spacing: 20) {
                FolderHeader(folder: folder)
                SegmentedPicker(FolderTab.allCases, selection: $nav.folderTab) { $0.title }
                    .frame(maxWidth: ContractLayout.folderTabsWidth)
                switch nav.folderTab {
                case .files:
                    FileBrowser(scope: .folder(folder.id)).frame(height: ContractLayout.fileBrowserHeight)
                case .changes: FolderChanges(folder: folder)
                case .options: FolderOptions(folder: folder)
                }
            }
            // The Options tab lists the folder's devices, and the delete's
            // question counts them.
            .onAppear { model.devices.watch() }
            .onDisappear { model.devices.unwatch() }
        }
    }
}

/// The folder's name, its state with its files and size, and where it lives,
/// with the two everyday actions. A failed Pause or Resume shows under it, and
/// so does a folder that needs something: a watch that only scans or can't
/// watch at all, files that keep failing, files too large for the plan.
private struct FolderHeader: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let folder: FolderInfo

    var body: some View {
        let mark = model.folderMark(folder.id)
        let watch = model.watchStatus.watch(for: folder.id)
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 16) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(folder.name)
                        .font(.system(size: 21, weight: .semibold))
                        .foregroundStyle(tokens.textPrimary)
                        .lineLimit(1).truncationMode(.middle)
                        .help(folder.name)
                    HStack(spacing: 6) {
                        FolderStateLabel(mark: mark)
                        if let size = FolderCopy.sizeLine(model.summary.byFolder[folder.id]) {
                            Text("·").foregroundStyle(tokens.textFaint)
                            Text(size).lineLimit(1)
                        }
                    }
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.textMuted)
                    Text(folder.path)
                        .font(.system(size: Metrics.fontCaption))
                        .foregroundStyle(tokens.textFaint)
                        .lineLimit(1).truncationMode(.middle)
                        .textSelection(.enabled)
                        .help(folder.path)
                }
                Spacer(minLength: 0)
                actions(paused: watch?.status == "paused")
            }
            if let error = model.config.mutationErrors[.folder(folder.id)] { InlineError(message: error) }
            if let explanation = WatchStatusCopy.explanation(status: watch?.status, reason: watch?.reason) {
                InlineBanner(kind: FolderCopy.onlyScans(watch?.status) ? .warning : .error, icon: .alert, message: explanation)
            }
            if mark.isStuckRows {
                let rows = model.queue.rows(of: folder.id)
                if rows.retrying > 0 {
                    stuckBanner(kind: .error, message: FolderCopy.failedLine(rows.retrying))
                }
                if rows.tooLarge > 0 {
                    stuckBanner(kind: .warning, message: FolderCopy.tooLargeLine(rows.tooLarge))
                }
            }
        }
    }

    /// Files that keep failing or wait for a larger plan, with the way to
    /// them in Sync details.
    private func stuckBanner(kind: BannerKind, message: String) -> some View {
        InlineBanner(
            kind: kind, icon: .alert, message: message,
            trailing: { LinkButton(ContractCopy.folderPageShow) { model.nav.push(.syncDetails) } }
        )
    }

    /// Resume in the accent, since it is the way out; off while the
    /// folder's Pause or Resume is out.
    private func actions(paused: Bool) -> some View {
        let busy = model.config.isBusy(.folder(folder.id))
        return HStack(spacing: 8) {
            if paused {
                Button {
                    Task { await model.config.setPaused([folder.id], false) }
                } label: {
                    IconLabel(ContractCopy.homeResume, icon: .play)
                }
                .buttonStyle(PrimaryButtonStyle(disabled: busy))
                .disabled(busy)
            } else {
                Button {
                    Task { await model.config.setPaused([folder.id], true) }
                } label: {
                    IconLabel(ContractCopy.foldersPause, icon: .pause)
                }
                .buttonStyle(SecondaryButtonStyle())
                .disabled(busy)
            }
            Button { openInFinder(folder) } label: {
                IconLabel(ContractCopy.foldersOpenInFinder, icon: .external)
            }
            .buttonStyle(SecondaryButtonStyle())
        }
        .fixedSize()
    }
}
