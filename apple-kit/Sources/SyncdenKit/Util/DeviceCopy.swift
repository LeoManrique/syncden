import Foundation

/// How a device of the account reads in a list: its system, its glyph, and
/// the lines under its name.
public enum DeviceCopy {
    /// A device's system in words, from the relay's `GOOS` token; the token
    /// itself for one the app has no words for.
    public static func osName(_ os: String?) -> String {
        switch os {
        case "darwin": ContractCopy.foldersOsMacos
        case "windows": ContractCopy.foldersOsWindows
        case "linux": ContractCopy.foldersOsLinux
        case "android": ContractCopy.foldersOsAndroid
        case "ios": ContractCopy.foldersOsIos
        case let other?: other
        case nil: ContractCopy.foldersOsUnknown
        }
    }

    /// A device's glyph, from the relay's `GOOS` token: a phone for Android
    /// and iOS, a computer for the rest.
    public static func icon(_ os: String?) -> IconName {
        os == "android" || os == "ios" ? .phone : .device
    }

    /// "macOS", or "Android · Last seen 2h ago" for another device offline.
    public static func detail(_ device: AccountDevice, now: Date) -> String {
        let seen = formatTimeAgo(device.last_seen, now: now).label
        guard !device.online, !device.this_device, !seen.isEmpty else { return osName(device.os) }
        return "\(osName(device.os)) · \(fillCopy(ContractCopy.devicesLastSeen, ["time": seen]))"
    }

    /// "tesis, Photos and 2 more" by name, or "No folders"; `nameOf` gives a
    /// folder's name from its id (the id itself for one this device does
    /// not sync).
    public static func folders(_ device: AccountDevice, nameOf: (String) -> String) -> String {
        let names = device.folder_ids.map(nameOf)
            .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
        return names.isEmpty ? ContractCopy.devicesNoFolders : joinNames(names)
    }

    /// "This device", "Online" or "Offline".
    public static func presence(_ device: AccountDevice) -> String {
        if device.this_device { return ContractCopy.devicesThisDevice }
        return device.online ? ContractCopy.devicesOnline : ContractCopy.devicesOffline
    }
}
