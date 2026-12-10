/// A joined folder's stored rules as the add form knows them.
public enum StoredRules: Equatable, Sendable {
    /// The first read is out.
    case loading
    case known(PatternRules)
    /// The core never learned them (offline, or the relay did not answer).
    case unknown

    public var isKnown: Bool {
        if case .known = self { return true }
        return false
    }

    /// The line under the rules while they are not known.
    public var note: String? {
        switch self {
        case .loading: ContractCopy.addFolderRulesLoading
        case .known: nil
        case .unknown: ContractCopy.addFolderRulesUnknown
        }
    }
}

/// The rules an Add folder form stages: Sync everything except a skip list,
/// or Sync only an include list minus it. Joining a folder other devices
/// sync, they start as its stored rules; an add whose rules the user edited
/// replaces them on every device.
public struct AddFolderRules: Sendable {
    /// The joined folder's stored rules; nil for a new folder, which has
    /// none.
    public private(set) var stored: StoredRules?
    /// The user's edits over the stored rules (or over none). Switching the
    /// mode keeps both lists' text.
    public var draft = PatternRulesDraft()
    /// The reads of `stored` started so far, and the newest of them whose
    /// rules were applied: rules older than those are dropped.
    private var reads = 0
    private var applied = 0

    public init(joining: Bool) {
        stored = joining ? .loading : nil
    }

    /// The rules the draft edits: the joined folder's once known, else none.
    public var base: PatternRules {
        if case let .known(rules) = stored { return rules }
        return PatternRules(ignore: [])
    }

    public var mode: FolderMode { draft.mode(over: base) }
    public var includeText: String { draft.text(\.include, saved: base.include) }
    public var ignoreText: String { draft.text(\.ignore, saved: base.ignore) }

    /// The fields wait for the first read of the stored rules.
    public var loading: Bool { stored == .loading }

    /// The user changed the joined folder's stored rules: the add replaces
    /// them on every device.
    public var replacesStored: Bool { stored?.isKnown == true && draft.isDirty(over: base) }

    /// Sync only waits for an include line naming something, which the core
    /// would refuse the add without.
    public var complete: Bool {
        mode == .except || PatternText.namesSomething(includeText)
    }

    /// What the mode stages, with the count of the list that defines it
    /// (the include lines in Sync only, else the skip lines).
    public var label: String {
        switch mode {
        case .except:
            let count = PatternText.patterns(in: ignoreText).count
            return count == 0
                ? ContractCopy.addFolderPatterns
                : fillCopy(ContractCopy.addFolderPatternsCount, ["count": "\(count)"])
        case .only:
            let count = PatternText.patterns(in: includeText).count
            return count == 0
                ? ContractCopy.addFolderOnlyPatterns
                : fillCopy(ContractCopy.addFolderOnlyPatternsCount, ["count": "\(count)"])
        }
    }

    /// A read of the stored rules starts; its number goes back to `land`.
    public mutating func startRead() -> Int {
        reads += 1
        return reads
    }

    /// The answer of read `read`, nil when the core could not answer. A
    /// failed read keeps rules already known and leaves them unknown
    /// otherwise; a read older than the rules applied is dropped. Returns
    /// whether the rules just became known holding something, so a folded
    /// form can open to show them.
    @discardableResult
    public mutating func land(_ answer: FolderRulesResponse?, read: Int) -> Bool {
        guard let answer, answer.known else {
            if stored?.isKnown != true { stored = .unknown }
            return false
        }
        guard read > applied else { return false }
        applied = read
        let rules = PatternRules(mode: answer.mode, include: answer.include, ignore: answer.ignore)
        var holdsSomething = false
        if stored?.isKnown == true {
            draft.follow(from: base, to: rules)
        } else {
            holdsSomething = rules != PatternRules(ignore: [])
            draft.joinTyped(onto: rules)
        }
        stored = .known(rules)
        return holdsSomething
    }

    /// What the add sends, and whether it replaces the stored rules.
    public var outgoing: (rules: PatternRules, replace: Bool) {
        if replacesStored {
            // Edited stored rules go whole, the include list in either mode,
            // so switching back to Sync only finds it.
            return (draft.rules(over: base), true)
        }
        if stored?.isKnown == true {
            // Left as shown: nothing to join.
            return (PatternRules(ignore: []), false)
        }
        // The include list goes only with Sync only: a folder added to sync
        // everything starts without one.
        let rules = PatternRules(
            mode: mode,
            include: mode == .only ? PatternText.lines(includeText) : [],
            ignore: PatternText.lines(ignoreText)
        )
        return (rules, false)
    }
}
