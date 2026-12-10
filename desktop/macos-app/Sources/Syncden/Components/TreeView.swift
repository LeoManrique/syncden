import SwiftUI
import Observation
import SyncdenKit

/// Expand/collapse state owned by a screen and shared with its `TreeView`, as
/// opaque `"<syncFolder>:<path>"` keys. The screen seeds it once, when its rows
/// first arrive, so a Collapse All sticks until the screen is left.
@MainActor @Observable
final class TreeState {
    var expanded: Set<String> = []
    private(set) var seeded = false

    /// The first expansion, once: a later call changes nothing.
    func seed(_ keys: [String]) {
        guard !seeded else { return }
        seeded = true
        expanded = Set(keys)
    }

    func toggle(_ key: String) {
        if expanded.contains(key) { expanded.remove(key) } else { expanded.insert(key) }
    }

    /// Sets the expansion set outright: every folder key (Expand All) or
    /// none (Collapse All). An explicit choice counts as the seed, so one
    /// made before any rows arrived is kept when they do, never overwritten.
    func setExpanded(_ keys: [String]) {
        seeded = true
        expanded = Set(keys)
    }
}

/// Recursive expandable tree, generic over the leaf payload `T`; `fileRow`
/// builds a leaf's row from the file and its indent in points. With
/// `groupTrailing`, each root's row ends with that content and its name reads
/// medium. Every row is a Tab stop with a keyboard-only focus ring; a folder
/// row toggles on Space or Return, a leaf runs `onActivate`.
struct TreeView<T, Row: View, GroupTrailing: View>: View {
    let roots: [TreeNode<T>]
    let state: TreeState
    let onActivate: (T) -> Void
    let groupTrailing: ((TreeNode<T>) -> GroupTrailing)?
    let fileRow: (T, CGFloat) -> Row
    @FocusState private var focusedRow: String?

    init(
        roots: [TreeNode<T>],
        state: TreeState,
        onActivate: @escaping (T) -> Void,
        @ViewBuilder groupTrailing: @escaping (TreeNode<T>) -> GroupTrailing,
        @ViewBuilder fileRow: @escaping (T, CGFloat) -> Row
    ) {
        self.init(roots: roots, state: state, onActivate: onActivate, optionalGroupTrailing: groupTrailing,
                  fileRow: fileRow)
    }

    fileprivate init(
        roots: [TreeNode<T>],
        state: TreeState,
        onActivate: @escaping (T) -> Void,
        optionalGroupTrailing groupTrailing: ((TreeNode<T>) -> GroupTrailing)?,
        fileRow: @escaping (T, CGFloat) -> Row
    ) {
        self.roots = roots
        self.state = state
        self.onActivate = onActivate
        self.groupTrailing = groupTrailing
        self.fileRow = fileRow
    }

    var body: some View {
        ScrollViewReader { proxy in
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(roots) { root in
                    TreeNodeView(node: root, level: 0, state: state, focus: $focusedRow, onActivate: onActivate,
                                 groupTrailing: groupTrailing, fileRow: fileRow)
                }
            }
            // macOS does not scroll a keyboard-focused custom view into view
            // on its own.
            .onChange(of: focusedRow) { _, id in
                if let id { proxy.scrollTo(id) }
            }
        }
    }
}

extension TreeView where GroupTrailing == EmptyView {
    /// A tree whose roots are plain folders.
    init(
        roots: [TreeNode<T>],
        state: TreeState,
        onActivate: @escaping (T) -> Void,
        @ViewBuilder fileRow: @escaping (T, CGFloat) -> Row
    ) {
        self.init(roots: roots, state: state, onActivate: onActivate, optionalGroupTrailing: nil, fileRow: fileRow)
    }
}

private struct TreeNodeView<T, Row: View, GroupTrailing: View>: View {
    @Environment(\.tokens) private var tokens
    let node: TreeNode<T>
    let level: Int
    let state: TreeState
    let focus: FocusState<String?>.Binding
    let onActivate: (T) -> Void
    let groupTrailing: ((TreeNode<T>) -> GroupTrailing)?
    let fileRow: (T, CGFloat) -> Row

    private var indent: CGFloat { CGFloat(level) * ContractLayout.treeIndentStep + ContractLayout.treeIndentBase }
    private var isOpen: Bool { state.expanded.contains(node.id) }
    /// The row's trailing content when it heads a group.
    private var trailing: ((TreeNode<T>) -> GroupTrailing)? { level == 0 ? groupTrailing : nil }

    var body: some View {
        if node.isFolder {
            folderRow
            if isOpen {
                ForEach(node.children) { child in
                    TreeNodeView(node: child, level: level + 1, state: state, focus: focus, onActivate: onActivate,
                                 groupTrailing: groupTrailing, fileRow: fileRow)
                }
            }
        } else if let file = node.file {
            fileRow(file, indent)
                .treeRow(id: node.id, focus: focus)
                .onKeyPress(.space) { onActivate(file); return .handled }
                .onKeyPress(.return) { onActivate(file); return .handled }
        }
    }

    /// The disclosure row. Not a `Button`: on macOS a button is Tab-reachable
    /// only with keyboard navigation enabled system-wide, and a `.focusable()`
    /// wrapper around one does not forward Space to it. A click toggles it
    /// anywhere but on a group's trailing content.
    private var folderRow: some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                Icon(name: .chevronRight, size: 10)
                    .foregroundStyle(tokens.textMuted)
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
                    .opacity(node.children.isEmpty ? 0 : 1)
                Icon(name: isOpen ? .folderOpen : .folderClosed, size: 14)
                    .foregroundStyle(tokens.statusWarning)
                Text(node.name)
                    .font(.system(size: 13, weight: trailing == nil ? .regular : .medium))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            .contentShape(Rectangle())
            .onTapGesture { toggle() }
            if let trailing { trailing(node) }
        }
        .padding(.vertical, 4)
        .padding(.leading, indent)
        .padding(.trailing, 8)
        .treeRow(id: node.id, focus: focus)
        .onKeyPress(.space) { toggle(); return .handled }
        .onKeyPress(.return) { toggle(); return .handled }
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { toggle() }
    }

    private func toggle() { state.toggle(node.id) }
}

private extension View {
    /// The tree's row contract: a Tab stop regardless of the system's
    /// keyboard-navigation setting (`.focusable()`'s default interactions
    /// include `.edit`, which a focus movement always reaches), the
    /// keyboard-only focus ring, and an id the scroll-into-view can find.
    /// `.focusable()` has to precede the row's `onKeyPress` handlers.
    func treeRow(id: String, focus: FocusState<String?>.Binding) -> some View {
        contentShape(Rectangle())
            .focusable()
            .focused(focus, equals: id)
            .keyboardFocusRing(focus.wrappedValue == id)
            .id(id)
    }
}
