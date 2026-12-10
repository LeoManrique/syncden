// swift-tools-version: 6.2
//
// SyncdenKit: the Swift code the macOS and iPhone apps share (the generated
// IPC contract, the IPC client, the daemon event feed and the stores). Each
// app brings its own transport, so the package has no dependencies.

import PackageDescription

let package = Package(
    name: "SyncdenKit",
    platforms: [.macOS(.v14), .iOS(.v26)],
    products: [
        .library(name: "SyncdenKit", targets: ["SyncdenKit"]),
    ],
    targets: [
        .target(name: "SyncdenKit"),
        .testTarget(name: "SyncdenKitTests", dependencies: ["SyncdenKit"]),
    ]
)
