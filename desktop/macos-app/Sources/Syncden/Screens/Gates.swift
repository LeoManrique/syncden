import SwiftUI
import SyncdenKit

/// The spinner while the app starts, labelled with the running step. It shows
/// only after `ContractPolicy.spinnerGrace`, so a warm launch never flashes it.
struct LoadingGate: View {
    @Environment(\.tokens) private var tokens
    let label: String
    @State private var visible = false

    var body: some View {
        ZStack {
            if visible {
                VStack(spacing: 12) {
                    SpinnerIcon(size: 40).foregroundStyle(tokens.accentPrimary)
                    Text(label)
                        .font(.system(size: 14))
                        .foregroundStyle(tokens.textMuted)
                }
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(tokens.bgPrimary)
        .task {
            // Cancelled, the spinner never shown, when loading finishes first
            // and the view goes before the grace elapses.
            try? await Task.sleep(for: .seconds(ContractPolicy.spinnerGrace))
            withAnimation(.easeIn(duration: 0.15)) { visible = true }
        }
    }
}

/// A failed startup step (the sync service or the first configuration load):
/// what happened, the raw reason behind Details, and a Retry that runs the
/// step again.
struct ErrorGate: View {
    @Environment(\.tokens) private var tokens
    let title: String
    let message: String
    let detail: String
    let retry: () -> Void
    @State private var detailShown = false

    var body: some View {
        VStack(spacing: 12) {
            StatusGlyph(icon: .alert, tone: .error)
            Text(title)
                .font(.system(size: Metrics.fontTitle, weight: .semibold))
                .foregroundStyle(tokens.textPrimary)
            Text(message)
                .font(.system(size: Metrics.fontBody))
                .foregroundStyle(tokens.textMuted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            DisclosureGroup(ContractCopy.gatesDetails, isExpanded: $detailShown) {
                Text(detail)
                    .font(.system(size: Metrics.fontCaption, design: .monospaced))
                    .foregroundStyle(tokens.textMuted)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
            }
            .font(.system(size: Metrics.fontLabel))
            .foregroundStyle(tokens.textMuted)
            Button(ContractCopy.gatesRetry, action: retry)
                .buttonStyle(PrimaryButtonStyle())
                .padding(.top, 4)
        }
        .padding(24)
        .frame(maxWidth: ContractLayout.centeredCardWidth)
        .card(tokens)
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(tokens.bgPrimary)
    }
}
