import Foundation

/// The HTTP methods the IPC routes use.
public enum IPCMethod: String, Sendable {
    case get = "GET"
    case post = "POST"
    case put = "PUT"
    case patch = "PATCH"
    case delete = "DELETE"
}

/// One route call: a method, a path with its query, an optional JSON body
/// and the deadline for the reply.
public struct IPCRequest: Sendable {
    public let method: IPCMethod
    public let path: String
    public let body: Data?
    public let timeout: TimeInterval

    public init(method: IPCMethod, path: String, body: Data?, timeout: TimeInterval) {
        self.method = method
        self.path = path
        self.body = body
        self.timeout = timeout
    }
}

/// A reply of any status: the client maps a non-2xx to `IPCError.api`.
public struct IPCReply: Sendable {
    public let status: Int
    public let body: Data

    public init(status: Int, body: Data) {
        self.status = status
        self.body = body
    }
}

/// How an app reaches the daemon's router: the Unix socket on macOS, the
/// core's in-process call on iOS. `send` throws only `IPCError.timeout` (the
/// request's deadline elapsed), `.transport` (the router was not reached, or
/// the reply was cut off) or `.tooLarge` (a reply past the contract's
/// `ipcMaxBodyBytes`); every reply that arrived is returned whatever its
/// status.
public protocol IPCTransport: Sendable {
    func send(_ request: IPCRequest) async throws -> IPCReply
}
