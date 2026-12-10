import SwiftUI
import SyncdenKit

/// A list with the inspector of its pick beside it, or covering it when too
/// narrow for both. The list stays built underneath, so a pick or a close
/// keeps its scroll, unfolded groups and focus.
struct InspectorSplit<ListContent: View, Panel: View>: View {
    let showsInspector: Bool
    @ViewBuilder var list: () -> ListContent
    @ViewBuilder var inspector: () -> Panel

    var body: some View {
        GeometryReader { geo in
            let narrow = geo.size.width
                < ContractLayout.optionsColumnMinWidth + Metrics.stackSpacing + ContractLayout.fileInspectorWidth
            let covered = narrow && showsInspector
            let beside = showsInspector && !narrow
            ZStack(alignment: .topTrailing) {
                list()
                    .padding(.trailing, beside ? ContractLayout.fileInspectorWidth + Metrics.stackSpacing : 0)
                    .opacity(covered ? 0 : 1)
                    .allowsHitTesting(!covered)
                    .accessibilityHidden(covered)
                if showsInspector {
                    inspector().frame(width: narrow ? nil : ContractLayout.fileInspectorWidth)
                }
            }
        }
    }
}

/// The inspector's frame: "Details" and the close button over its content,
/// which scrolls inside the card. Escape closes it too.
struct InspectorCard<Content: View>: View {
    @Environment(\.tokens) private var tokens
    let onClose: () -> Void
    @ViewBuilder var content: () -> Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text(ContractCopy.filesDetails)
                        .font(.system(size: Metrics.fontTitle, weight: .semibold))
                        .foregroundStyle(tokens.textPrimary)
                    Spacer()
                    Button(action: onClose) {
                        Icon(name: .x, size: 11).foregroundStyle(tokens.textMuted)
                            .frame(width: 22, height: 22).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(ContractCopy.filesClose)
                    .keyboardShortcut(.cancelAction)
                }
                content()
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .card(tokens)
        }
        .scrollIndicators(.never)
    }
}

/// The inspected item: its icon in a tile, its name, and where it sits.
struct InspectorHeader: View {
    @Environment(\.tokens) private var tokens
    let icon: IconName
    let name: String
    let location: String

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: Metrics.radiusControl + 2, style: .continuous)
                    .fill(tokens.surfaceHover)
                Icon(name: icon, size: 16).foregroundStyle(tokens.textSecondary)
            }
            .frame(width: 36, height: 36)
            VStack(alignment: .leading, spacing: 3) {
                Text(name)
                    .font(.system(size: Metrics.fontBody, weight: .semibold))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(2).truncationMode(.middle)
                    .textSelection(.enabled)
                Text(location)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .lineLimit(2).truncationMode(.middle)
            }
        }
    }
}

/// One of the inspector's groups of rows, under its small capitalised title.
struct InspectorGroup<Content: View>: View {
    @Environment(\.tokens) private var tokens
    let title: String
    @ViewBuilder var content: () -> Content

    init(_ title: String, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title.uppercased())
                .font(.system(size: Metrics.fontCaption, weight: .medium))
                .tracking(0.5)
                .foregroundStyle(tokens.textFaint)
            content()
        }
    }
}
