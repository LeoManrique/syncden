import SwiftUI
import SyncdenKit

extension StatusTone {
    /// The tone's colour on the phone: the card's glyph, the notice's mark.
    var color: Color {
        switch self {
        case .error: .red
        case .warning: .orange
        case .busy: .accentColor
        case .fine: .green
        case .quiet: .secondary
        }
    }
}
