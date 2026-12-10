import SwiftUI
import SyncdenKit

/// The first screen: the status card, the folder list,
/// and the update line at the foot.
struct HomeView: View {
    var body: some View {
        StatusCard()
        FolderList()
        UpdateLine()
    }
}

// MARK: - Status card

/// What needs the user, or what the app is doing, in one box that keeps its
/// place in every state. An issue gets its fixing action at the top right,
/// with a second way out under it when it has one; the other issues wait in the "Also" line, each a click from
/// taking the card. Under the divider, the facts line counts what syncs.
private struct StatusCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        let issues = model.issues
        let focus = model.focusedIssue
        let others = issues.filter { $0.id != focus?.id }
        let content = model.statusCard(focus)
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top, spacing: 16) {
                StatusGlyph(icon: content.icon, tone: content.tone)
                explanation(content).padding(.top, 2)
                Spacer(minLength: 12)
                if let action = content.action {
                    actionColumn(action, secondary: content.secondaryAction)
                }
            }
            if content.showsProgress {
                HStack(spacing: 12) {
                    IndeterminateBar().frame(maxWidth: 240)
                    LinkButton(ContractCopy.homeDetails, color: \.textSecondary) { model.nav.push(.syncDetails) }
                    Spacer(minLength: 0)
                }
                .padding(.leading, 64)
            }
            if content.showsFacts || !others.isEmpty {
                Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
                VStack(alignment: .leading, spacing: 8) {
                    if content.showsFacts { FactsLine() }
                    if !others.isEmpty { alsoLine(others) }
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(tokens, border: border(content.tone))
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
            Text(content.title)
                .font(.system(size: 21, weight: .semibold))
                .foregroundStyle(tokens.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Text(content.body)
                .font(.system(size: Metrics.fontBody))
                .foregroundStyle(tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            if let detail = content.detail {
                Text(detail)
                    .font(.system(size: Metrics.fontCaption, design: .monospaced))
                    .foregroundStyle(tokens.textMuted)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            ForEach(content.notes, id: \.self) { note in
                Text(note)
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// The button, a second way out under it when the issue has one, and
    /// under them the failure of the request the main one sent: a
    /// sign-out's, or each folder's resume. A native open's refusal is
    /// logged, not shown.
    private func actionColumn(_ action: IssueAction, secondary: IssueAction?) -> some View {
        VStack(alignment: .trailing, spacing: 8) {
            Button(action.label) { perform(action) }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(busy(action))
                .fixedSize()
            if let secondary {
                Button(secondary.label) { perform(secondary) }
                    .buttonStyle(SecondaryButtonStyle())
                    .disabled(busy(secondary))
                    .fixedSize()
            }
            ForEach(errors(action)) { error in
                InlineError(message: error.message).frame(maxWidth: 280, alignment: .trailing)
            }
        }
    }

    /// The other issues, ranked, each one click from taking the card.
    private func alsoLine(_ others: [Issue]) -> some View {
        FlowLayout(spacing: 6) {
            Text(ContractCopy.homeAlso).foregroundStyle(tokens.textFaint)
            ForEach(Array(others.enumerated()), id: \.element.id) { index, other in
                HStack(spacing: 6) {
                    if index > 0 { Text("·").foregroundStyle(tokens.textFaint) }
                    LinkButton(model.short(other), color: \.textSecondary) { model.nav.focusedIssue = other.id }
                }
            }
        }
        .font(.system(size: Metrics.fontLabel))
    }

    /// A problem tints the border; the calm states keep the plain card.
    private func border(_ tone: StatusTone) -> Color? {
        switch tone {
        case .error, .warning: return tokens[keyPath: tone.color].opacity(0.35)
        case .busy, .fine, .quiet: return nil
        }
    }

    private func busy(_ action: IssueAction) -> Bool {
        switch action {
        case .relaunch: return model.relaunching
        case .signInAgain: return model.relay.signingOut
        case let .resume(ids): return ids.contains { model.config.isBusy(.folder($0)) }
        case .openConfigFile, .manageDevices, .managePlan, .showConnection, .showFiles, .showFolder: return false
        }
    }

    /// A failure under the button, keyed by what failed: two folders can
    /// fail with the same words.
    private struct ActionError: Identifiable {
        let id: String
        let message: String
    }

    private func errors(_ action: IssueAction) -> [ActionError] {
        switch action {
        case .signInAgain:
            return model.relay.signOutError.map { [ActionError(id: "signOut", message: $0)] } ?? []
        case let .resume(ids):
            return ids.compactMap { id in
                model.config.mutationErrors[.folder(id)].map { ActionError(id: id, message: $0) }
            }
        case .openConfigFile, .relaunch, .manageDevices, .managePlan, .showConnection, .showFiles, .showFolder:
            return []
        }
    }

    private func perform(_ action: IssueAction) {
        switch action {
        case let .openConfigFile(path):
            Task {
                do { try await Native.openFile(path) }
                catch { Log.warn("open damaged config file: \(error)") }
            }
        case .relaunch:
            Task { await model.relaunch() }
        case .signInAgain:
            Task { await model.relay.signOut() }
        case .manageDevices:
            Task {
                do { try await model.client.openWebDashboard(.devices) }
                catch { Log.warn("manage devices: \(error)") }
            }
        case .managePlan:
            Task {
                do { try await model.client.openWebDashboard(.plan) }
                catch { Log.warn("manage plan: \(error)") }
            }
        case .showConnection:
            model.nav.go(.settings)
        case .showFiles:
            model.nav.push(.syncDetails)
        case let .showFolder(id):
            model.nav.openFolder(id)
        case let .resume(ids):
            Task { await model.config.setPaused(ids, false) }
        }
    }
}

/// "4 folders · 319 files · 283.5 MB": the configured folders, and every
/// folder's files and bytes once the summary has them.
private struct FactsLine: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        FlowLayout(spacing: 6) {
            ForEach(Array(parts.enumerated()), id: \.offset) { index, part in
                HStack(spacing: 6) {
                    if index > 0 { Text("·").foregroundStyle(tokens.textFaint) }
                    Text(part).foregroundStyle(tokens.textMuted)
                }
            }
        }
        .font(.system(size: Metrics.fontCaption).monospacedDigit())
    }

    private var parts: [String] { model.status.facts }
}

// MARK: - Update

/// A newer version, said once at the foot of Home and dismissible: it is
/// news, not a problem. "How to update" opens Settings, where the install
/// command is.
private struct UpdateLine: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        if let info = model.update.info, model.update.showsNotice {
            HStack(spacing: 8) {
                Icon(name: .download, size: 11)
                Text(fillCopy(ContractCopy.homeUpdateAvailable, ["version": info.version]))
                LinkButton(ContractCopy.homeHowToUpdate) { model.nav.go(.settings) }
                Button { model.update.dismiss() } label: {
                    Icon(name: .x, size: 9).foregroundStyle(tokens.textFaint).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(ContractCopy.homeDismiss)
            }
            .font(.system(size: Metrics.fontLabel))
            .foregroundStyle(tokens.textMuted)
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
        }
    }
}
