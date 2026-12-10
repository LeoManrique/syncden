// swift-tools-version: 5.9
//
// Syncden's native macOS app (SwiftUI and AppKit), a client of the daemon's
// HTTP, JSON and SSE API over its Unix socket. The contract, client and stores
// come from the shared `SyncdenKit` package (../../apple-kit). AsyncHTTPClient
// is the socket transport, since URLSession cannot dial a Unix domain socket.
//
// Run with `swift run` from this directory, or open in Xcode and press Cmd-R.

import PackageDescription

let package = Package(
    name: "Syncden",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/swift-server/async-http-client.git", from: "1.21.0"),
        .package(path: "../../apple-kit"),
    ],
    targets: [
        .executableTarget(
            name: "Syncden",
            dependencies: [
                .product(name: "AsyncHTTPClient", package: "async-http-client"),
                .product(name: "SyncdenKit", package: "apple-kit"),
            ],
            path: "Sources/Syncden"
        )
    ]
)
