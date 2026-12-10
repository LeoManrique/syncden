import SwiftUI
import SyncdenKit

/// The sign-in card: the welcome and the Google button or, when the account
/// has no room for this phone, the device limit with the way to free a slot
/// and to try again. A failed sign-in shows its reason under either.
struct SignInView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL

    var body: some View {
        let account = model.account
        VStack(spacing: 14) {
            if let limit = account.deviceLimit {
                Text(ContractCopy.relayErrorPillDeviceLimit).font(.title2.bold())
                Text(fillCopy(ContractCopy.gatesDeviceLimitBody, ["current": "\(limit.current)", "max": "\(limit.max)"]))
                    .multilineTextAlignment(.center)
                Button(ContractCopy.homeManageDevices, action: openDevicesPage)
                    .buttonStyle(.borderedProminent)
                Button(ContractCopy.gatesTryAgain, action: signIn)
                    .disabled(account.signingIn)
            } else {
                Text(ContractCopy.gatesWelcomeTitle).font(.title2.bold())
                Text(ContractCopy.gatesWelcomeBody).multilineTextAlignment(.center)
                Button(action: signIn) {
                    if account.signingIn {
                        ProgressView()
                    } else {
                        Text(ContractCopy.gatesSignInWithGoogle)
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(account.signingIn)
            }
            if let error = account.error {
                Text(error).font(.footnote).foregroundStyle(.red).multilineTextAlignment(.center)
            }
        }
        .padding()
    }

    private func signIn() {
        Task { await model.account.signIn() }
    }

    /// The web dashboard's Devices page, where a device slot is freed.
    private func openDevicesPage() {
        openURL.dashboard(model.dashboardPage(.devices), failed: model.account.dashboardFailed)
    }
}
