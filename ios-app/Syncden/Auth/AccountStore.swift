import Foundation
import Observation
import SyncdenKit

/// Signs this phone in. Signing in asks the core for a challenge, Google for
/// an ID token carrying its nonce, and hands the token to the core, which
/// opens the relay session: signed in, or the account has no room for this
/// phone. Whether it is signed in, and the sign-out, are the relay store's.
@Observable
final class AccountStore {
    private let client: IPCClient
    private let relay: RelayStore

    /// A sign-in is out: its button is busy.
    private(set) var signingIn = false
    /// The account has no room for this phone; set by the sign-in's answer,
    /// cleared once the next sign-in has a token to try.
    private(set) var deviceLimit: DeviceLimitDetail?
    /// Why the last sign-in, or the dashboard open, failed.
    private(set) var error: String?

    init(client: IPCClient, relay: RelayStore) {
        self.client = client
        self.relay = relay
    }

    /// Sign in with the Google account the user picks. Closing Google's sheet
    /// leaves the card as it was, the device limit included.
    func signIn() async {
        guard !signingIn else { return }
        signingIn = true
        error = nil
        defer { signingIn = false }
        do {
            let challenge = try await client.idTokenChallenge()
            guard let idToken = try await GoogleIdToken.request(
                serverClientID: challenge.server_client_id,
                nonce: challenge.nonce
            ) else { return }
            deviceLimit = nil
            let answer = try await client.signInWithIdToken(IdTokenSignIn(id_token: idToken, nonce: challenge.nonce))
            if let limit = answer.device_limit {
                deviceLimit = limit
                return
            }
            // Signed in: read the account now rather than wait for
            // `auth:changed`, so the button stays busy until the gate opens.
            await relay.refresh()
        } catch let failure as GoogleSignInError {
            Log.warn("google sign-in: \(failure.message)")
            error = PhoneCopy.googleSignInFailed + failure.message
        } catch {
            Log.warn("sign in: \(error)")
            self.error = PhoneCopy.couldNot(PhoneCopy.signIn, IPCError.userDetail(of: error))
        }
    }

    /// The dashboard did not open: shown where a failed sign-in is.
    func dashboardFailed(_ reason: String) {
        error = reason
    }
}
