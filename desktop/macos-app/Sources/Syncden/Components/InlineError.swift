import SwiftUI
import SyncdenKit

/// The inline error for a control's failed request: an alert glyph and a
/// selectable "Couldn't <do>: <detail>" message, placed under the control.
struct InlineError: View {
    @Environment(\.tokens) private var tokens
    let message: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Icon(name: .alert, size: 12).foregroundStyle(tokens.statusError)
            Text(message)
                .font(.system(size: Metrics.fontCaption))
                .foregroundStyle(tokens.statusError)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }
}
