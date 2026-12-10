import Foundation
import Testing
@testable import SyncdenKit

/// A transport that answers every request with one fixed reply, and keeps
/// the last request it was sent.
private final class FixedTransport: IPCTransport, @unchecked Sendable {
    private let reply: IPCReply
    private(set) var lastRequest: IPCRequest?

    init(status: Int, body: String) {
        reply = IPCReply(status: status, body: Data(body.utf8))
    }

    func send(_ request: IPCRequest) async throws -> IPCReply {
        lastRequest = request
        return reply
    }
}

private func apiError(of call: () async throws -> Void) async -> IPCError? {
    do {
        try await call()
        return nil
    } catch {
        return error as? IPCError
    }
}

@Test func aSuccessfulReplyIsDecoded() async throws {
    let transport = FixedTransport(status: 200, body: #"{"ok":true,"version":"1.2.3"}"#)
    let version = try await IPCClient(transport: transport).pingVersion(timeout: 0.5)
    #expect(version == "1.2.3")
    #expect(transport.lastRequest?.method == .get)
    #expect(transport.lastRequest?.path == ContractRoutes.ping)
    #expect(transport.lastRequest?.timeout == 0.5)
}

@Test func aRejectionCarriesTheDaemonsMessage() async {
    let transport = FixedTransport(status: 409, body: #"{"error":"a login is already in progress"}"#)
    let error = await apiError { _ = try await IPCClient(transport: transport).login() }
    guard case let .api(status, message)? = error else {
        Issue.record("expected an api error, got \(String(describing: error))")
        return
    }
    #expect(status == 409)
    #expect(message == "a login is already in progress")
}

@Test func aRejectionThatIsNotAnErrorResponseNamesItsStatus() async {
    let transport = FixedTransport(status: 400, body: "Failed to parse the request body")
    let error = await apiError { try await IPCClient(transport: transport).logout() }
    guard case let .api(_, message)? = error else {
        Issue.record("expected an api error, got \(String(describing: error))")
        return
    }
    #expect(message == "HTTP 400")
}

@Test func aMutationSendsItsBodyAsJSON() async throws {
    let transport = FixedTransport(status: 200, body: "")
    try await IPCClient(transport: transport).setAutostart(true)
    let body = try #require(transport.lastRequest?.body)
    let sent = try JSONDecoder().decode(AutostartUpdateRequest.self, from: body)
    #expect(sent.enabled == true)
    #expect(transport.lastRequest?.method == .patch)
}

@Test func anIdTokenSignInWaitsTheSignInDeadline() async throws {
    let transport = FixedTransport(status: 200, body: #"{"auth":null,"device_limit":null,"cancelled":null}"#)
    _ = try await IPCClient(transport: transport).signInWithIdToken(IdTokenSignIn(id_token: "token", nonce: "nonce"))
    let body = try #require(transport.lastRequest?.body)
    let sent = try JSONDecoder().decode(IdTokenSignIn.self, from: body)
    #expect(sent == IdTokenSignIn(id_token: "token", nonce: "nonce"))
    #expect(transport.lastRequest?.path == ContractRoutes.authIdToken)
    #expect(transport.lastRequest?.timeout == ContractPolicy.idTokenSignInDeadline)
}

@Test func anAccountWithNoRoomAnswersTheDeviceLimit() async throws {
    let transport = FixedTransport(status: 200, body: #"{"device_limit":{"current":3,"max":3}}"#)
    let answer = try await IPCClient(transport: transport).signInWithIdToken(IdTokenSignIn(id_token: "t", nonce: "n"))
    #expect(answer.device_limit == DeviceLimitDetail(current: 3, max: 3))
    #expect(answer.auth == nil)
}

@Test func theDashboardURLAbsorbsTrailingSlashes() {
    #expect(IPCClient.dashboardURL(relayURL: "https://relay.example//", path: "/devices") == "https://relay.example/devices")
}

@Test func anEmptyRelayURLOpensTheManagedRelaysDashboard() {
    #expect(IPCClient.dashboardURL(relayURL: "", path: "/plan") == ContractPolicy.managedRelayUrl + "/plan")
}
