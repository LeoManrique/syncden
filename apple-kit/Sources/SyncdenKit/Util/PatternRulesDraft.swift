import Foundation

/// The user's edits over saved rules, a part each, nil until that control is
/// touched: a nil part shows the saved value, which then follows every
/// change pushed from another device.
public struct PatternRulesDraft: Equatable, Sendable {
    public var mode: FolderMode?
    public var include: String?
    public var ignore: String?

    public init(mode: FolderMode? = nil, include: String? = nil, ignore: String? = nil) {
        self.mode = mode
        self.include = include
        self.ignore = ignore
    }

    /// The mode on screen: the drafted one, else the saved one.
    public func mode(over saved: PatternRules) -> FolderMode { mode ?? saved.mode }

    /// An area's text on screen: its draft, else the saved list.
    public func text(_ part: KeyPath<PatternRulesDraft, String?>, saved: [String]) -> String {
        self[keyPath: part] ?? PatternText.joined(saved)
    }

    /// Whether Save may send the draft: it differs from the saved rules, no
    /// save is out, and in Include some include line names something, since
    /// the core refuses Sync only without one.
    public func canSave(over saved: PatternRules, busy: Bool) -> Bool {
        isDirty(over: saved) && !busy
            && (mode(over: saved) == .except || PatternText.namesSomething(text(\.include, saved: saved.include)))
    }

    /// Some part differs from the saved rules, the lists compared as the
    /// daemon keeps them (blank lines dropped).
    public func isDirty(over saved: PatternRules) -> Bool {
        if let mode, mode != saved.mode { return true }
        if let include, PatternText.patterns(in: include) != saved.include { return true }
        if let ignore, PatternText.patterns(in: ignore) != saved.ignore { return true }
        return false
    }

    /// Each part that moved from `old` to `new` drops onto `new` when its
    /// draft has no edit of its own (it still holds `old`). A part that did
    /// not move keeps its draft as typed, blank lines included.
    public mutating func follow(from old: PatternRules, to new: PatternRules) {
        if new.mode != old.mode, mode == old.mode { mode = nil }
        if Self.follows(include, from: old.include, to: new.include) { include = nil }
        if Self.follows(ignore, from: old.ignore, to: new.ignore) { ignore = nil }
    }

    private static func follows(_ draft: String?, from before: [String], to after: [String]) -> Bool {
        guard let draft, before != after else { return false }
        return PatternText.patterns(in: draft) == before
    }

    /// The draft typed while the stored rules were unknown, once they load as
    /// `saved`: each typed list joins the saved one, so the area shows what
    /// an add would have joined, and a typed mode stays.
    public mutating func joinTyped(onto saved: PatternRules) {
        include = Self.typed(include, onto: saved.include)
        ignore = Self.typed(ignore, onto: saved.ignore)
    }

    private static func typed(_ draft: String?, onto saved: [String]) -> String? {
        guard let draft, !PatternText.patterns(in: draft).isEmpty else { return nil }
        return saved.isEmpty ? draft : PatternText.joined(saved) + "\n" + draft
    }

    /// What a save sends: the drafted parts over the saved ones, every line
    /// of an edited area kept.
    public func rules(over saved: PatternRules) -> PatternRules {
        PatternRules(
            mode: mode ?? saved.mode,
            include: include.map(PatternText.lines) ?? saved.include,
            ignore: ignore.map(PatternText.lines) ?? saved.ignore
        )
    }
}

/// A pattern list's text form: one pattern per line.
public enum PatternText {
    /// The area's text for a saved list.
    public static func joined(_ patterns: [String]) -> String { patterns.joined(separator: "\n") }

    /// Every line of the area, blank ones included: what a save sends. Any
    /// line break counts, a pasted `\r\n` included (one `Character` in Swift).
    public static func lines(_ text: String) -> [String] {
        text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).map(String.init)
    }

    /// The lines that carry a pattern, as the daemon keeps them once it drops
    /// the blank ones: what the area is compared and counted by.
    public static func patterns(in text: String) -> [String] {
        lines(text).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
    }

    /// An include list names something to sync: some line is a pattern that
    /// is not a `!` exception. Sync only without one is refused.
    public static func namesSomething(_ text: String) -> Bool {
        patterns(in: text).contains { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("!") }
    }
}
