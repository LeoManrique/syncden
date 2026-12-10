// swift-tools-version: 6.2
// SyncdenCore: the Rust core for the iPhone app, an XCFramework and its UniFFI
// Swift bindings, both written by scripts/build_ios_core.sh. A separate package
// so the bindings compile outside the app's MainActor default isolation.
import PackageDescription

let package = Package(
    name: "SyncdenCore",
    platforms: [.iOS(.v26)],
    products: [.library(name: "SyncdenCore", targets: ["SyncdenCore"])],
    targets: [
        .binaryTarget(name: "SyncdenCoreFFI", path: "SyncdenCoreFFI.xcframework"),
        .target(name: "SyncdenCore", dependencies: ["SyncdenCoreFFI"]),
    ]
)
