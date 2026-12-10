import AsyncHTTPClient
import Foundation
import NIOCore
import NIOHTTP1
import SyncdenKit

/// HTTP/1.1 + JSON over the daemon's Unix domain socket: the macOS app's
/// `IPCTransport`, and the SSE stream's connection. `URLSession` cannot dial
/// a Unix socket, so this uses AsyncHTTPClient's `http+unix` scheme. The
/// clients are process-wide and never shut down (app lifetime).
final class UnixSocketTransport: IPCTransport {
    /// The request/response client. It has no read timeout, since `Timeout.read`
    /// is per client and the login flow holds a silent connection for minutes;
    /// per-request deadlines bound everything else.
    private static let http = HTTPClient(
        eventLoopGroupProvider: .singleton,
        configuration: .init(timeout: .init(connect: .seconds(5), read: nil))
    )

    /// The SSE stream's own client: no total deadline, but an idle read timeout
    /// of `ContractPolicy.sseIdleTimeout` that every body part resets. When it
    /// elapses the body sequence throws and `EventStream` reconnects.
    private static let streamHTTP = HTTPClient(
        eventLoopGroupProvider: .singleton,
        configuration: .init(timeout: .init(
            connect: .seconds(5),
            read: .seconds(Int64(ContractPolicy.sseIdleTimeout))
        ))
    )

    /// `http+unix://<percent-encoded-socket-path>`; only the path is meaningful.
    private let baseURL: String

    init(socket: URL) {
        let encoded = socket.path.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? socket.path
        self.baseURL = "http+unix://\(encoded)"
    }

    func send(_ ipc: IPCRequest) async throws -> IPCReply {
        var request = HTTPClientRequest(url: baseURL + ipc.path)
        request.method = HTTPMethod(rawValue: ipc.method.rawValue)
        // AsyncHTTPClient derives the Host header from the http+unix authority
        // (the raw socket path, which contains `/`); a Host with slashes is
        // invalid and the daemon's HTTP server rejects it with 400. Override it
        // with the dummy host the wire contract uses ("x").
        request.headers.replaceOrAdd(name: "Host", value: "x")
        if let body = ipc.body {
            request.headers.add(name: "Content-Type", value: "application/json")
            request.body = .bytes(ByteBuffer(bytes: body))
        }
        // The deadline bounds the wait for the response head, which the daemon's
        // JSON body comes with. The body read is capped at `ipcMaxBodyBytes` and
        // fails whole past it. A short deadline can also time out on an absent daemon.
        let response: HTTPClientResponse
        var buffer: ByteBuffer
        do {
            response = try await Self.http.execute(request, timeout: .nanoseconds(Int64(ipc.timeout * 1_000_000_000)))
            buffer = try await response.body.collect(upTo: ContractPolicy.ipcMaxBodyBytes)
        } catch let error as HTTPClientError where error == .deadlineExceeded {
            throw IPCError.timeout
        } catch is NIOTooManyBytesError {
            throw IPCError.tooLarge
        } catch {
            throw IPCError.transport(String(describing: error))
        }
        let data = buffer.readData(length: buffer.readableBytes) ?? Data()
        return IPCReply(status: Int(response.status.code), body: data)
    }

    /// Opens the long-lived SSE stream on `streamHTTP`: no total deadline, the
    /// idle read timeout its only clock. Returns the streaming body.
    func openEventStream(lastID: UInt64) async throws -> HTTPClientResponse {
        var request = HTTPClientRequest(url: baseURL + ContractRoutes.events)
        request.method = .GET
        request.headers.replaceOrAdd(name: "Host", value: "x")
        request.headers.add(name: "Accept", value: "text/event-stream")
        if lastID > 0 {
            request.headers.add(name: "Last-Event-ID", value: String(lastID))
        }
        let response = try await Self.streamHTTP.execute(request, deadline: .distantFuture)
        guard response.status == .ok else {
            throw IPCError.api(status: Int(response.status.code), message: "event stream")
        }
        return response
    }
}
