import SwiftUI

/// A row of filter chips, scrolling sideways when it is wider than the
/// screen: Activity's folder filter, the Files tab's status filter.
struct FilterChips<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) { content() }
                .padding(.horizontal)
                .padding(.vertical, 6)
        }
        .scrollIndicators(.never)
    }
}

/// One chip, with how many items it matches when that is known: filled
/// while it is the filter in use. A screen reader hears it as a selected
/// button.
struct FilterChip: View {
    let label: String
    var count: Int?
    let selected: Bool
    let action: () -> Void

    var body: some View {
        if selected {
            button.buttonStyle(.borderedProminent)
        } else {
            button.buttonStyle(.bordered).tint(.secondary)
        }
    }

    private var button: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(label)
                if let count {
                    Text("\(count)").monospacedDigit().opacity(0.7)
                }
            }
            .lineLimit(1)
        }
        .buttonBorderShape(.capsule)
        .controlSize(.small)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
