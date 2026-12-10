import SwiftUI
import SyncdenKit

/// The frame every sheet uses: a `sheetWidth` panel centred over a scrim, with
/// a title, a close button and a footer of buttons. Escape (the close button's
/// `.cancelAction`) and a scrim click close it.
struct SheetContainer<Content: View, Footer: View>: View {
    @Environment(\.tokens) private var tokens
    let title: String
    var subtitle: String?
    let onClose: () -> Void
    @ViewBuilder var content: () -> Content
    @ViewBuilder var footer: () -> Footer

    var body: some View {
        ZStack {
            Color.black.opacity(0.4)
                .ignoresSafeArea()
                .contentShape(Rectangle())
                .onTapGesture(perform: onClose)
            panel.padding(40)
        }
    }

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: Metrics.radiusCard, style: .continuous)
    }

    private var panel: some View {
        VStack(spacing: 0) {
            header
            Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
            // As tall as its content while that fits the window, scrolling
            // once it does not, so the header and the footer always show.
            ViewThatFits(in: .vertical) {
                padded(content())
                ScrollView { padded(content()) }
            }
            Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
            HStack(spacing: 8) { footer() }
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.horizontal, 16).padding(.vertical, 12)
        }
        .frame(width: ContractLayout.sheetWidth)
        .background(tokens.bgSecondary)
        .clipShape(shape)
        .overlay(shape.stroke(tokens.surfaceBorderStrong, lineWidth: 1))
        .shadow(color: .black.opacity(0.35), radius: 24, y: 8)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel(title)
    }

    private func padded(_ content: Content) -> some View {
        VStack(alignment: .leading, spacing: 16) { content }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var header: some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: Metrics.fontTitle, weight: .semibold))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1).truncationMode(.middle)
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: Metrics.fontLabel))
                        .foregroundStyle(tokens.textMuted)
                        .lineLimit(1).truncationMode(.middle)
                }
            }
            Spacer(minLength: 8)
            Button(action: onClose) {
                Icon(name: .x, size: 11)
                    .foregroundStyle(tokens.textSecondary)
                    .frame(width: 24, height: 24)
                    .background(tokens.surfaceBorder)
                    .clipShape(Circle())
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .help(ContractCopy.addFolderClose)
            .accessibilityLabel(ContractCopy.addFolderClose)
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
    }
}
