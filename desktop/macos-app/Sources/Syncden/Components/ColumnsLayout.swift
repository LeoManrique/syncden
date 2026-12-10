import SwiftUI
import SyncdenKit

/// Lays its children out in two columns, the first half on the left and the
/// rest on the right, when two columns of `minColumnWidth` fit; otherwise it
/// stacks them all in order.
struct ColumnsLayout: Layout {
    let minColumnWidth: CGFloat
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
        let width = proposal.width ?? 2 * minColumnWidth + spacing
        return CGSize(width: width, height: columns(width, subviews).map { height($0, width: $1) }.max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
        for (index, (column, columnWidth)) in columns(bounds.width, subviews).enumerated() {
            var y = bounds.minY
            let x = bounds.minX + CGFloat(index) * (columnWidth + spacing)
            for subview in column {
                let size = subview.sizeThatFits(ProposedViewSize(width: columnWidth, height: nil))
                subview.place(at: CGPoint(x: x, y: y), anchor: .topLeading,
                              proposal: ProposedViewSize(width: columnWidth, height: size.height))
                y += size.height + spacing
            }
        }
    }

    /// The columns for `width`, each with its width.
    private func columns(_ width: CGFloat, _ subviews: Subviews) -> [([LayoutSubview], CGFloat)] {
        let all = Array(subviews)
        guard width >= 2 * minColumnWidth + spacing else { return [(all, width)] }
        let half = (all.count + 1) / 2
        let columnWidth = (width - spacing) / 2
        return [(Array(all[..<half]), columnWidth), (Array(all[half...]), columnWidth)]
    }

    private func height(_ column: [LayoutSubview], width: CGFloat) -> CGFloat {
        let heights = column.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return heights.reduce(0, +) + spacing * CGFloat(max(heights.count - 1, 0))
    }
}
