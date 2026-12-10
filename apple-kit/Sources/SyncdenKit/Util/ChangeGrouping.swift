import Foundation

/// Consecutive changes of one kind, in one folder, by one device, each
/// within `activityGroupWindow` of the one before, shown as one sentence:
/// "Modified sg11.dat and userdata.dat". A new or deleted directory hides the
/// changes inside it. The sentence names paths, not changes.
public struct ChangeGroup: Identifiable {
    /// Newest first.
    public let events: [FileEventInfo]
    /// The events not inside a directory event of the same group.
    public let visible: [FileEventInfo]
    /// The visible events one per `relative_path`, the newest change to each:
    /// what the sentence names and counts.
    public let distinct: [FileEventInfo]
    /// The other device that made the changes; nil for this device's own.
    public let origin: String?

    /// The oldest change's id: it stays while newer changes join the group,
    /// so an unfolded group stays unfolded.
    public var id: String { events[events.count - 1].event_id }
    public var newest: FileEventInfo { events[0] }
    public var folderId: String { newest.sync_folder }
    public var kind: FileEventType { newest.event_type }
    public var isSingle: Bool { events.count == 1 }
    public var hiddenCount: Int { events.count - visible.count }

    /// What changed, each path once: "sg11.dat", "folder drafts", "a.md and
    /// b.md", "3 files".
    public var object: String {
        if distinct.count == 1 {
            let event = distinct[0]
            let name = event.event_type == .renamed ? Self.renameText(event) : basename(event.relative_path)
            return event.is_directory ? fillCopy(ContractCopy.activityFolderNamed, ["name": name]) : name
        }
        if distinct.count == 2, !distinct.contains(where: \.is_directory) {
            let names = distinct.map { basename($0.relative_path) }.sorted()
            return fillCopy(ContractCopy.homeNamesTwo, ["first": names[0], "second": names[1]])
        }
        if distinct.allSatisfy(\.is_directory) { return folderCount(distinct.count) }
        if !distinct.contains(where: \.is_directory) { return fileCount(distinct.count) }
        // Files and directories together: always two or more.
        return fillCopy(ContractCopy.activityItemCount, ["count": "\(distinct.count)"])
    }

    /// The directory a lone path (a directory with what it hides included)
    /// sits in, "" for several paths or the top of the folder.
    public var directory: String {
        distinct.count == 1 ? dirname(distinct[0].relative_path) : ""
    }

    /// The rest of the story: how much changed inside a directory, how many
    /// times a lone path changed, or the first names of a group the sentence
    /// only counts.
    public var extra: String? {
        if distinct.count == 1 {
            switch hiddenCount {
            case 0 where visible.count == 1: return nil
            case 0: return fillCopy(ContractCopy.activityTimes, ["count": "\(visible.count)"])
            case 1: return ContractCopy.activityInsideOne
            default: return fillCopy(ContractCopy.activityInside, ["count": "\(hiddenCount)"])
            }
        }
        if distinct.count == 2, !distinct.contains(where: \.is_directory) { return nil }
        let names = distinct.prefix(3).map { basename($0.relative_path) }.sorted().joined(separator: ", ")
        return distinct.count > 3 ? fillCopy(ContractCopy.activityNamesMore, ["names": names]) : names
    }

    /// The line under the sentence: "tesis › chapters" where the folder is
    /// named (Activity), "chapters" on the folder's own page, then the names
    /// of a group the sentence only counts.
    public func location(showsFolder: Bool, nameOf: (String) -> String) -> String {
        var parts: [String] = []
        if showsFolder {
            parts.append(folderLocation(folder: nameOf(folderId), directory: directory))
        } else if !directory.isEmpty {
            parts.append(directory)
        }
        if let extra { parts.append(extra) }
        return parts.joined(separator: " · ")
    }

    /// "old → new": the names when only the name changed, the full paths for
    /// a move.
    public static func renameText(_ event: FileEventInfo) -> String {
        guard let old = event.old_path, !old.isEmpty else { return basename(event.relative_path) }
        let sameDirectory = dirname(old) == dirname(event.relative_path)
        return fillCopy(ContractCopy.activityRenamePath, [
            "old": sameDirectory ? basename(old) : old,
            "new": sameDirectory ? basename(event.relative_path) : event.relative_path,
        ])
    }

    /// One change's full line inside an unfolded group, and a lone change's
    /// tooltip.
    public static func pathText(_ event: FileEventInfo) -> String {
        guard event.event_type == .renamed, let old = event.old_path, !old.isEmpty else { return event.relative_path }
        return fillCopy(ContractCopy.activityRenamePath, ["old": old, "new": event.relative_path])
    }
}

/// A change's kind in the past tense, Activity's verb: "Modified".
/// Exhaustive over the contract's `FileEventType`.
public enum ChangeCopy {
    public static func past(_ kind: FileEventType) -> String {
        switch kind {
        case .created: ContractCopy.activityCreated
        case .modified: ContractCopy.activityModified
        case .deleted: ContractCopy.activityDeleted
        case .renamed: ContractCopy.activityRenamed
        }
    }

    /// Whether a change's details offer Show in Files: a file the change
    /// did not delete, in a folder this device still syncs.
    public static func showsInFiles(_ event: FileEventInfo, configured: Bool) -> Bool {
        !event.is_directory && event.event_type != .deleted && configured
    }
}

public enum ActivityGrouping {
    /// A folder page's Changes: its latest `changesTabGroups` groups, and
    /// whether Activity holds more (more changes than those, or a feed as
    /// long as a read brings, so the core may hold more).
    public static func latest(_ events: [FileEventInfo], thisDevice: String) -> (groups: [ChangeGroup], more: Bool) {
        let shown = Array(groups(events, thisDevice: thisDevice).prefix(ContractPolicy.changesTabGroups))
        let shownCount = shown.reduce(0) { $0 + $1.events.count }
        return (shown, events.count > shownCount || events.count >= ContractPolicy.activityRingCap)
    }

    /// `events` (newest first) as groups, newest first. A change counts as
    /// this device's when it names no device or names this one: the relay
    /// stamps this device's id on what it hands back of its own changes.
    public static func groups(_ events: [FileEventInfo], thisDevice: String) -> [ChangeGroup] {
        var result: [ChangeGroup] = []
        var current: [FileEventInfo] = []
        var currentOrigin: String?
        for event in events {
            let origin = origin(of: event, thisDevice: thisDevice)
            if let first = current.first, let last = current.last,
               first.sync_folder == event.sync_folder, currentOrigin == origin, first.event_type == event.event_type,
               abs(date(last).timeIntervalSince(date(event))) <= ContractPolicy.activityGroupWindow {
                current.append(event)
            } else {
                if !current.isEmpty { result.append(make(current, origin: currentOrigin)) }
                current = [event]
                currentOrigin = origin
            }
        }
        if !current.isEmpty { result.append(make(current, origin: currentOrigin)) }
        return result
    }

    /// The groups under their day's heading: "Today", "Yesterday", then the
    /// date ("Monday, Sep 28").
    public static func days(_ groups: [ChangeGroup], now: Date) -> [(title: String, groups: [ChangeGroup])] {
        let calendar = Calendar.current
        var result: [(title: String, groups: [ChangeGroup])] = []
        for group in groups {
            let day = date(group.newest)
            let title: String
            if calendar.isDate(day, inSameDayAs: now) {
                title = ContractCopy.activityToday
            } else if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
                      calendar.isDate(day, inSameDayAs: yesterday) {
                title = ContractCopy.activityYesterday
            } else {
                title = day.formatted(.dateTime.weekday(.wide).month().day())
            }
            if result.last?.title == title {
                result[result.count - 1].groups.append(group)
            } else {
                result.append((title, [group]))
            }
        }
        return result
    }

    private static func origin(of event: FileEventInfo, thisDevice: String) -> String? {
        guard let device = event.from_device, !device.isEmpty, device != thisDevice else { return nil }
        return device
    }

    /// A change's time; one the daemon sent unreadable sorts as now.
    public static func date(_ event: FileEventInfo) -> Date {
        parseISODate(event.created_at) ?? Date()
    }

    private static func make(_ events: [FileEventInfo], origin: String?) -> ChangeGroup {
        let directories = events.filter(\.is_directory)
        let visible = events.filter { event in
            !directories.contains { $0.event_id != event.event_id && event.relative_path.hasPrefix($0.relative_path + "/") }
        }
        var seen = Set<String>()
        let distinct = visible.filter { seen.insert($0.relative_path).inserted }
        return ChangeGroup(events: events, visible: visible, distinct: distinct, origin: origin)
    }
}
