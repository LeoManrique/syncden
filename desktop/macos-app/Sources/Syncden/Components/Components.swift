import SwiftUI
import SyncdenKit

// MARK: - Icon

/// Renders a catalog glyph as an SF Symbol. Color follows the surrounding
/// `foregroundStyle`; size via `size`. `google`, the catalog's one
/// multi-colour icon, is the drawn `GoogleMark` with its fixed brand fills.
struct Icon: View {
    let name: IconName
    var size: CGFloat = 16
    var weight: Font.Weight = .medium

    var body: some View {
        if name == .google {
            GoogleMark(size: size)
        } else {
            Image(systemName: name.systemName)
                .font(.system(size: size, weight: weight))
        }
    }
}

// MARK: - Card

extension View {
    /// The card surface: `bgSecondary`, a 1 pt `surfaceBorder` stroke and
    /// `Metrics.radiusCard` corners. `border` swaps the stroke's colour, never
    /// its weight.
    func card(_ tokens: Tokens, border: Color? = nil) -> some View {
        background(tokens.bgSecondary)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusCard, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: Metrics.radiusCard, style: .continuous)
                    .stroke(border ?? tokens.surfaceBorder, lineWidth: 1)
            )
    }
}

// MARK: - Text field

extension View {
    /// The app's standard text-input chrome (plain field, 13pt, padded,
    /// bg-primary fill, 1px strong border, control-radius corners).
    func tokenFieldStyle(_ tokens: Tokens) -> some View {
        textFieldStyle(.plain)
            .font(.system(size: Metrics.fontBody))
            .padding(.horizontal, 8).padding(.vertical, 5)
            .background(tokens.bgPrimary)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
            .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl).stroke(tokens.surfaceBorderStrong, lineWidth: 1))
    }
}

// MARK: - Badge

enum BadgeKind { case success, warning, neutral }

struct Badge: View {
    @Environment(\.tokens) private var tokens
    let text: String
    var kind: BadgeKind = .neutral

    var body: some View {
        Text(text)
            .font(.system(size: 12, weight: .medium))
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .foregroundStyle(foreground)
            .background(background)
            .clipShape(Capsule())
    }

    private var foreground: Color {
        switch kind {
        case .success: return tokens.statusSuccess
        case .warning: return tokens.statusWarning
        case .neutral: return tokens.textSecondary
        }
    }

    private var background: Color {
        switch kind {
        case .success: return tokens.statusSuccessBg
        case .warning: return tokens.statusWarningBg
        case .neutral: return tokens.surfaceBorder
        }
    }
}

// MARK: - EmptyState

struct EmptyState<Content: View>: View {
    @Environment(\.tokens) private var tokens
    var icon: IconName?
    let title: String
    var description: String?
    @ViewBuilder var content: () -> Content

    init(
        icon: IconName? = nil,
        title: String,
        description: String? = nil,
        @ViewBuilder content: @escaping () -> Content = { EmptyView() }
    ) {
        self.icon = icon
        self.title = title
        self.description = description
        self.content = content
    }

    var body: some View {
        VStack(spacing: 8) {
            if let icon {
                Icon(name: icon, size: 48)
                    .foregroundStyle(tokens.textPrimary.opacity(0.3))
                    .padding(.bottom, 8)
            }
            Text(title)
                .font(.system(size: 14))
                .foregroundStyle(tokens.textSecondary)
            if let description {
                Text(description)
                    .font(.system(size: 12))
                    .foregroundStyle(tokens.textFaint)
                    .multilineTextAlignment(.center)
            }
            content()
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
        .padding(.horizontal, 24)
    }
}

// MARK: - Skeleton

struct Skeleton: View {
    @Environment(\.tokens) private var tokens
    var height: CGFloat = 16
    var width: CGFloat? = nil
    @State private var shimmer = false

    var body: some View {
        RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous)
            .fill(tokens.bgElevated)
            .frame(width: width, height: height)
            .frame(maxWidth: width == nil ? .infinity : nil)
            .opacity(shimmer ? 0.55 : 1)
            .animation(.easeInOut(duration: 0.75).repeatForever(autoreverses: true), value: shimmer)
            .onAppear { shimmer = true }
    }
}

// MARK: - PulseDot

/// A small dot fading in and out: the Activity page's "Updates paused" marker.
struct PulseDot: View {
    let color: Color
    @State private var dim = false

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 6, height: 6)
            .opacity(dim ? 0.4 : 1)
            .animation(.easeInOut(duration: 1).repeatForever(autoreverses: true), value: dim)
            .onAppear { dim = true }
    }
}

// MARK: - SectionHeader

struct SectionHeader<Trailing: View>: View {
    @Environment(\.tokens) private var tokens
    var icon: IconName?
    let title: String
    var subtitle: String?
    @ViewBuilder var trailing: () -> Trailing

    init(
        icon: IconName? = nil,
        title: String,
        subtitle: String? = nil,
        @ViewBuilder trailing: @escaping () -> Trailing = { EmptyView() }
    ) {
        self.icon = icon
        self.title = title
        self.subtitle = subtitle
        self.trailing = trailing
    }

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    if let icon {
                        Icon(name: icon, size: 14)
                            .foregroundStyle(tokens.textPrimary.opacity(0.5))
                    }
                    Text(title)
                        .font(.system(size: Metrics.fontTitle, weight: .semibold))
                        .foregroundStyle(tokens.textPrimary)
                        .lineLimit(1)
                }
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: 12))
                        .foregroundStyle(tokens.textMuted)
                }
            }
            Spacer(minLength: 8)
            trailing()
        }
    }
}

// MARK: - SpinnerIcon

/// A spinning sync glyph for in-flight states.
struct SpinnerIcon: View {
    var size: CGFloat = 16
    @State private var spin = false
    var body: some View {
        Icon(name: .sync, size: size)
            .rotationEffect(.degrees(spin ? 360 : 0))
            .animation(.linear(duration: 1).repeatForever(autoreverses: false), value: spin)
            .onAppear { spin = true }
    }
}

// MARK: - StatusGlyph

/// The large round mark of Home's status card: the tone's colour on its
/// tinted disc, a spinner instead of the icon while busy.
struct StatusGlyph: View {
    @Environment(\.tokens) private var tokens
    let icon: IconName
    let tone: StatusTone
    var size: CGFloat = 48

    var body: some View {
        ZStack {
            Circle().fill(tokens[keyPath: tone.background])
            Group {
                if tone == .busy {
                    SpinnerIcon(size: size * 0.42)
                } else {
                    Icon(name: icon, size: size * 0.42, weight: .semibold)
                }
            }
            .foregroundStyle(tokens[keyPath: tone.color])
        }
        .frame(width: size, height: size)
    }
}

// MARK: - BrandMark

/// The accent square with the sync glyph: the sidebar's brand and the top of
/// the sign-in card.
struct BrandMark: View {
    @Environment(\.tokens) private var tokens
    var size: CGFloat = 32

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size / 4, style: .continuous).fill(tokens.accentPrimary)
            Icon(name: .sync, size: size / 2).foregroundStyle(tokens.bgPrimary)
        }
        .frame(width: size, height: size)
    }
}

// MARK: - ToneMark

/// The small mark beside a status in a few words: a dot in the tone's
/// colour, a spinner while busy. The sidebar's status line and the
/// connection pill use it.
struct ToneMark: View {
    @Environment(\.tokens) private var tokens
    let tone: StatusTone

    var body: some View {
        let color = tokens[keyPath: tone.color]
        if tone == .busy {
            SpinnerIcon(size: 9).foregroundStyle(color)
        } else {
            Circle().fill(color).frame(width: 6, height: 6)
        }
    }
}

// MARK: - IndeterminateBar

/// A thin bar with a segment sliding across: progress without a percentage,
/// since the sync service reports files left, not bytes moved.
struct IndeterminateBar: View {
    @Environment(\.tokens) private var tokens
    @State private var phase: CGFloat = 0

    var body: some View {
        GeometryReader { geo in
            let segment = geo.size.width * 0.35
            ZStack(alignment: .leading) {
                Capsule().fill(tokens.surfaceHover)
                Capsule()
                    .fill(tokens.accentPrimary)
                    .frame(width: segment)
                    .offset(x: phase * (geo.size.width + segment) - segment)
            }
            .clipShape(Capsule())
        }
        .frame(height: 3)
        .onAppear {
            withAnimation(.easeInOut(duration: 1.4).repeatForever(autoreverses: false)) { phase = 1 }
        }
    }
}

// MARK: - LinkButton

/// A text link: label-size, medium weight, in `color` (the accent unless
/// the caller quiets it).
struct LinkButton: View {
    @Environment(\.tokens) private var tokens
    let title: String
    var color: KeyPath<Tokens, Color> = \.accentPrimary
    let action: () -> Void

    init(_ title: String, color: KeyPath<Tokens, Color> = \.accentPrimary, action: @escaping () -> Void) {
        self.title = title
        self.color = color
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: Metrics.fontLabel, weight: .medium))
                .foregroundStyle(tokens[keyPath: color])
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - FlowLayout

/// Left-to-right wrapping layout: each subview keeps its ideal (single-line)
/// size and wraps to a new row when the current one would overflow the
/// available width.
struct FlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, rowHeight: CGFloat = 0, widest: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > maxWidth {
                widest = max(widest, x - spacing)
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
        widest = max(widest, x - spacing)
        return CGSize(width: maxWidth.isFinite ? maxWidth : max(widest, 0), height: y + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
        var x = bounds.minX, y = bounds.minY, rowHeight: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > bounds.minX, x + size.width > bounds.maxX {
                x = bounds.minX
                y += rowHeight + spacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: x, y: y), anchor: .topLeading, proposal: ProposedViewSize(size))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

// MARK: - ProgressBar

struct ProgressBar: View {
    @Environment(\.tokens) private var tokens
    let percent: Double
    var warning: Bool = false

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(tokens.surfaceHover)
                Capsule()
                    .fill(warning ? tokens.statusWarning : tokens.accentPrimary)
                    .frame(width: max(0, min(1, percent / 100)) * geo.size.width)
            }
        }
        .frame(height: 6)
    }
}

// MARK: - Primary / secondary button styles

struct PrimaryButtonStyle: ButtonStyle {
    @Environment(\.tokens) private var tokens
    var disabled: Bool = false
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .padding(.horizontal, 12).padding(.vertical, 5)
            .foregroundStyle(tokens.bgPrimary)
            .background(tokens.accentPrimary.opacity(disabled ? 0.5 : (configuration.isPressed ? 0.85 : 1)))
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
    }
}

/// The destructive button: the error tint at rest, solid error while
/// pressed; `.disabled` dims it to 50 % like the outline button.
struct DangerButtonStyle: ButtonStyle {
    @Environment(\.tokens) private var tokens
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .padding(.horizontal, 12).padding(.vertical, 5)
            .foregroundStyle(configuration.isPressed ? Color.white : tokens.statusError)
            .background(configuration.isPressed ? tokens.statusError : tokens.statusErrorBg)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
            .opacity(isEnabled ? 1 : 0.5)
    }
}

/// The outline button; `.disabled` dims it to 50 %, so a control that
/// stopped responding also looks it.
struct SecondaryButtonStyle: ButtonStyle {
    @Environment(\.tokens) private var tokens
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .padding(.horizontal, 12).padding(.vertical, 5)
            .foregroundStyle(tokens.textPrimary)
            .background(configuration.isPressed ? tokens.surfaceHover : tokens.bgElevated)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous).stroke(tokens.surfaceBorderStrong, lineWidth: 1))
            .opacity(isEnabled ? 1 : 0.5)
    }
}

struct GhostButtonStyle: ButtonStyle {
    @Environment(\.tokens) private var tokens
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .padding(.horizontal, 10).padding(.vertical, 5)
            .foregroundStyle(configuration.isPressed ? tokens.textPrimary : tokens.textSecondary)
            .background(configuration.isPressed ? tokens.surfaceHover : .clear)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
            .opacity(isEnabled ? 1 : 0.5)
    }
}

// MARK: - TokenPill / StatusPill

/// A small capsule chip in token colors, the primitive behind the app's
/// status and label pills. `dot` prepends a status dot; `monospaced` is for
/// numeric chips.
struct TokenPill: View {
    @Environment(\.tokens) private var tokens
    let text: String
    var color: KeyPath<Tokens, Color> = \.textSecondary
    var bg: KeyPath<Tokens, Color> = \.surfaceBorder
    var dot = false
    var monospaced = false

    var body: some View {
        HStack(spacing: 4) {
            if dot { PulseDot(color: tokens[keyPath: color]) }
            Text(text).font(.system(size: Metrics.fontCaption, weight: .medium,
                                    design: monospaced ? .monospaced : .default))
        }
        .foregroundStyle(tokens[keyPath: color])
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(tokens[keyPath: bg])
        .clipShape(Capsule())
    }
}

/// A status chip rendered from a domain `StatusStyle` (Files screen, etc.).
struct StatusPill: View {
    let style: FileStatusStyle
    var body: some View {
        TokenPill(text: style.label, color: style.color, bg: style.bgColor)
    }
}

// MARK: - TreeToolbar

/// The Expand All and Collapse All bar over a file tree, with the file
/// count. Both buttons disable while there is no directory to open.
struct TreeToolbar: View {
    @Environment(\.tokens) private var tokens
    let onExpandAll: () -> Void
    let onCollapseAll: () -> Void
    let countLabel: String
    var disabled = false

    var body: some View {
        HStack(spacing: 12) {
            Button(ContractCopy.filesExpandAll, action: onExpandAll).buttonStyle(GhostButtonStyle()).disabled(disabled)
            Button(ContractCopy.filesCollapseAll, action: onCollapseAll).buttonStyle(GhostButtonStyle()).disabled(disabled)
            Spacer()
            Text(countLabel).font(.system(size: Metrics.fontLabel)).foregroundStyle(tokens.textMuted)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }
}

// MARK: - InlineBanner

enum BannerKind { case info, warning, error }

/// Inline notice in its status colours: an icon and the message, with an
/// optional trailing action, content under the message and dismiss. A short
/// action goes beside the message; something wide goes under it.
struct InlineBanner<Trailing: View, Below: View>: View {
    @Environment(\.tokens) private var tokens
    let kind: BannerKind
    let icon: IconName
    let message: String
    var onDismiss: (() -> Void)?
    @ViewBuilder var trailing: () -> Trailing
    @ViewBuilder var below: () -> Below

    init(
        kind: BannerKind,
        icon: IconName,
        message: String,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder trailing: @escaping () -> Trailing = { EmptyView() },
        @ViewBuilder below: @escaping () -> Below = { EmptyView() }
    ) {
        self.kind = kind
        self.icon = icon
        self.message = message
        self.onDismiss = onDismiss
        self.trailing = trailing
        self.below = below
    }

    /// With content under the message the row aligns to its top, so the
    /// glyph and the close button stay beside the message's first line.
    private var hasBelow: Bool { Below.self != EmptyView.self }

    private var fg: Color {
        switch kind {
        case .info: return tokens.statusInfo
        case .warning: return tokens.statusWarning
        case .error: return tokens.statusError
        }
    }

    private var bg: Color {
        switch kind {
        case .info: return tokens.statusInfoBg
        case .warning: return tokens.statusWarningBg
        case .error: return tokens.statusErrorBg
        }
    }

    private var strokeOpacity: Double { kind == .info ? 0.2 : 0.3 }

    var body: some View {
        HStack(alignment: hasBelow ? .top : .center, spacing: 12) {
            Icon(name: icon, size: 16).foregroundStyle(fg)
            VStack(alignment: .leading, spacing: 8) {
                Text(message).font(.system(size: Metrics.fontBody, weight: .medium)).foregroundStyle(tokens.textPrimary)
                below()
            }
            trailing()
            Spacer()
            if let onDismiss {
                Button(action: onDismiss) { Icon(name: .x, size: 14).foregroundStyle(tokens.textFaint) }
                    .buttonStyle(.plain)
                    .help(ContractCopy.homeDismiss)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(bg)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusBanner, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Metrics.radiusBanner).stroke(fg.opacity(strokeOpacity), lineWidth: 1))
    }
}

// MARK: - TokenDivider

/// A one-point rule in the surface border's colour.
struct TokenDivider: View {
    @Environment(\.tokens) private var tokens

    var body: some View {
        Rectangle().fill(tokens.surfaceBorder).frame(height: 1)
    }
}

// MARK: - CardSection

/// A padded card whose children stack with the standard spacing.
struct CardSection<Content: View>: View {
    @Environment(\.tokens) private var tokens
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) { content() }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .card(tokens)
    }
}

// MARK: - ListCard / DividedRows

/// A card with a `SectionHeader` on top, its controls in `trailing`, and
/// rows separated by rules under it. Rows bring their own padding.
struct ListCard<Trailing: View, Content: View>: View {
    @Environment(\.tokens) private var tokens
    var icon: IconName?
    let title: String
    var subtitle: String?
    @ViewBuilder var trailing: () -> Trailing
    @ViewBuilder var content: () -> Content

    init(
        icon: IconName? = nil,
        title: String,
        subtitle: String? = nil,
        @ViewBuilder trailing: @escaping () -> Trailing = { EmptyView() },
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.icon = icon
        self.title = title
        self.subtitle = subtitle
        self.trailing = trailing
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeader(icon: icon, title: title, subtitle: subtitle, trailing: trailing)
                .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 10)
            TokenDivider()
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(tokens)
    }
}

/// Rows of a list, each followed by a rule except the last. A row keeps its
/// identity (and its state) by its item's id while rows come and go. Lazy,
/// so a list of thousands only builds the rows on screen.
struct DividedRows<Item, ID: Hashable, Row: View>: View {
    let items: [Item]
    let id: KeyPath<Item, ID>
    @ViewBuilder let row: (Item) -> Row

    var body: some View {
        let last = items.last.map { $0[keyPath: id] }
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(items, id: id) { item in
                row(item)
                if item[keyPath: id] != last { TokenDivider() }
            }
        }
    }
}

// MARK: - StatusLead

/// A row's lead: its status glyph on a square tinted in the status colour.
struct StatusLead: View {
    @Environment(\.tokens) private var tokens
    let style: StatusStyle

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous)
                .fill(tokens[keyPath: style.bgColor]).frame(width: 26, height: 26)
            Icon(name: style.icon, size: 13).foregroundStyle(tokens[keyPath: style.color])
        }
    }
}

// MARK: - IconLabel

/// A label with its icon, inside the standard button styles.
struct IconLabel: View {
    let title: String
    let icon: IconName

    init(_ title: String, icon: IconName) {
        self.title = title
        self.icon = icon
    }

    var body: some View {
        HStack(spacing: 6) {
            Icon(name: icon, size: 12)
            Text(title)
        }
    }
}

// MARK: - FormField

/// A labelled field: the label over the control, an optional hint under it.
struct FormField<Control: View>: View {
    @Environment(\.tokens) private var tokens
    let label: String
    var hint: String?
    @ViewBuilder var control: () -> Control

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label)
                .font(.system(size: Metrics.fontLabel, weight: .medium))
                .foregroundStyle(tokens.textSecondary)
            control()
            if let hint {
                Text(hint)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

// MARK: - ReadOnlyField

/// A value that can't be changed, in a field's place: selectable, one line
/// cut in the middle, its whole value as a tooltip. `mono` for an
/// identifier.
struct ReadOnlyField: View {
    @Environment(\.tokens) private var tokens
    let value: String
    var mono = false

    var body: some View {
        Text(value)
            .font(.system(size: Metrics.fontBody, design: mono ? .monospaced : .default))
            .foregroundStyle(tokens.textMuted)
            .lineLimit(1).truncationMode(.middle)
            .textSelection(.enabled)
            .help(value)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 8).padding(.vertical, 5)
            .background(tokens.surfaceHover)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
            .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl).stroke(tokens.surfaceBorder, lineWidth: 1))
    }
}

// MARK: - KeyValueRow

/// A muted label on the left, its value on the right. `selectable` marks an
/// identifier: copyable, with its whole value as a tooltip.
struct KeyValueRow: View {
    @Environment(\.tokens) private var tokens
    let label: String
    let value: String
    var mono = false
    var selectable = false
    var tooltip: String?

    init(_ label: String, value: String, mono: Bool = false, selectable: Bool = false, tooltip: String? = nil) {
        self.label = label
        self.value = value
        self.mono = mono
        self.selectable = selectable
        self.tooltip = tooltip
    }

    var body: some View {
        HStack {
            Text(label).font(.system(size: Metrics.fontLabel)).foregroundStyle(tokens.textMuted)
            Spacer(minLength: 8)
            let text = Text(value)
                .font(.system(size: Metrics.fontLabel, design: mono ? .monospaced : .default))
                .foregroundStyle(tokens.textSecondary)
                .lineLimit(1).truncationMode(.middle)
                .help(tooltip ?? (selectable ? value : ""))
            if selectable {
                text.textSelection(.enabled)
            } else {
                text
            }
        }
    }
}

// MARK: - SegmentedPicker

/// The page tabs: the options on a sunken track, the picked one raised.
struct SegmentedPicker<Option: Hashable>: View {
    @Environment(\.tokens) private var tokens
    let options: [Option]
    @Binding var selection: Option
    let label: (Option) -> String

    init(_ options: [Option], selection: Binding<Option>, label: @escaping (Option) -> String) {
        self.options = options
        self._selection = selection
        self.label = label
    }

    var body: some View {
        HStack(spacing: 4) {
            ForEach(options, id: \.self) { option in
                let selected = option == selection
                Button {
                    selection = option
                } label: {
                    Text(label(option))
                        .font(.system(size: Metrics.fontBody, weight: selected ? .medium : .regular))
                        .foregroundStyle(selected ? tokens.textPrimary : tokens.textSecondary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 6)
                        .background(selected ? tokens.bgElevated : .clear)
                        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(3)
        .background(tokens.bgPrimary)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl + 2, style: .continuous))
    }
}

// MARK: - FilterChip

/// A capsule filter, with its count when it has one, in the accent when
/// picked.
struct FilterChip: View {
    @Environment(\.tokens) private var tokens
    let label: String
    var count: Int?
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(label)
                if let count {
                    Text("\(count)")
                        .monospacedDigit()
                        .foregroundStyle(selected ? tokens.accentPrimary.opacity(0.8) : tokens.textMuted)
                }
            }
            .font(.system(size: Metrics.fontLabel, weight: .medium))
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(selected ? tokens.accentPrimary : tokens.textSecondary)
            .padding(.horizontal, 10).padding(.vertical, 4)
            .background(selected ? tokens.accentSubtle : tokens.surfaceBorder)
            .clipShape(Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

// MARK: - SearchField

/// A text field with a magnifier in the standard field chrome, and a clear
/// button while it holds text.
struct SearchField: View {
    @Environment(\.tokens) private var tokens
    let prompt: String
    @Binding var text: String

    var body: some View {
        HStack(spacing: 6) {
            Icon(name: .search, size: 12).foregroundStyle(tokens.textMuted)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .font(.system(size: Metrics.fontBody))
            if !text.isEmpty {
                Button { text = "" } label: { Icon(name: .x, size: 10).foregroundStyle(tokens.textMuted) }
                    .buttonStyle(.plain)
                    .help(ContractCopy.filesClearSearch)
                    .accessibilityLabel(ContractCopy.filesClearSearch)
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 5)
        .background(tokens.bgPrimary)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
        .overlay(RoundedRectangle(cornerRadius: Metrics.radiusControl).stroke(tokens.surfaceBorderStrong, lineWidth: 1))
    }
}

// MARK: - Row highlight

/// A list row's background: the accent's tint when picked, the hover tint
/// under the pointer.
private struct RowHighlight: ViewModifier {
    @Environment(\.tokens) private var tokens
    var selected = false
    @State private var hovered = false

    func body(content: Content) -> some View {
        content
            .background(selected ? tokens.accentSubtle : (hovered ? tokens.surfaceHover : .clear))
            .onHover { hovered = $0 }
    }
}

extension View {
    func rowHighlight(selected: Bool = false) -> some View {
        modifier(RowHighlight(selected: selected))
    }
}
