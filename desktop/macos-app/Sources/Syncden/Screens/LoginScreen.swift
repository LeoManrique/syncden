import AppKit
import SwiftUI
import SyncdenKit

/// The sign-in screen: Google sign-in, the browser step with its fallback link
/// and Cancel, and the device-limit branch, with the notices over the card and
/// the relay's address under it. The flow's state lives in `LoginStore`.
struct LoginScreen: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens

    private var login: LoginStore { model.login }

    var body: some View {
        ScrollView {
            VStack(spacing: Metrics.stackSpacing) {
                if hasNotices {
                    SignInNotices().frame(maxWidth: ContractLayout.gateNoticeWidth)
                }
                card
                Text(fillCopy(ContractCopy.gatesRelay, ["url": relayURL]))
                    .font(.system(size: Metrics.fontCaption, design: .monospaced))
                    .foregroundStyle(tokens.textFaint)
                    .textSelection(.enabled)
            }
            .padding(16)
            .frame(maxWidth: .infinity)
            .padding(.top, 72)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(tokens.bgPrimary)
    }

    private var card: some View {
        VStack(spacing: 14) {
            if let limit = login.deviceLimit {
                deviceLimitContent(limit)
            } else if login.phase == .browser {
                browserContent
            } else {
                signInContent
            }
            // A failed sign-in, cancel or dashboard open.
            if let error = login.error {
                Text(error)
                    .font(.system(size: Metrics.fontLabel))
                    .foregroundStyle(tokens.statusError)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(28)
        .frame(maxWidth: ContractLayout.centeredCardWidth)
        .card(tokens)
    }

    @ViewBuilder
    private var signInContent: some View {
        BrandMark(size: 48)
        Text(ContractCopy.gatesWelcomeTitle)
            .font(.system(size: 21, weight: .semibold))
            .foregroundStyle(tokens.textPrimary)
        bodyText(ContractCopy.gatesWelcomeBody)
        googleButton.padding(.top, 6)
    }

    /// Google's light sign-in button: white, a 1 pt inside `#747775`
    /// stroke, `#1F1F1F` medium text, 4 pt corners, the mark at about half
    /// the button's height; the system font stands in for Google Sans. In
    /// flight the mark's slot holds the spinner and the button dims.
    private var googleButton: some View {
        Button(action: signIn) {
            HStack(spacing: 10) {
                if login.inFlight {
                    SpinnerIcon(size: 18).foregroundStyle(Brand.googleStroke)
                } else {
                    Icon(name: .google, size: 18)
                }
                Text(login.inFlight ? ContractCopy.gatesSigningIn : ContractCopy.gatesSignInWithGoogle)
            }
            .font(.system(size: 14, weight: .medium))
            .foregroundStyle(Brand.googleText)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 9)
            .background(.white)
            .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 4, style: .continuous).strokeBorder(Brand.googleStroke, lineWidth: 1))
            .opacity(login.inFlight ? 0.5 : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(login.inFlight)
    }

    /// The browser step: the daemon opened the browser, or
    /// tried to, and waits on its redirect. The URL is the fallback, one click
    /// selecting the whole of it even where the box cuts it short, and Cancel
    /// ends the attempt.
    @ViewBuilder
    private var browserContent: some View {
        SpinnerIcon(size: 28).foregroundStyle(tokens.accentPrimary)
        Text(ContractCopy.gatesBrowserTitle)
            .font(.system(size: Metrics.fontTitle, weight: .semibold))
            .foregroundStyle(tokens.textPrimary)
        bodyText(ContractCopy.gatesBrowserBody)
        VStack(alignment: .leading, spacing: 4) {
            Text(ContractCopy.gatesBrowserFallback)
                .font(.system(size: Metrics.fontCaption))
                .foregroundStyle(tokens.textMuted)
            SelectAllText(
                text: login.authURL ?? "",
                font: .monospacedSystemFont(ofSize: Metrics.fontCaption, weight: .regular),
                color: NSColor(tokens.textSecondary),
                tooltip: ContractCopy.shellSelectToCopyHelp
            )
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(tokens.bgPrimary)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
        }
        Button(ContractCopy.gatesCancel) {
            Task { await login.cancel() }
        }
        .buttonStyle(GhostButtonStyle())
        .disabled(login.cancelling)
    }

    @ViewBuilder
    private func deviceLimitContent(_ limit: DeviceLimitDetail) -> some View {
        StatusGlyph(icon: .device, tone: .warning)
        Text(ContractCopy.relayErrorPillDeviceLimit)
            .font(.system(size: Metrics.fontTitle, weight: .semibold))
            .foregroundStyle(tokens.textPrimary)
        bodyText(fillCopy(ContractCopy.gatesDeviceLimitBody,
                          ["current": "\(limit.current)", "max": "\(limit.max)"]))
        // A refused open lands in `login.error` under the buttons.
        Button {
            Task { await login.manageDevices() }
        } label: {
            IconLabel(ContractCopy.homeManageDevices, icon: .external)
        }
        .buttonStyle(PrimaryButtonStyle())
        // A retry clears `deviceLimit` with the phase change, so the in-flight
        // look is the Google button's, never this one's.
        Button(ContractCopy.gatesTryAgain, action: signIn)
            .buttonStyle(GhostButtonStyle())
            .disabled(login.inFlight)
    }

    private func bodyText(_ text: String) -> some View {
        Text(text)
            .font(.system(size: Metrics.fontBody))
            .foregroundStyle(tokens.textMuted)
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
    }

    /// The notices take their place over the card only while one shows.
    private var hasNotices: Bool {
        model.versionMismatch != nil || model.update.showsNotice
    }

    private var relayURL: String {
        let url = model.relay.status?.relay_url ?? ""
        return url.isEmpty ? ContractCopy.gatesRelayNotConfigured : url
    }

    private func signIn() {
        Task { await login.login() }
    }
}

/// The notices over the sign-in card, where Home's status card and foot line
/// are out of reach: the app and its sync service are different builds
/// (Relaunch, inert while a relaunch starts; never dismissed, as only a
/// relaunch resolves it), and a newer version is out (the install command,
/// dismissible as on Home).
private struct SignInNotices: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 8) {
            if let mismatch = model.versionMismatch {
                InlineBanner(
                    kind: .warning,
                    icon: .alert,
                    message: "\(ContractCopy.homeRelaunchTitle). "
                        + fillCopy(ContractCopy.homeRelaunchBody, ["app": mismatch.gui, "service": mismatch.daemon]),
                    trailing: {
                        Button(ContractCopy.homeRelaunchAction) {
                            Task { await model.relaunch() }
                        }
                        .buttonStyle(SecondaryButtonStyle())
                        .disabled(model.relaunching)
                    }
                )
            }
            if let info = model.update.info, model.update.showsNotice {
                InlineBanner(
                    kind: .info,
                    icon: .download,
                    message: fillCopy(ContractCopy.homeUpdateAvailable, ["version": info.version]),
                    onDismiss: { model.update.dismiss() },
                    below: { InstallCommand() }
                )
            }
        }
    }
}
