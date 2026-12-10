import Foundation
import Testing
@testable import SyncdenKit

@Test func aSkipListReadsAsItsPatternCount() {
    let row = FolderCopy.rulesRow(PatternRules(mode: .except, include: [], ignore: ["*.log", "tmp"]))
    #expect(row.title == "Ignore patterns (2)")
    #expect(row.detail == ContractCopy.folderPageIgnoreSubtitle)
}

@Test func anIncludeListReadsAsWhatItSyncs() {
    let row = FolderCopy.rulesRow(PatternRules(mode: .only, include: ["*.sav", "saves"], ignore: []))
    #expect(row.title == "Only *.sav, saves")
    #expect(row.detail == ContractCopy.folderPageOnlySubtitle)
}

@Test func theRemoveNoteIsConditionalUntilTheDevicesAreRead() {
    #expect(FolderCopy.removeNote(otherDevices: nil) == ContractCopy.folderPageRemoveNoteUnknown)
    #expect(FolderCopy.removeNote(otherDevices: 0) == ContractCopy.folderPageRemoveNoteLast)
    #expect(FolderCopy.removeNote(otherDevices: 3).contains("3"))
}

@Test func theDevicesSubtitleCountsThisDevice() {
    #expect(FolderCopy.devicesSubtitle(otherDevices: nil) == nil)
    #expect(FolderCopy.devicesSubtitle(otherDevices: 0) == ContractCopy.folderPageDevicesOnlyThis)
    #expect(FolderCopy.devicesSubtitle(otherDevices: 2) == "3 devices")
}

@Test func aFolderWithNoFilesSaysSo() {
    let empty = SyncStats(
        total_files: 0, total_size: 0, synced_files: 0, pending_files: 0, error_files: 0,
        sync_skipped_same_hash: 0, sync_aborted_local_diverged: 0, sync_conflict_copies_created: 0,
        last_changed_at: nil
    )
    #expect(FolderCopy.sizeLine(empty) == ContractCopy.foldersNoFiles)
    #expect(FolderCopy.sizeLine(nil) == nil)
}

@Test func anUnchangedDraftCannotBeSaved() {
    let saved = PatternRules(ignore: ["*.log"])
    #expect(!PatternRulesDraft().canSave(over: saved, busy: false))
    #expect(!PatternRulesDraft(ignore: "*.log\n").canSave(over: saved, busy: false))
}

@Test func anEditedDraftCanBeSavedUnlessASaveIsOut() {
    let saved = PatternRules(ignore: ["*.log"])
    let draft = PatternRulesDraft(ignore: "*.log\ntmp")
    #expect(draft.canSave(over: saved, busy: false))
    #expect(!draft.canSave(over: saved, busy: true))
}

@Test func includeWithNothingToSyncCannotBeSaved() {
    let saved = PatternRules(ignore: [])
    #expect(!PatternRulesDraft(mode: .only, include: "!drafts").canSave(over: saved, busy: false))
    #expect(PatternRulesDraft(mode: .only, include: "notes").canSave(over: saved, busy: false))
}

@Test func aSaveSendsEveryLineOfAnEditedArea() {
    let saved = PatternRules(mode: .only, include: ["notes"], ignore: ["*.log"])
    let rules = PatternRulesDraft(ignore: "*.log\n\ntmp").rules(over: saved)
    #expect(rules == PatternRules(mode: .only, include: ["notes"], ignore: ["*.log", "", "tmp"]))
}
