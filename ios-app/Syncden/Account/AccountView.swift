import SwiftUI
import SyncdenKit

/// The Account tab: who is signed in, the plan and its usage with Manage
/// plan, the way to the account's devices, and Sign Out.
struct AccountView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        List {
            ProfileSection()
            PlanSection()
            Section {
                NavigationLink(value: Route.devices) {
                    PageRow(
                        title: ContractCopy.accountDevices,
                        detail: model.devices.known ? joinNames(model.devices.devices.map(model.devices.name)) : nil
                    )
                }
                NavigationLink(value: Route.settings) {
                    PageRow(title: ContractCopy.shellPageSettings, detail: PhoneCopy.settingsRowDetail)
                }
            }
            SignOutSection()
        }
        .navigationTitle(ContractCopy.shellPageAccount)
    }
}

/// A row to a page: its title over what it holds.
private struct PageRow: View {
    let title: String
    let detail: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
            if let detail {
                Text(detail).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
            }
        }
    }
}

/// The signed-in email and how it signed in.
private struct ProfileSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let email = model.relay.status?.user_email ?? ""
        Section {
            HStack(spacing: 14) {
                Image(systemName: IconName.account.systemName)
                    .font(.system(size: 36))
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 3) {
                    Text(email)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                    Text(ContractCopy.shellSignedInWithGoogle)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }
}

/// The plan, its storage and device meters, its largest file, and Manage
/// plan to the web dashboard, where plans are compared, bought and managed.
/// Before the plan's first read it says it is loading, or why it failed.
private struct PlanSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var linkError: String?

    var body: some View {
        let billing = model.billing
        Section {
            if let me = billing.me {
                plan(me, billing)
            } else if let error = billing.error, !billing.loading {
                VStack(alignment: .leading, spacing: 4) {
                    Text(ContractCopy.accountPlanFailed).foregroundStyle(.red)
                    Text(error).font(.footnote).foregroundStyle(.secondary)
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView()
                    Text(ContractCopy.accountPlanLoading).foregroundStyle(.secondary)
                }
            }
        } header: {
            Text(ContractCopy.accountPlanTitle)
        } footer: {
            Text(ContractCopy.accountPlanSubtitle)
        }
    }

    @ViewBuilder
    private func plan(_ me: BillingMeResponse, _ billing: BillingStore) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text(planTitle(name: me.plan_name, id: me.plan_id)).font(.title2.weight(.semibold))
                Spacer()
                // A subscription in any state but active.
                if let status = me.subscription_status, !status.isEmpty, status != "active" {
                    Text(status).font(.footnote.weight(.medium)).foregroundStyle(.orange)
                }
            }
            if let days = billing.trialDaysLeft {
                Text(fillCopy(ContractCopy.accountTrialEnds, ["days": pluralize(days, "day")]))
                    .font(.footnote)
                    .foregroundStyle(.orange)
            }
        }
        UsageMeter(
            title: ContractCopy.accountStorage,
            used: formatSize(me.storage_bytes_used), quota: formatSize(me.storage_bytes_quota),
            percent: billing.storagePercent, warning: billing.storageWarning
        )
        UsageMeter(
            title: ContractCopy.accountDevices,
            used: "\(me.devices_used)", quota: "\(me.devices_quota)",
            percent: billing.devicesPercent, warning: false
        )
        LabeledContent(
            ContractCopy.accountMaxFileSize,
            value: me.max_file_size > 0 ? formatSize(me.max_file_size) : ContractCopy.accountNoFileSizeLimit
        )
        Button(ContractCopy.accountManagePlan, systemImage: IconName.external.systemName) {
            linkError = nil
            openURL.dashboard(model.dashboardPage(.plan)) { linkError = $0 }
        }
        if let linkError {
            Text(linkError).font(.footnote).foregroundStyle(.red)
        }
    }
}

/// A labelled usage bar: "Storage", "284.9 MB / 2 GB", then the bar. The
/// figures turn the warning colour with the bar.
private struct UsageMeter: View {
    let title: String
    let used: String
    let quota: String
    let percent: Double
    let warning: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            LabeledContent(title) {
                Text(fillCopy(ContractCopy.accountUsage, ["used": used, "quota": quota]))
                    .monospacedDigit()
                    .foregroundStyle(warning ? .orange : .secondary)
            }
            ProgressView(value: percent, total: 100).tint(warning ? .orange : .accentColor)
        }
    }
}

/// Sign Out. A refused sign-out leaves the user signed in and says why.
private struct SignOutSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let relay = model.relay
        Section {
            Button(relay.signingOut ? PhoneCopy.signingOut : ContractCopy.accountSignOut, role: .destructive) {
                Task { await relay.signOut() }
            }
            .disabled(relay.signingOut)
            if let error = relay.signOutError {
                Text(error).font(.footnote).foregroundStyle(.red)
            }
        }
    }
}
