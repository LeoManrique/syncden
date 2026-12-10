import SwiftUI
import SyncdenKit

/// The Account page: who is signed in, with Sign Out; the plan and its usage,
/// with Manage plan to the web dashboard, beside every device of the account.
struct AccountView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        SectionHeader(icon: Page.account.icon, title: Page.account.title, subtitle: ContractCopy.shellAccountSubtitle)
        ProfileCard()
        ColumnsLayout(minColumnWidth: ContractLayout.optionsColumnMinWidth, spacing: Metrics.stackSpacing) {
            PlanUsageCard()
            AccountDevicesCard()
        }
    }
}

/// The signed-in account and Sign Out. A refused sign-out leaves the user
/// signed in and says why under the row; the sign-out itself is the
/// relay store's.
private struct ProfileCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    private var email: String { model.relay.status?.user_email ?? "" }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 14) {
                Icon(name: .account, size: 36).foregroundStyle(tokens.textMuted)
                VStack(alignment: .leading, spacing: 3) {
                    Text(email)
                        .font(.system(size: Metrics.fontBody, weight: .medium))
                        .foregroundStyle(tokens.textPrimary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                        .help(email)
                    HStack(spacing: 6) {
                        Icon(name: .google, size: 11)
                        Text(ContractCopy.shellSignedInWithGoogle)
                            .font(.system(size: Metrics.fontCaption))
                            .foregroundStyle(tokens.textMuted)
                    }
                }
                Spacer(minLength: 8)
                Button {
                    Task { await model.relay.signOut() }
                } label: {
                    IconLabel(ContractCopy.accountSignOut, icon: .logout)
                }
                .buttonStyle(DangerButtonStyle())
                .disabled(model.relay.signingOut)
            }
            if let error = model.relay.signOutError {
                InlineError(message: error)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(tokens)
    }
}

/// The plan, its storage and device meters, its largest file, and Manage
/// plan, which opens the web dashboard's Plan & billing page. Before the
/// plan's first read lands it says it is loading, or why the read failed.
private struct PlanUsageCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    private var billing: BillingStore { model.billing }

    var body: some View {
        CardSection {
            SectionHeader(icon: .card, title: ContractCopy.accountPlanTitle, subtitle: ContractCopy.accountPlanSubtitle) {
                if let me = billing.me { badges(me) }
            }
            if let me = billing.me {
                plan(me)
            } else if let error = billing.error, !billing.loading {
                VStack(alignment: .leading, spacing: 4) {
                    Text(ContractCopy.accountPlanFailed)
                        .font(.system(size: Metrics.fontBody, weight: .medium))
                        .foregroundStyle(tokens.statusError)
                    Text(error).font(.system(size: Metrics.fontLabel)).foregroundStyle(tokens.textMuted)
                }
            } else {
                HStack(spacing: 8) {
                    SpinnerIcon(size: 12).foregroundStyle(tokens.accentPrimary)
                    Text(ContractCopy.accountPlanLoading)
                        .font(.system(size: Metrics.fontLabel))
                        .foregroundStyle(tokens.textMuted)
                }
            }
        }
    }

    /// A subscription in any state but active, then the plan's id.
    private func badges(_ me: BillingMeResponse) -> some View {
        HStack(spacing: 6) {
            if let status = me.subscription_status, !status.isEmpty, status != "active" {
                Badge(text: status, kind: .warning)
            }
            Badge(text: me.plan_id, kind: billing.isPaid ? .success : .neutral)
        }
    }

    @ViewBuilder
    private func plan(_ me: BillingMeResponse) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(planTitle(name: me.plan_name, id: me.plan_id))
                .font(.system(size: 21, weight: .semibold))
                .foregroundStyle(tokens.textPrimary)
            if let days = billing.trialDaysLeft {
                Text(fillCopy(ContractCopy.accountTrialEnds, ["days": pluralize(days, "day")]))
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.statusWarning)
            }
        }
        UsageMeter(
            title: ContractCopy.accountStorage,
            used: formatSize(me.storage_bytes_used), quota: formatSize(me.storage_bytes_quota),
            percent: billing.storagePercent, warning: billing.storageWarning)
        UsageMeter(
            title: ContractCopy.accountDevices,
            used: "\(me.devices_used)", quota: "\(me.devices_quota)",
            percent: billing.devicesPercent, warning: false)
        PlanLine(title: ContractCopy.accountMaxFileSize,
                 value: me.max_file_size > 0 ? formatSize(me.max_file_size) : ContractCopy.accountNoFileSizeLimit)
        Button { managePlan() } label: { IconLabel(ContractCopy.accountManagePlan, icon: .external) }
            .buttonStyle(SecondaryButtonStyle())
            .help(ContractCopy.accountManagePlanHelp)
    }

    private func managePlan() {
        Task {
            do { try await model.client.openWebDashboard(.plan) }
            catch { Log.warn("manage plan: \(error)") }
        }
    }
}

/// A labelled usage bar: "Storage", "284.9 MB / 2 GB", then the bar. The
/// figures turn the warning colour with the bar.
private struct UsageMeter: View {
    @Environment(\.tokens) private var tokens
    let title: String
    let used: String
    let quota: String
    let percent: Double
    let warning: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            PlanLine(title: title, value: fillCopy(ContractCopy.accountUsage, ["used": used, "quota": quota]),
                     warning: warning)
            ProgressBar(percent: percent, warning: warning)
        }
    }
}

/// One of the plan's figures: its name, and its value at the far side.
private struct PlanLine: View {
    @Environment(\.tokens) private var tokens
    let title: String
    let value: String
    var warning = false

    var body: some View {
        HStack {
            Text(title).font(.system(size: Metrics.fontLabel)).foregroundStyle(tokens.textSecondary)
            Spacer()
            Text(value)
                .font(.system(size: Metrics.fontLabel).monospacedDigit())
                .foregroundStyle(warning ? tokens.statusWarning : tokens.textMuted)
        }
    }
}

/// Every device of the account, this one first, each with the folders it
/// syncs; the web dashboard removes one. It keeps the devices poll running
/// while it shows.
private struct AccountDevicesCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    var body: some View {
        let devices = model.devices.devices
        ListCard(icon: .device, title: ContractCopy.accountDevices, subtitle: subtitle) {
            Button { manage() } label: { IconLabel(ContractCopy.accountDevicesManage, icon: .external) }
                .buttonStyle(GhostButtonStyle())
                .help(ContractCopy.accountDevicesManageHelp)
        } content: {
            // Until the list holds this device the relay hasn't answered:
            // say so rather than show a partial list.
            if devices.contains(where: \.this_device) {
                DividedRows(items: devices, id: \.device_id) { DeviceRow(device: $0, showsFolders: true) }
            } else {
                Text(ContractCopy.devicesUnknown)
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.textFaint)
                    .padding(.horizontal, 16).padding(.vertical, 12)
            }
        }
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }

    /// "2 of 3 on your plan", once the plan is read.
    private var subtitle: String? {
        model.billing.me.map {
            fillCopy(ContractCopy.accountDevicesSubtitle, ["used": "\($0.devices_used)", "quota": "\($0.devices_quota)"])
        }
    }

    private func manage() {
        Task {
            do { try await model.client.openWebDashboard(.devices) }
            catch { Log.warn("manage devices: \(error)") }
        }
    }
}
