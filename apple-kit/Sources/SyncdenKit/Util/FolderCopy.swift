import Foundation

/// How a folder's page and its options read: its size, its stuck files, its
/// rules in a line, the devices it syncs with and what removing it leaves.
/// `otherDevices` is how many other devices sync the folder, nil until the
/// account's devices are read.
public enum FolderCopy {
    /// "245 files · 268.6 MB", or "No files yet"; nil until the summary
    /// lands.
    public static func sizeLine(_ summary: SyncStats?) -> String? {
        guard let summary else { return nil }
        guard summary.total_files > 0 else { return ContractCopy.foldersNoFiles }
        return "\(fileCount(Int(summary.total_files))) · \(formatSize(summary.total_size))"
    }

    /// Whether a watch explanation is the warning that the folder only
    /// scans, rather than the error that it can't be watched.
    public static func onlyScans(_ status: String?) -> Bool {
        status == "degraded" || status == "unarmed"
    }

    /// "3 files couldn't sync. Syncden keeps retrying on its own."
    public static func failedLine(_ count: Int) -> String {
        count == 1 ? ContractCopy.folderPageFailedOne : fillCopy(ContractCopy.folderPageFailed, ["count": "\(count)"])
    }

    /// "2 files are too large for your plan. They wait on this device."
    public static func tooLargeLine(_ count: Int) -> String {
        count == 1
            ? ContractCopy.folderPageTooLargeOne
            : fillCopy(ContractCopy.folderPageTooLarge, ["count": "\(count)"])
    }

    /// The phone's row to a folder's own rules: "Ignore patterns (3)" while
    /// everything but its skip list syncs, "Only *.sav, saves" while only
    /// what its include list names does; under it, what the list does.
    public static func rulesRow(_ rules: PatternRules) -> (title: String, detail: String) {
        switch rules.mode {
        case .except:
            ("\(ContractCopy.settingsIgnoreTitle) (\(rules.ignore.count))", ContractCopy.folderPageIgnoreSubtitle)
        case .only:
            (
                fillCopy(ContractCopy.folderPageOnlySummary, ["patterns": rules.include.joined(separator: ", ")]),
                ContractCopy.folderPageOnlySubtitle
            )
        }
    }

    /// "Plus 3 patterns for all folders.", under a folder's own rules.
    public static func globalPatternsNote(_ count: Int) -> String {
        switch count {
        case 0: ContractCopy.folderPageGlobalPatternsNone
        case 1: ContractCopy.folderPageGlobalPatternsOne
        default: fillCopy(ContractCopy.folderPageGlobalPatterns, ["count": "\(count)"])
        }
    }

    /// "Only this device so far" or "3 devices"; nil until the devices are
    /// read.
    public static func devicesSubtitle(otherDevices: Int?) -> String? {
        guard let otherDevices else { return nil }
        return otherDevices == 0
            ? ContractCopy.folderPageDevicesOnlyThis
            : fillCopy(ContractCopy.folderPageDevicesCount, ["count": "\(otherDevices + 1)"])
    }

    /// What removing the folder leaves behind. Until the devices are read
    /// the note is conditional: the relay decides.
    public static func removeNote(otherDevices: Int?) -> String {
        switch otherDevices {
        case nil: ContractCopy.folderPageRemoveNoteUnknown
        case 0: ContractCopy.folderPageRemoveNoteLast
        case 1: ContractCopy.folderPageRemoveNoteOne
        case let count?: fillCopy(ContractCopy.folderPageRemoveNoteMany, ["count": "\(count)"])
        }
    }
}
