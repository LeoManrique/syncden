import SwiftUI
import SyncdenKit

/// The root: one screen at a time, chosen by `AppModel.rootScreen`.
struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.rootScreen {
        case let .coreFailed(detail):
            ErrorGate(
                title: ContractCopy.gatesServiceTitle,
                message: ContractCopy.gatesServiceBody,
                detail: detail,
                retry: model.retry
            )
        case let .loading(label):
            ProgressView(label)
        case let .configError(error):
            ErrorGate(
                title: ContractCopy.gatesConfigTitle,
                message: ContractCopy.gatesConfigBody,
                detail: error,
                retry: model.config.retryInitialLoad
            )
        case .signIn:
            SignInView()
        case .home:
            ShellView()
        }
    }
}

/// A gate that could not pass: what failed, why, and a way to try again.
private struct ErrorGate: View {
    let title: String
    let message: String
    let detail: String
    let retry: () -> Void

    var body: some View {
        VStack(spacing: 12) {
            Text(title).font(.title2.bold())
            Text(message).multilineTextAlignment(.center)
            Text(detail).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button(ContractCopy.gatesRetry, action: retry).buttonStyle(.borderedProminent)
        }
        .padding()
    }
}
