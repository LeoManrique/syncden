import Foundation

/// Byte-size formatter: 1024 base, B/KB/MB/GB/TB, at most one decimal, a
/// trailing zero dropped.
public func formatSize(_ bytes: Int64) -> String {
    guard bytes > 0 else { return "0 B" }
    let units = ["B", "KB", "MB", "GB", "TB"]
    let k = 1024.0
    let value = Double(bytes)
    let index = min(Int(floor(log(value) / log(k))), units.count - 1)
    let scaled = value / pow(k, Double(index))
    let rounded = (scaled * 10).rounded() / 10
    let text = rounded == rounded.rounded() ? String(Int(rounded)) : String(rounded)
    return "\(text) \(units[index])"
}

public struct RelativeTimestamp {
    public var label: String
    public var tooltip: String
}

// Foundation's date formatters are thread-safe, so one of each serves every
// caller; the type is simply not marked `Sendable`.
nonisolated(unsafe) private let iso8601WithFractional: ISO8601DateFormatter = {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return formatter
}()

nonisolated(unsafe) private let iso8601Plain: ISO8601DateFormatter = {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime]
    return formatter
}()

public func parseISODate(_ iso: String) -> Date? {
    iso8601WithFractional.date(from: iso) ?? iso8601Plain.date(from: iso)
}

/// A date and a time in full ("Oct 1, 2026 at 4:05 PM"), or the value as it
/// came when it does not parse.
public func formatDateTime(_ iso: String) -> String {
    parseISODate(iso)?.formatted(date: .abbreviated, time: .shortened) ?? iso
}

/// Relative-time label + absolute tooltip, driven by the shared `tick` clock.
public func formatTimeAgo(_ iso: String, now: Date) -> RelativeTimestamp {
    guard !iso.isEmpty, let date = parseISODate(iso) else { return RelativeTimestamp(label: "", tooltip: "") }
    let tooltip = date.formatted(date: .abbreviated, time: .standard)
    let diff = Int(now.timeIntervalSince(date))
    if diff < 5 { return RelativeTimestamp(label: "just now", tooltip: tooltip) }
    if diff < 60 { return RelativeTimestamp(label: "\(diff)s ago", tooltip: tooltip) }
    let minutes = diff / 60
    if minutes < 60 { return RelativeTimestamp(label: "\(minutes)m ago", tooltip: tooltip) }
    let hours = minutes / 60
    if hours < 24 { return RelativeTimestamp(label: "\(hours)h ago", tooltip: tooltip) }
    let days = hours / 24
    if days < 30 { return RelativeTimestamp(label: "\(days)d ago", tooltip: tooltip) }
    return RelativeTimestamp(label: date.formatted(date: .numeric, time: .omitted), tooltip: tooltip)
}

/// Last "/"-separated path component (the display name), falling back to the
/// whole string. Shared by the file and activity rows.
public func basename(_ path: String) -> String {
    path.split(separator: "/").last.map(String.init) ?? path
}

/// Everything before the last "/" (the containing directory), "" for a bare
/// name. Wire paths are "/"-joined on every platform.
public func dirname(_ path: String) -> String {
    guard let slash = path.lastIndex(of: "/") else { return "" }
    return String(path[..<slash])
}

/// "1 file" / "3 files". Pass an explicit `plural` for irregular nouns.
public func pluralize(_ count: Int, _ singular: String, _ plural: String? = nil) -> String {
    let word = count == 1 ? singular : (plural ?? "\(singular)s")
    return "\(count) \(word)"
}

/// A contract text with its `{name}` placeholders filled in:
/// `fillCopy("{count} folders paused", ["count": "2"])` is "2 folders paused".
public func fillCopy(_ template: String, _ values: [String: String]) -> String {
    values.reduce(template) { text, value in
        text.replacingOccurrences(of: "{\(value.key)}", with: value.value)
    }
}

/// "1 file", "245 files".
public func fileCount(_ count: Int) -> String {
    count == 1 ? ContractCopy.homeFileCountOne : fillCopy(ContractCopy.homeFileCount, ["count": "\(count)"])
}

/// "1 folder", "4 folders".
public func folderCount(_ count: Int) -> String {
    count == 1 ? ContractCopy.homeFolderCountOne : fillCopy(ContractCopy.homeFolderCount, ["count": "\(count)"])
}

/// Folder names as a sentence reads them: "tesis", "tesis and notes",
/// "tesis, notes and music", "tesis, notes and 2 more".
public func joinNames(_ names: [String]) -> String {
    switch names.count {
    case 0: return ""
    case 1: return names[0]
    case 2: return fillCopy(ContractCopy.homeNamesTwo, ["first": names[0], "second": names[1]])
    case 3: return fillCopy(ContractCopy.homeNamesThree, ["first": names[0], "second": names[1], "third": names[2]])
    default:
        return fillCopy(ContractCopy.homeNamesMore,
                        ["first": names[0], "second": names[1], "count": "\(names.count - 2)"])
    }
}

/// A plan's display name, or its id with the first letter upper-cased when
/// the relay sent none.
public func planTitle(name: String, id: String) -> String {
    name.isEmpty ? id.prefix(1).uppercased() + id.dropFirst() : name
}

/// Derives a default folder id from a path's last segment: NFC-normalised and
/// lowercased, keeping ASCII letters, digits and `folderIdExtraChars` but the
/// hyphen; every other run of characters becomes one hyphen, trimmed at the ends.
public func slugifyFolderId(_ path: String) -> String {
    let joiner: Character = "-"
    let name = path.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? ""
    var slug = ""
    for ch in name.precomposedStringWithCanonicalMapping.lowercased() {
        let keep = (ch.isASCII && (ch.isLetter || ch.isNumber))
            || (ch != joiner && ContractPolicy.folderIdExtraChars.contains(ch))
        if keep {
            slug.append(ch)
        } else if slug.last != joiner {
            slug.append(joiner)
        }
    }
    return slug.trimmingCharacters(in: CharacterSet(charactersIn: String(joiner)))
}
