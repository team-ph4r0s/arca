// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// The four Arca v1.0.0 colour palettes: two light (`Light`, `Paper`) and two dark
/// (`Dark`, `OLED`), matching `android/app/src/main/java/org/arca/viewer/ui/Theme.java`.
public enum ArcaTheme: String, CaseIterable, Identifiable, Sendable {
    case light = "Light"
    case paper = "Paper"
    case dark = "Dark"
    case oled = "OLED"

    public var id: String { rawValue }

    /// Localized theme name matching the selected interface language.
    public func displayName(language: AppLanguage) -> String {
        let isRussian: Bool
        switch language {
        case .russian: isRussian = true
        case .english: isRussian = false
        case .system: isRussian = Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
        switch self {
        case .light: return isRussian ? "Светлая" : "Light"
        case .paper: return isRussian ? "Бумага" : "Paper"
        case .dark: return isRussian ? "Тёмная" : "Dark"
        case .oled: return isRussian ? "OLED-чёрная" : "OLED"
        }
    }

    /// Core palette tokens as `0xRRGGBB`.
    struct Palette: Sendable {
        let bg: UInt32
        let surface: UInt32
        let surfaceAlt: UInt32
        let border: UInt32
        let text: UInt32
        let textSecondary: UInt32
        let accent: UInt32
        let accentText: UInt32
    }

    var palette: Palette {
        switch self {
        case .light:
            return Palette(
                bg: 0xF7F8F9, surface: 0xFFFFFF, surfaceAlt: 0xEEF1F3, border: 0xDCE2E6,
                text: 0x11181C, textSecondary: 0x4C5962, accent: 0x0B6B63, accentText: 0xFFFFFF
            )
        case .paper:
            return Palette(
                bg: 0xF5F0E6, surface: 0xFBF8F1, surfaceAlt: 0xEDE5D6, border: 0xDDD4C3,
                text: 0x1F1D1A, textSecondary: 0x575047, accent: 0x0B5D56, accentText: 0xFFFFFF
            )
        case .dark:
            return Palette(
                bg: 0x111518, surface: 0x191F24, surfaceAlt: 0x222A30, border: 0x2D3740,
                text: 0xEDF2F4, textSecondary: 0x9BA8B2, accent: 0x4FD1C5, accentText: 0x072624
            )
        case .oled:
            return Palette(
                bg: 0x000000, surface: 0x0E1215, surfaceAlt: 0x171D22, border: 0x242D35,
                text: 0xF1F5F7, textSecondary: 0x95A3AD, accent: 0x4FD1C5, accentText: 0x062220
            )
        }
    }

    /// Whether the palette is dark (system controls and verdict tones follow it).
    public var isDark: Bool {
        switch self {
        case .light, .paper: return false
        case .dark, .oled: return true
        }
    }

    /// The colour scheme used by system controls.
    public var colorScheme: ColorScheme { isDark ? .dark : .light }

    /// Whether rendered document sheets invert to dark tones.
    public var invertSheet: Bool { isDark }

    static func color(_ rgb: UInt32) -> Color {
        Color(
            .sRGB,
            red: Double((rgb >> 16) & 0xff) / 255,
            green: Double((rgb >> 8) & 0xff) / 255,
            blue: Double(rgb & 0xff) / 255,
            opacity: 1
        )
    }

    /// Background color of the main interface canvas.
    public var background: Color { Self.color(palette.bg) }
    /// Card, cell and sheet surface color.
    public var surface: Color { Self.color(palette.surface) }
    /// Secondary elevated surface (chips, button backgrounds, code blocks).
    public var surfaceSecondary: Color { Self.color(palette.surfaceAlt) }
    /// Hairlines and card outlines.
    public var outline: Color { Self.color(palette.border) }
    /// Primary high-contrast text color.
    public var textPrimary: Color { Self.color(palette.text) }
    /// Secondary muted text color for captions and metadata.
    public var textSecondary: Color { Self.color(palette.textSecondary) }
    /// Primary accent tint.
    public var accent: Color { Self.color(palette.accent) }
    /// Text and glyphs drawn on the accent color.
    public var onAccent: Color { Self.color(palette.accentText) }

    /// Clean verdict color tuned for the theme lightness (`arca_safe`).
    public var safeColor: Color { Self.color(isDark ? 0x4ADE80 : 0x0D6E48) }
    /// Warning verdict color tuned for the theme lightness (`arca_warn`).
    public var warnColor: Color { Self.color(isDark ? 0xFBBF24 : 0x9A5500) }
    /// Danger verdict color tuned for the theme lightness (`arca_danger`).
    public var dangerColor: Color { Self.color(isDark ? 0xF87171 : 0xB91C1C) }
    /// Unknown verdict color tuned for the theme lightness (`arca_unknown`).
    public var unknownColor: Color { Self.color(isDark ? 0x94A3B8 : 0x475569) }

    /// The display face of the app: crisp sans-serif for screen headlines.
    public static func display(_ size: CGFloat) -> Font {
        .system(size: size, weight: .bold, design: .default)
    }

    /// WCAG contrast ratio of two `0xRRGGBB` colours.
    static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        func channel(_ v: UInt32) -> Double {
            let c = Double(v & 0xff) / 255
            return c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
        }
        func luminance(_ c: UInt32) -> Double {
            0.2126 * channel(c >> 16) + 0.7152 * channel(c >> 8) + 0.0722 * channel(c)
        }
        let (la, lb) = (luminance(a), luminance(b))
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }

    /// Clean verdict color (Shield green).
    public static let cleanGreen = color(0x0D6E48)
    /// Warning verdict color (Trackers amber).
    public static let trackerAmber = color(0x9A5500)
    /// Active payload neutralized color (Active red).
    public static let activeRed = color(0xB91C1C)
    /// Rejected threat color (Crimson).
    public static let rejectedCrimson = color(0xB91C1C)
    /// Unverified status color (Muted slate).
    public static let unverifiedSlate = color(0x475569)
}

/// Calm critically damped spring animations.
public extension Animation {
    static var arcaSpring: Animation {
        .interpolatingSpring(mass: 1.0, stiffness: 480, damping: 34)
    }

    static var arcaBouncy: Animation {
        .interpolatingSpring(mass: 0.9, stiffness: 350, damping: 25)
    }
}
