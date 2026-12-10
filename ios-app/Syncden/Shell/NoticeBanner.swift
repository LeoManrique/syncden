import SwiftUI
import SyncdenKit

extension View {
    /// The slim notice at the top of a page away from Home's card.
    func noticeBanner() -> some View {
        safeAreaInset(edge: .top, spacing: 0) { NoticeBanner() }
    }
}

/// An app-wide issue (a damaged configuration, a relay refusal, offline)
/// away from Home's card: its card title with Show, which returns to Home
/// with that issue on the card. A folder's own issue shows on its row.
private struct NoticeBanner: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let status = model.status
        if let issue = status.notice {
            let card = status.card(issue)
            HStack(spacing: 10) {
                Image(systemName: card.icon.systemName).foregroundStyle(card.tone.color)
                Text(card.title).font(.footnote).lineLimit(1)
                Spacer(minLength: 8)
                Button(PhoneCopy.show) { model.nav.showIssue(issue.id) }
                    .font(.footnote.weight(.semibold))
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(.bar)
        }
    }
}
