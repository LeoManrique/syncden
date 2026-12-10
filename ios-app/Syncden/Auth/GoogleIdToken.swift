import Foundation
import GoogleSignIn
import UIKit

/// Google gave no ID token; the message says why, for the sign-in screen.
struct GoogleSignInError: Error {
    let message: String
}

/// Sign in with Google through Google's SDK: its sheet over the app, then an
/// ID token for the core to open its relay session with. The app keeps no
/// Google session: the SDK's saved state is cleared once the token is read.
enum GoogleIdToken {
    /// An ID token issued for `serverClientID` (the relay's web client, the
    /// token's audience) and carrying `nonce`, for the account the user picks
    /// in Google's sheet. `nil` when the user closed the sheet.
    ///
    /// - Throws: `GoogleSignInError` when Google gave no token.
    static func request(serverClientID: String, nonce: String) async throws -> String? {
        guard let clientID = Bundle.main.object(forInfoDictionaryKey: "GIDClientID") as? String else {
            throw GoogleSignInError(message: "the app has no Google client")
        }
        guard let presenter = frontViewController() else {
            throw GoogleSignInError(message: "the app has no window to show Google's sheet over")
        }
        let google = GIDSignIn.sharedInstance
        google.configuration = GIDConfiguration(clientID: clientID, serverClientID: serverClientID)
        let result: GIDSignInResult
        do {
            result = try await google.signIn(withPresenting: presenter, hint: nil, additionalScopes: nil, nonce: nonce)
        } catch let error as GIDSignInError where error.code == .canceled {
            return nil
        } catch {
            throw GoogleSignInError(message: error.localizedDescription)
        }
        let idToken = result.user.idToken?.tokenString
        google.signOut()
        guard let idToken else {
            throw GoogleSignInError(message: "Google answered without an ID token")
        }
        return idToken
    }

    /// Google's sheet returning to the app, through the URL scheme of its
    /// iOS client. Returns whether the URL was Google's.
    static func handle(_ url: URL) -> Bool {
        GIDSignIn.sharedInstance.handle(url)
    }

    /// The view controller on top of the app's foreground window.
    private static func frontViewController() -> UIViewController? {
        let window = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }?
            .keyWindow
        var front = window?.rootViewController
        while let presented = front?.presentedViewController {
            front = presented
        }
        return front
    }
}
