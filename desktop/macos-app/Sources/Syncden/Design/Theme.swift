import SwiftUI
import SyncdenKit

/// The three themes. `dark` is the default.
enum Theme: String, CaseIterable, Identifiable {
    case dark, light, teal
    var id: String { rawValue }
    var displayName: String {
        switch self {
        case .dark: return ContractCopy.settingsThemeDark
        case .light: return ContractCopy.settingsThemeLight
        case .teal: return ContractCopy.settingsThemeTeal
        }
    }
}

extension Color {
    /// `#rrggbb` hex.
    init(hex: String) {
        let cleaned = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex
        let value = UInt64(cleaned, radix: 16) ?? 0
        self.init(
            .sRGB,
            red: Double((value >> 16) & 0xFF) / 255,
            green: Double((value >> 8) & 0xFF) / 255,
            blue: Double(value & 0xFF) / 255,
            opacity: 1
        )
    }

    /// 0–255 channels with explicit opacity (the CSS `rgba(...)` tokens).
    static func rgba(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> Color {
        Color(.sRGB, red: r / 255, green: g / 255, blue: b / 255, opacity: a)
    }
}

/// The complete design-token set for one theme. Components reference these
/// named tokens, never raw colors.
struct Tokens {
    let bgPrimary, bgSecondary, bgElevated: Color
    let surfaceBorder, surfaceBorderStrong, surfaceHover: Color
    let textPrimary, textSecondary, textMuted, textFaint: Color
    let accentPrimary, accentGlow, accentSubtle: Color
    let statusSuccess, statusSuccessBg: Color
    let statusWarning, statusWarningBg: Color
    let statusError, statusErrorBg: Color
    let statusInfo, statusInfoBg: Color
    let statusPurple, statusPurpleBg: Color

    static func current(_ theme: Theme) -> Tokens {
        switch theme {
        case .dark: return dark
        case .light: return light
        case .teal: return teal
        }
    }

    static let dark = Tokens(
        bgPrimary: Color(hex: "#1e1e1e"),
        bgSecondary: Color(hex: "#252525"),
        bgElevated: Color(hex: "#3a3a3c"),
        surfaceBorder: .rgba(255, 255, 255, 0.1),
        surfaceBorderStrong: .rgba(255, 255, 255, 0.18),
        surfaceHover: .rgba(255, 255, 255, 0.06),
        textPrimary: Color(hex: "#ffffff"),
        textSecondary: .rgba(255, 255, 255, 0.65),
        textMuted: .rgba(255, 255, 255, 0.48),
        textFaint: .rgba(255, 255, 255, 0.32),
        accentPrimary: Color(hex: "#0a84ff"),
        accentGlow: .rgba(10, 132, 255, 0.18),
        accentSubtle: .rgba(10, 132, 255, 0.14),
        statusSuccess: Color(hex: "#22c55e"),
        statusSuccessBg: .rgba(34, 197, 94, 0.14),
        statusWarning: Color(hex: "#f59e0b"),
        statusWarningBg: .rgba(245, 158, 11, 0.14),
        statusError: Color(hex: "#ef4444"),
        statusErrorBg: .rgba(239, 68, 68, 0.14),
        statusInfo: Color(hex: "#3b82f6"),
        statusInfoBg: .rgba(59, 130, 246, 0.14),
        statusPurple: Color(hex: "#a855f7"),
        statusPurpleBg: .rgba(168, 85, 247, 0.14)
    )

    static let light = Tokens(
        bgPrimary: Color(hex: "#ffffff"),
        bgSecondary: Color(hex: "#f5f5f7"),
        bgElevated: Color(hex: "#ffffff"),
        surfaceBorder: .rgba(0, 0, 0, 0.1),
        surfaceBorderStrong: .rgba(0, 0, 0, 0.18),
        surfaceHover: .rgba(0, 0, 0, 0.04),
        textPrimary: Color(hex: "#1d1d1f"),
        textSecondary: .rgba(0, 0, 0, 0.62),
        textMuted: .rgba(0, 0, 0, 0.45),
        textFaint: .rgba(0, 0, 0, 0.3),
        accentPrimary: Color(hex: "#007aff"),
        accentGlow: .rgba(0, 122, 255, 0.15),
        accentSubtle: .rgba(0, 122, 255, 0.08),
        statusSuccess: Color(hex: "#16a34a"),
        statusSuccessBg: .rgba(22, 163, 74, 0.1),
        statusWarning: Color(hex: "#d97706"),
        statusWarningBg: .rgba(217, 119, 6, 0.1),
        statusError: Color(hex: "#dc2626"),
        statusErrorBg: .rgba(220, 38, 38, 0.1),
        statusInfo: Color(hex: "#2563eb"),
        statusInfoBg: .rgba(37, 99, 235, 0.1),
        statusPurple: Color(hex: "#9333ea"),
        statusPurpleBg: .rgba(147, 51, 234, 0.1)
    )

    static let teal = Tokens(
        bgPrimary: Color(hex: "#15181e"),
        bgSecondary: Color(hex: "#1c2028"),
        bgElevated: Color(hex: "#2a2f38"),
        surfaceBorder: .rgba(255, 255, 255, 0.08),
        surfaceBorderStrong: .rgba(255, 255, 255, 0.15),
        surfaceHover: .rgba(255, 255, 255, 0.06),
        textPrimary: Color(hex: "#f4f4f5"),
        textSecondary: Color(hex: "#a1a1aa"),
        textMuted: Color(hex: "#71717a"),
        textFaint: Color(hex: "#52525b"),
        accentPrimary: Color(hex: "#2dd4bf"),
        accentGlow: .rgba(45, 212, 191, 0.15),
        accentSubtle: .rgba(45, 212, 191, 0.08),
        statusSuccess: Color(hex: "#4ade80"),
        statusSuccessBg: .rgba(74, 222, 128, 0.12),
        statusWarning: Color(hex: "#fbbf24"),
        statusWarningBg: .rgba(251, 191, 36, 0.12),
        statusError: Color(hex: "#f87171"),
        statusErrorBg: .rgba(248, 113, 113, 0.12),
        statusInfo: Color(hex: "#60a5fa"),
        statusInfoBg: .rgba(96, 165, 250, 0.12),
        statusPurple: Color(hex: "#a78bfa"),
        statusPurpleBg: .rgba(167, 139, 250, 0.12)
    )
}

/// Theme-independent brand colors from Google's branding guidelines: the
/// sign-in button's chrome and the mark's four fills.
enum Brand {
    /// The light button: white fill, this 1 px inside stroke, this text.
    static let googleStroke = Color(hex: "#747775")
    static let googleText = Color(hex: "#1F1F1F")
    /// The mark's fills.
    static let googleBlue = Color(hex: "#4285F4")
    static let googleGreen = Color(hex: "#34A853")
    static let googleYellow = Color(hex: "#FBBC04")
    static let googleRed = Color(hex: "#E94235")
}

/// Theme-independent layout scale: radii, font sizes and page spacing. Colors
/// live in `Tokens`, and layout widths in the generated `ContractLayout`.
enum Metrics {
    // Corner radii.
    static let radiusCard: CGFloat = 14
    static let radiusControl: CGFloat = 6
    /// `InlineBanner`'s corners.
    static let radiusBanner: CGFloat = 12
    /// The code chips and the tree's focus ring.
    static let radiusChip: CGFloat = 4

    // Font sizes.
    static let fontTitle: CGFloat = 15
    static let fontBody: CGFloat = 13
    static let fontLabel: CGFloat = 12
    static let fontCaption: CGFloat = 11

    // Page spacing: the content column's padding, and the gap between its
    // sections and cards.
    static let pagePadding: CGFloat = 24
    static let stackSpacing: CGFloat = 16
}

/// Injects the active token set into the SwiftUI environment so any view can
/// read `@Environment(\.tokens)` without threading it through every initializer.
private struct TokensKey: EnvironmentKey {
    static let defaultValue: Tokens = .dark
}

extension EnvironmentValues {
    var tokens: Tokens {
        get { self[TokensKey.self] }
        set { self[TokensKey.self] = newValue }
    }
}
