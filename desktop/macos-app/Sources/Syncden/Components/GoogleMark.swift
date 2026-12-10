import SwiftUI
import SyncdenKit

/// The Google "G" sign-in mark, the one multi-colour icon. It is drawn from
/// Google's 20×20 logo asset, since the SwiftPM target ships no resources. Its
/// brand fills ignore `foregroundStyle`: the guidelines forbid recolouring it.
struct GoogleMark: View {
    var size: CGFloat = 16

    var body: some View {
        ZStack {
            MarkSegment(.blue).fill(Brand.googleBlue)
            MarkSegment(.green).fill(Brand.googleGreen)
            MarkSegment(.yellow).fill(Brand.googleYellow)
            MarkSegment(.red).fill(Brand.googleRed)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// One coloured quarter of the mark in the asset's 20×20 logo box, scaled
/// uniformly into the rect it is given (from the rect's origin).
private struct MarkSegment: Shape {
    enum Segment { case blue, green, yellow, red }

    private static let designBox: CGFloat = 20
    let segment: Segment

    init(_ segment: Segment) { self.segment = segment }

    func path(in rect: CGRect) -> Path {
        var path = Path()
        switch segment {
        case .blue: Self.blue(&path)
        case .green: Self.green(&path)
        case .yellow: Self.yellow(&path)
        case .red: Self.red(&path)
        }
        let scale = min(rect.width, rect.height) / Self.designBox
        let transform = CGAffineTransform(translationX: rect.minX, y: rect.minY)
            .scaledBy(x: scale, y: scale)
        return path.applying(transform)
    }

    // The right arm and the bar.
    private static func blue(_ path: inout Path) {
        path.move(to: CGPoint(x: 19.6, y: 10.2273))
        path.addCurve(to: CGPoint(x: 19.4182, y: 8.1818), control1: CGPoint(x: 19.6, y: 9.5182), control2: CGPoint(x: 19.5364, y: 8.8364))
        path.addLine(to: CGPoint(x: 10, y: 8.1818))
        path.addLine(to: CGPoint(x: 10, y: 12.05))
        path.addLine(to: CGPoint(x: 15.3818, y: 12.05))
        path.addCurve(to: CGPoint(x: 13.3864, y: 15.0682), control1: CGPoint(x: 15.15, y: 13.3), control2: CGPoint(x: 14.4455, y: 14.3591))
        path.addLine(to: CGPoint(x: 13.3864, y: 17.5773))
        path.addLine(to: CGPoint(x: 16.6182, y: 17.5773))
        path.addCurve(to: CGPoint(x: 19.6, y: 10.2273), control1: CGPoint(x: 18.5091, y: 15.8364), control2: CGPoint(x: 19.6, y: 13.2727))
        path.closeSubpath()
    }

    // The bottom arc.
    private static func green(_ path: inout Path) {
        path.move(to: CGPoint(x: 10, y: 20))
        path.addCurve(to: CGPoint(x: 16.6181, y: 17.5773), control1: CGPoint(x: 12.7, y: 20), control2: CGPoint(x: 14.9636, y: 19.1045))
        path.addLine(to: CGPoint(x: 13.3863, y: 15.0682))
        path.addCurve(to: CGPoint(x: 10, y: 16.0227), control1: CGPoint(x: 12.4909, y: 15.6682), control2: CGPoint(x: 11.3454, y: 16.0227))
        path.addCurve(to: CGPoint(x: 4.4045, y: 11.9), control1: CGPoint(x: 7.3954, y: 16.0227), control2: CGPoint(x: 5.1909, y: 14.2636))
        path.addLine(to: CGPoint(x: 1.0636, y: 11.9))
        path.addLine(to: CGPoint(x: 1.0636, y: 14.4909))
        path.addCurve(to: CGPoint(x: 10, y: 20), control1: CGPoint(x: 2.7091, y: 17.7591), control2: CGPoint(x: 6.0909, y: 20))
        path.closeSubpath()
    }

    // The left arc.
    private static func yellow(_ path: inout Path) {
        path.move(to: CGPoint(x: 4.4045, y: 11.9))
        path.addCurve(to: CGPoint(x: 4.0909, y: 10), control1: CGPoint(x: 4.2045, y: 11.3), control2: CGPoint(x: 4.0909, y: 10.6591))
        path.addCurve(to: CGPoint(x: 4.4045, y: 8.1), control1: CGPoint(x: 4.0909, y: 9.3409), control2: CGPoint(x: 4.2045, y: 8.7))
        path.addLine(to: CGPoint(x: 4.4045, y: 5.5091))
        path.addLine(to: CGPoint(x: 1.0636, y: 5.5091))
        path.addCurve(to: CGPoint(x: 0, y: 10), control1: CGPoint(x: 0.3864, y: 6.8591), control2: CGPoint(x: 0, y: 8.3864))
        path.addCurve(to: CGPoint(x: 1.0636, y: 14.4909), control1: CGPoint(x: 0, y: 11.6136), control2: CGPoint(x: 0.3864, y: 13.1409))
        path.addLine(to: CGPoint(x: 4.4045, y: 11.9))
        path.closeSubpath()
    }

    // The top arc.
    private static func red(_ path: inout Path) {
        path.move(to: CGPoint(x: 10, y: 3.9773))
        path.addCurve(to: CGPoint(x: 13.8227, y: 5.4727), control1: CGPoint(x: 11.4681, y: 3.9773), control2: CGPoint(x: 12.7863, y: 4.4818))
        path.addLine(to: CGPoint(x: 16.6909, y: 2.6045))
        path.addCurve(to: CGPoint(x: 10, y: 0), control1: CGPoint(x: 14.9591, y: 0.9909), control2: CGPoint(x: 12.6954, y: 0))
        path.addCurve(to: CGPoint(x: 1.0636, y: 5.5091), control1: CGPoint(x: 6.0909, y: 0), control2: CGPoint(x: 2.7091, y: 2.2409))
        path.addLine(to: CGPoint(x: 4.4045, y: 8.1))
        path.addCurve(to: CGPoint(x: 10, y: 3.9773), control1: CGPoint(x: 5.1909, y: 5.7364), control2: CGPoint(x: 7.3954, y: 3.9773))
        path.closeSubpath()
    }
}
