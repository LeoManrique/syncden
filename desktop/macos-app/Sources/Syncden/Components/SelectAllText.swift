import AppKit
import SwiftUI
import SyncdenKit

/// A read-only string whose whole text a single click selects, for the user
/// to copy with ⌘C. One line cut at the end, or with `wraps`, broken anywhere.
/// AppKit, since SwiftUI's `textSelection` only drag-selects.
struct SelectAllText: NSViewRepresentable {
    let text: String
    let font: NSFont
    let color: NSColor
    let tooltip: String
    var wraps = false

    func makeNSView(context: Context) -> SelectAllTextField {
        let field = SelectAllTextField(labelWithString: text)
        // `init(labelWithString:)` returns a label that is not selectable.
        field.isSelectable = true
        // An editable field has no intrinsic width; this one must measure.
        field.isEditable = false
        // Anything but 1 makes the intrinsic size a multi-line measure, so a
        // wrapping field is measured in `sizeThatFits` instead.
        field.maximumNumberOfLines = wraps ? 0 : 1
        field.lineBreakMode = wraps ? .byCharWrapping : .byTruncatingTail
        field.cell?.wraps = wraps
        field.isBezeled = false
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        // A native help tag, since this AppKit view would shadow a SwiftUI `.help`.
        field.toolTip = tooltip
        field.font = font
        field.textColor = color
        field.setContentHuggingPriority(.defaultHigh, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    /// Guarded assignments: this view updates on every theme or model change,
    /// and reassigning `stringValue` tears the field editor down and drops a
    /// live selection.
    func updateNSView(_ field: SelectAllTextField, context: Context) {
        if field.stringValue != text { field.stringValue = text }
        if field.font != font { field.font = font }
        if field.textColor != color { field.textColor = color }
        if field.toolTip != tooltip { field.toolTip = tooltip }
    }

    /// The label's own width, clamped to the proposal so a narrow notice
    /// truncates the text (the click still selects all of it) instead of
    /// pushing the dismiss button out; the message beside it keeps its words.
    /// A wrapping field takes the same width and grows down to fit its lines.
    func sizeThatFits(_ proposal: ProposedViewSize, nsView: SelectAllTextField, context: Context) -> CGSize? {
        guard wraps, let cell = nsView.cell else {
            let ideal = nsView.intrinsicContentSize
            return CGSize(width: min(ideal.width, proposal.width ?? ideal.width), height: ideal.height)
        }
        let unbounded = CGFloat.greatestFiniteMagnitude
        let natural = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: unbounded, height: unbounded))
        let width = min(natural.width, proposal.width ?? natural.width)
        let height = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: width, height: unbounded)).height
        nsView.preferredMaxLayoutWidth = width
        return CGSize(width: width, height: ceil(height))
    }
}

final class SelectAllTextField: NSTextField {
    /// Claims every primary click, which the field editor covering the field
    /// would otherwise take, so each click selects all. A secondary click goes
    /// through to the editor's contextual menu.
    override func hitTest(_ point: NSPoint) -> NSView? {
        if let type = NSApp.currentEvent?.type, type == .rightMouseDown || type == .otherMouseDown {
            return super.hitTest(point)
        }
        guard !isHidden else { return nil }
        return bounds.contains(convert(point, from: superview)) ? self : nil
    }

    /// Selects the whole text. No `super`, whose tracking loop would place a
    /// caret and drag-select.
    override func mouseDown(with event: NSEvent) {
        selectText(nil)
    }
}
