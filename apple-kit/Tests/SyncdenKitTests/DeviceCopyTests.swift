import Foundation
import Testing
@testable import SyncdenKit

private let now = Date(timeIntervalSince1970: 1_800_000_000)

private func device(
    os: String? = "darwin",
    online: Bool = true,
    lastSeen: Date = now,
    folders: [String] = [],
    thisDevice: Bool = false
) -> AccountDevice {
    AccountDevice(
        device_id: "d1", hostname: "host", os: os, arch: "arm64", online: online,
        last_seen: lastSeen.ISO8601Format(), folder_ids: folders, this_device: thisDevice
    )
}

@Test func anIPhoneReadsAsIOSWithThePhoneGlyph() {
    #expect(DeviceCopy.osName("ios") == ContractCopy.foldersOsIos)
    #expect(DeviceCopy.icon("ios") == .phone)
    #expect(DeviceCopy.icon("darwin") == .device)
}

@Test func anUnknownSystemReadsAsItsToken() {
    #expect(DeviceCopy.osName("plan9") == "plan9")
    #expect(DeviceCopy.osName(nil) == ContractCopy.foldersOsUnknown)
}

@Test func anOfflineDeviceSaysWhenItWasLastSeen() {
    let seen = device(online: false, lastSeen: now.addingTimeInterval(-2 * 3600))
    #expect(DeviceCopy.detail(seen, now: now) == "macOS · Last seen 2h ago")
}

@Test func anOnlineDeviceShowsOnlyItsSystem() {
    #expect(DeviceCopy.detail(device(online: true), now: now) == "macOS")
}

@Test func thisDeviceNeverSaysWhenItWasLastSeen() {
    let this = device(online: false, lastSeen: now.addingTimeInterval(-3600), thisDevice: true)
    #expect(DeviceCopy.detail(this, now: now) == "macOS")
}

@Test func aDevicesFoldersAreListedByName() {
    let names = ["b": "Photos", "a": "tesis"]
    let line = DeviceCopy.folders(device(folders: ["b", "a"]), nameOf: { names[$0] ?? $0 })
    #expect(line == joinNames(["Photos", "tesis"]))
}

@Test func aDeviceWithNoFoldersSaysSo() {
    #expect(DeviceCopy.folders(device(), nameOf: { $0 }) == ContractCopy.devicesNoFolders)
}
