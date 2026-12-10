import SwiftUI
import SyncdenKit

/// Home's status card: the most urgent issue, or the one picked from the
/// "Also" line, or what the app is doing, with the issue's action, a progress
/// bar while files move, the facts line and the other issues.
struct StatusCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var linkError: String?

    var body: some View {
        let status = model.status
        let issues = status.issues
        let focus = status.focused(picked: model.nav.focusedIssue)
        let others = issues.filter { $0.id != focus?.id }
        let content = status.card(focus)
        Section {
            HStack(alignment: .top, spacing: 14) {
                Image(systemName: content.icon.systemName)
                    .font(.title2)
                    .foregroundStyle(content.tone.color)
                    .frame(width: 32)
                    .symbolEffect(.rotate, isActive: content.tone == .busy)
                explanation(content)
            }
            if let action = content.action {
                VStack(alignment: .leading, spacing: 6) {
                    Button(action.label) { perform(action) }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .frame(maxWidth: .infinity)
                        .disabled(busy(action))
                    ForEach(errors(action), id: \.self) { error in
                        Text(error).font(.footnote).foregroundStyle(.red)
                    }
                }
            }
            if content.showsProgress {
                HStack(spacing: 12) {
                    ProgressView().progressViewStyle(.linear)
                    Button(ContractCopy.homeDetails) { model.nav.push(.syncDetails) }
                        .font(.footnote)
                }
            }
            if content.showsFacts || !others.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    if content.showsFacts {
                        Text(status.facts.joined(separator: " · "))
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    if !others.isEmpty { also(others, status) }
                }
            }
        }
        // A picked issue that has cleared loses the focus, so a later issue
        // of the same kind does not take the card over a more urgent one.
        .onChange(of: issues.map(\.id), initial: true) { _, ids in
            if let picked = model.nav.focusedIssue, !ids.contains(picked) {
                model.nav.focusedIssue = nil
            }
        }
    }

    private func explanation(_ content: StatusCardContent) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(content.title).font(.title3.weight(.semibold))
            Text(content.body).foregroundStyle(.secondary)
            if let detail = content.detail {
                Text(detail)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
            ForEach(content.notes, id: \.self) { note in
                Text(note).font(.footnote).foregroundStyle(.secondary)
            }
            if let linkError {
                Text(linkError).font(.footnote).foregroundStyle(.red)
            }
        }
    }

    /// "Also: 1 file couldn't sync · tesis paused", each one a tap from the
    /// card.
    private func also(_ others: [Issue], _ status: StatusBoard) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                Text(ContractCopy.homeAlso).foregroundStyle(.secondary)
                ForEach(Array(others.enumerated()), id: \.element.id) { index, other in
                    if index > 0 { Text("·").foregroundStyle(.secondary) }
                    Button(status.short(other)) { model.nav.focusedIssue = other.id }
                        .buttonStyle(.borderless)
                }
            }
            .font(.footnote)
        }
    }

    private func busy(_ action: IssueAction) -> Bool {
        switch action {
        case .signInAgain: model.relay.signingOut
        case let .resume(ids): ids.contains { model.config.isBusy(.folder($0)) }
        case .openConfigFile, .relaunch, .manageDevices, .managePlan, .showConnection, .showFiles, .showFolder: false
        }
    }

    /// The failures of the request the action sent: a sign-out's, or each
    /// folder's resume.
    private func errors(_ action: IssueAction) -> [String] {
        switch action {
        case .signInAgain:
            model.relay.signOutError.map { [$0] } ?? []
        case let .resume(ids):
            ids.compactMap { model.config.mutationErrors[.folder($0)] }
        case .openConfigFile, .relaunch, .manageDevices, .managePlan, .showConnection, .showFiles, .showFolder:
            []
        }
    }

    private func perform(_ action: IssueAction) {
        linkError = nil
        switch action {
        case .signInAgain:
            Task { await model.relay.signOut() }
        case .manageDevices:
            openURL.dashboard(model.dashboardPage(.devices)) { linkError = $0 }
        case .managePlan:
            openURL.dashboard(model.dashboardPage(.plan)) { linkError = $0 }
        case .showConnection:
            model.nav.push(.settings)
        case .showFiles:
            model.nav.push(.syncDetails)
        case let .showFolder(id):
            model.nav.push(.folder(id))
        case let .resume(ids):
            Task { await model.config.setPaused(ids, false) }
        case .openConfigFile, .relaunch:
            // The phone's board never offers them.
            break
        }
    }
}
