import SwiftUI
import SyncdenKit

/// The left navigation rail: the brand with the status
/// line, the places (Home, Files and Activity), and at the foot the storage
/// meter and the account row with the Settings gear.
struct Sidebar: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    private var nav: Navigator { model.nav }

    var body: some View {
        VStack(spacing: 0) {
            brand
            divider
            ScrollView {
                VStack(spacing: 2) {
                    item(.home)
                    item(.files)
                    item(.activity)
                }
                .padding(8)
            }
            storage
            divider
            account
        }
        .frame(width: ContractLayout.sidebarWidth)
        .frame(maxHeight: .infinity)
        .background(tokens.bgSecondary)
        .overlay(alignment: .trailing) {
            Rectangle().fill(tokens.surfaceBorder).frame(width: 1)
        }
    }

    private var divider: some View {
        Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
    }

    // MARK: Brand

    /// The mark, the name and the status line: the top issue in a few words,
    /// or what the app is doing. A click goes Home.
    private var brand: some View {
        let line = model.statusLine
        return Button { nav.go(.home) } label: {
            HStack(spacing: 10) {
                BrandMark()

                VStack(alignment: .leading, spacing: 2) {
                    Text("Syncden").font(.system(size: 14, weight: .semibold)).foregroundStyle(tokens.textPrimary)
                    HStack(alignment: .top, spacing: 5) {
                        ToneMark(tone: line.tone).padding(.top, line.tone == .busy ? 2 : 4)
                        Text(line.text)
                            .font(.system(size: Metrics.fontCaption))
                            .foregroundStyle(lineTextColor(line.tone))
                            .lineLimit(2)
                            .truncationMode(.tail)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(ContractCopy.shellBrandHelp)
    }

    /// An issue or work in progress reads in its colour; a calm line is muted
    /// beside its dot.
    private func lineTextColor(_ tone: StatusTone) -> Color {
        switch tone {
        case .error, .warning, .busy: return tokens[keyPath: tone.color]
        case .fine, .quiet: return tokens.textMuted
        }
    }

    // MARK: Places

    private func item(_ page: Page) -> some View {
        let active = nav.section == page
        return Button { nav.go(page) } label: {
            HStack(spacing: 8) {
                Icon(name: page.icon, size: 15).frame(width: 18)
                Text(page.title).font(.system(size: 14, weight: active ? .medium : .regular))
                Spacer()
            }
            .foregroundStyle(active ? tokens.accentPrimary : tokens.textSecondary)
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(active ? tokens.accentSubtle : .clear)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    // MARK: Storage

    /// How full the plan is, the most asked billing question. Left out until
    /// billing has loaded; a click opens Account, where the plan and Manage
    /// plan are.
    @ViewBuilder
    private var storage: some View {
        let billing = model.billing
        if let me = billing.me {
            Button { nav.go(.account) } label: {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(ContractCopy.shellStorageLabel)
                            .font(.system(size: Metrics.fontCaption, weight: .medium))
                            .foregroundStyle(tokens.textSecondary)
                        Spacer()
                        Text(fillCopy(ContractCopy.shellStoragePlan, ["plan": planTitle(name: me.plan_name, id: me.plan_id)]))
                            .font(.system(size: Metrics.fontCaption))
                            .foregroundStyle(tokens.textMuted)
                            .lineLimit(1)
                    }
                    ProgressBar(percent: billing.storagePercent, warning: billing.storageWarning)
                    Text(fillCopy(ContractCopy.shellStorageUsed, [
                        "used": formatSize(me.storage_bytes_used),
                        "quota": formatSize(me.storage_bytes_quota),
                    ]))
                    .font(.system(size: Metrics.fontCaption).monospacedDigit())
                    .foregroundStyle(billing.storageWarning ? tokens.statusWarning : tokens.textMuted)
                }
                .padding(12)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(ContractCopy.shellStorageHelp)
        }
    }

    // MARK: Account

    /// Who is signed in (a click opens Account) and the Settings gear, which
    /// ⌘, toggles too.
    private var account: some View {
        let accountActive = nav.section == .account
        let settingsActive = nav.section == .settings
        return HStack(spacing: 4) {
            Button { nav.go(.account) } label: {
                HStack(spacing: 8) {
                    Icon(name: Page.account.icon, size: 22)
                        .foregroundStyle(accountActive ? tokens.accentPrimary : tokens.textMuted)
                    Text(accountLabel)
                        .font(.system(size: Metrics.fontLabel, weight: accountActive ? .medium : .regular))
                        .foregroundStyle(accountActive ? tokens.accentPrimary : tokens.textSecondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 6).padding(.vertical, 5)
                .background(accountActive ? tokens.accentSubtle : .clear)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(ContractCopy.shellAccountHelp)
            .accessibilityAddTraits(accountActive ? .isSelected : [])

            Button { nav.toggleSettings() } label: {
                Icon(name: Page.settings.icon, size: 15)
                    .foregroundStyle(settingsActive ? tokens.accentPrimary : tokens.textMuted)
                    .frame(width: 30, height: 30)
                    .background(settingsActive ? tokens.accentSubtle : .clear)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("\(Page.settings.title)  ⌘,")
            .accessibilityLabel(Page.settings.title)
            .accessibilityAddTraits(settingsActive ? .isSelected : [])
        }
        .padding(.horizontal, 6).padding(.vertical, 8)
    }

    /// The signed-in email, or the page's name when the relay sent none.
    private var accountLabel: String {
        if let email = model.relay.status?.user_email, !email.isEmpty { return email }
        return Page.account.title
    }
}
