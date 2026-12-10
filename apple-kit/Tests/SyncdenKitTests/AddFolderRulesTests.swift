import Foundation
import Testing
@testable import SyncdenKit

private func answer(_ ignore: [String], mode: FolderMode = .except, include: [String] = [],
                    known: Bool = true) -> FolderRulesResponse {
    FolderRulesResponse(mode: mode, include: include, ignore: ignore, known: known)
}

@Test func aNewFolderSendsWhatWasTyped() {
    var rules = AddFolderRules(joining: false)
    rules.draft.ignore = "*.log\n\ntmp"
    let sent = rules.outgoing
    #expect(sent.rules == PatternRules(mode: .except, include: [], ignore: ["*.log", "", "tmp"]))
    #expect(!sent.replace)
    #expect(rules.label.contains("2"))
}

@Test func aNewFolderToSyncEverythingSendsNoIncludeList() {
    var rules = AddFolderRules(joining: false)
    rules.draft.mode = .only
    rules.draft.include = "saves"
    rules.draft.mode = .except
    #expect(rules.outgoing.rules.include.isEmpty)
}

@Test func includeWithNothingNamedIsNotComplete() {
    var rules = AddFolderRules(joining: false)
    rules.draft.mode = .only
    #expect(!rules.complete)
    rules.draft.include = "saves"
    #expect(rules.complete)
}

@Test func aJoinedFolderLeftAsShownJoinsNothing() {
    var rules = AddFolderRules(joining: true)
    #expect(rules.loading)
    let opens = rules.land(answer(["*.log"]), read: rules.startRead())
    #expect(opens)
    #expect(rules.ignoreText == "*.log")
    #expect(rules.outgoing.rules == PatternRules(ignore: []))
    #expect(!rules.outgoing.replace)
}

@Test func editedStoredRulesReplaceThemWhole() {
    var rules = AddFolderRules(joining: true)
    rules.land(answer(["*.log"], include: ["saves"]), read: rules.startRead())
    rules.draft.ignore = "*.log\ntmp"
    let sent = rules.outgoing
    #expect(sent.replace)
    #expect(sent.rules == PatternRules(mode: .except, include: ["saves"], ignore: ["*.log", "tmp"]))
}

@Test func linesTypedWhileUnknownJoinTheStoredOnes() {
    var rules = AddFolderRules(joining: true)
    rules.land(answer([], known: false), read: rules.startRead())
    #expect(rules.stored == .unknown)
    rules.draft.ignore = "tmp"
    rules.land(answer(["*.log"]), read: rules.startRead())
    #expect(rules.ignoreText == "*.log\ntmp")
}

@Test func anOlderReadNeverLandsOverANewerOne() {
    var rules = AddFolderRules(joining: true)
    let first = rules.startRead()
    let second = rules.startRead()
    rules.land(answer(["new"]), read: second)
    rules.land(answer(["old"]), read: first)
    #expect(rules.base == PatternRules(ignore: ["new"]))
}

@Test func anUntouchedPartFollowsAStoredChange() {
    var rules = AddFolderRules(joining: true)
    rules.land(answer(["*.log"]), read: rules.startRead())
    rules.land(answer(["*.log", "tmp"]), read: rules.startRead())
    #expect(rules.ignoreText == "*.log\ntmp")
    #expect(!rules.replacesStored)
}

@Test func aFailedReadKeepsRulesAlreadyKnown() {
    var rules = AddFolderRules(joining: true)
    rules.land(answer(["*.log"]), read: rules.startRead())
    rules.land(nil, read: rules.startRead())
    #expect(rules.base == PatternRules(ignore: ["*.log"]))
}

@Test func aModeChosenWhileUnknownStaysOnceTheRulesLoad() {
    var rules = AddFolderRules(joining: true)
    rules.draft.mode = .only
    rules.draft.include = "saves"
    let opens = rules.land(answer([]), read: rules.startRead())
    #expect(!opens)
    #expect(rules.mode == .only)
    #expect(rules.label == fillCopy(ContractCopy.addFolderOnlyPatternsCount, ["count": "1"]))
}
