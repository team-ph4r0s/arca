// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// Pure `UInt32` (`0xAARRGGBB` / `0x00RRGGBB`) colour math for rendering untrusted document
/// colours safely across light, dark, and Dark Paper themes.
///
/// Mirrors Android's `Colors.java` and `Theme.invertTone` with zero UI-framework dependency so it
/// can be unit-tested on both iOS and macOS.
public enum DocumentColors: Sendable {
    /// Minimum WCAG contrast ratio for large text / baseline reading view checks.
    public static let minTextContrast: Double = 3.0
    /// Target WCAG 2.1 AA contrast ratio for normal-size text and adjusted highlights.
    public static let minHighlightContrast: Double = 4.5
    /// Reference light paper surface (`#FFFFFF`).
    public static let lightSurface: UInt32 = 0xFFFF_FFFF
    /// Reference dark surface (`#191F24`).
    public static let darkSurface: UInt32 = 0xFF19_1F24

    /// Linearized sRGB relative luminance of `rgb` (alpha byte ignored), in `0.0...1.0`.
    public static func luminance(_ rgb: UInt32) -> Double {
        let r = linearizeChannel(Int((rgb >> 16) & 0xFF))
        let g = linearizeChannel(Int((rgb >> 8) & 0xFF))
        let b = linearizeChannel(Int(rgb & 0xFF))
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// WCAG contrast ratio between two colours (alpha bytes ignored), in `1.0...21.0`.
    public static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let la = luminance(a)
        let lb = luminance(b)
        let hi = max(la, lb)
        let lo = min(la, lb)
        return (hi + 0.05) / (lo + 0.05)
    }

    /// Ensures a document text colour is readable against `bg` at WCAG AA (`>= 4.5:1`).
    ///
    /// - Returns: `nil` when `docColor` is `0` (meaning "use the viewer's default theme ink") or
    ///   when neither pure black nor pure white can reach `4.5:1` against `bg`. Non-zero values
    ///   whose alpha byte is `0x00` are treated as opaque (`0xFF`).
    public static func readable(_ docColor: UInt32, onBackground bg: UInt32) -> UInt32? {
        guard docColor != 0 else { return nil }
        let opaque = docColor | 0xFF00_0000
        let opaqueBg = bg | 0xFF00_0000
        if contrast(opaque, opaqueBg) >= minHighlightContrast {
            return opaque
        }
        let whiteContrast = contrast(0xFFFF_FFFF, opaqueBg)
        let blackContrast = contrast(0xFF00_0000, opaqueBg)
        let target: Int = whiteContrast >= blackContrast ? 0xFF : 0x00
        let bestPossible = max(whiteContrast, blackContrast)
        guard bestPossible >= minHighlightContrast else {
            return nil
        }
        return adjustToward(opaque, target: target, against: opaqueBg, minimum: minHighlightContrast)
    }

    /// Returns `bg` (as opaque `0xFFRRGGBB`) when `text` stays readable over it (`>= 3.0:1`), or
    /// `nil` when `bg` is `0` or lacks sufficient contrast.
    public static func highlight(_ bg: UInt32, text: UInt32, onBackground _: UInt32) -> UInt32? {
        guard bg != 0 else { return nil }
        let shade = bg | 0xFF00_0000
        guard contrast(shade, text | 0xFF00_0000) >= minTextContrast else {
            return nil
        }
        return shade
    }

    /// Adjusts `docColor` so it stays readable as a highlight or tint on a light (`#FFFFFF`) or
    /// dark (`#191F24`) surface (`>= 4.5:1`), preserving alpha (an absent alpha byte of `0x00` is
    /// treated as opaque when `docColor != 0`). Returns `nil` for `0`.
    public static func highlight(_ docColor: UInt32, isDark: Bool) -> UInt32? {
        guard docColor != 0 else { return nil }
        let alpha = (docColor >> 24) & 0xFF
        let outAlpha: UInt32 = alpha == 0 ? 0xFF : alpha
        let opaque = docColor | 0xFF00_0000
        let surface = isDark ? darkSurface : lightSurface
        if contrast(opaque, surface) >= minHighlightContrast {
            return (outAlpha << 24) | (opaque & 0x00FF_FFFF)
        }
        let target = isDark ? 0xFF : 0x00
        let adjusted = adjustToward(opaque, target: target, against: surface, minimum: minHighlightContrast)
        return (outAlpha << 24) | (adjusted & 0x00FF_FFFF)
    }

    /// Inverts the perceived HSL lightness of `argb` while preserving alpha, hue, and saturation:
    /// white becomes black, light yellow becomes dark yellow, mid red stays red.
    ///
    /// Mirrors Android's `Theme.invertTone` for Dark Paper page rendering.
    public static func invertTone(_ argb: UInt32) -> UInt32 {
        let r = Double((argb >> 16) & 0xFF) / 255.0
        let g = Double((argb >> 8) & 0xFF) / 255.0
        let b = Double(argb & 0xFF) / 255.0

        let maxC = max(r, max(g, b))
        let minC = min(r, min(g, b))
        let l = (maxC + minC) / 2.0
        let d = maxC - minC

        var h = 0.0
        var s = 0.0
        if d > 1e-6 {
            s = d / (1.0 - abs(2.0 * l - 1.0))
            if maxC == r {
                h = ((g - b) / d).truncatingRemainder(dividingBy: 6.0)
            } else if maxC == g {
                h = (b - r) / d + 2.0
            } else {
                h = (r - g) / d + 4.0
            }
            h *= 60.0
            if h < 0.0 {
                h += 360.0
            }
        }

        let l2 = 1.0 - l
        let c = (1.0 - abs(2.0 * l2 - 1.0)) * min(1.0, s)
        let x = c * (1.0 - abs((h / 60.0).truncatingRemainder(dividingBy: 2.0) - 1.0))
        let m = l2 - c / 2.0

        let r1: Double
        let g1: Double
        let b1: Double
        if h < 60.0 {
            r1 = c; g1 = x; b1 = 0.0
        } else if h < 120.0 {
            r1 = x; g1 = c; b1 = 0.0
        } else if h < 180.0 {
            r1 = 0.0; g1 = c; b1 = x
        } else if h < 240.0 {
            r1 = 0.0; g1 = x; b1 = c
        } else if h < 300.0 {
            r1 = x; g1 = 0.0; b1 = c
        } else {
            r1 = c; g1 = 0.0; b1 = x
        }

        let ri = UInt32((max(0.0, min(1.0, r1 + m)) * 255.0).rounded())
        let gi = UInt32((max(0.0, min(1.0, g1 + m)) * 255.0).rounded())
        let bi = UInt32((max(0.0, min(1.0, b1 + m)) * 255.0).rounded())
        return (argb & 0xFF00_0000) | (ri << 16) | (gi << 8) | bi
    }

    // MARK: - Private helpers

    private static func linearizeChannel(_ channel: Int) -> Double {
        let v = Double(channel) / 255.0
        return v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
    }

    private static func adjustToward(
        _ opaque: UInt32,
        target: Int,
        against surface: UInt32,
        minimum: Double
    ) -> UInt32 {
        let r = Int((opaque >> 16) & 0xFF)
        let g = Int((opaque >> 8) & 0xFF)
        let b = Int(opaque & 0xFF)

        var lo = 0
        var hi = 256
        while lo < hi {
            let mid = (lo + hi) >> 1
            let nr = r + (((target - r) * mid) / 256)
            let ng = g + (((target - g) * mid) / 256)
            let nb = b + (((target - b) * mid) / 256)
            let candidate = 0xFF00_0000 | (UInt32(nr) << 16) | (UInt32(ng) << 8) | UInt32(nb)
            if contrast(candidate, surface) >= minimum {
                hi = mid
            } else {
                lo = mid + 1
            }
        }

        let nr = r + (((target - r) * lo) / 256)
        let ng = g + (((target - g) * lo) / 256)
        let nb = b + (((target - b) * lo) / 256)
        return 0xFF00_0000 | (UInt32(nr) << 16) | (UInt32(ng) << 8) | (UInt32(nb) & 0xFF)
    }
}
