// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

#if canImport(UIKit)
import UIKit
#endif

/// Subtle, calm tactile feedback coordinator.
@MainActor
public enum ArcaHaptics {
    /// Security shield verdict feedback using single calm impacts (no multi-buzz patterns).
    public static func shieldVerdict(_ verdict: Verdict) {
        #if canImport(UIKit)
        switch verdict {
        case .clean:
            impact(.soft, intensity: 0.65)
        case .hiddenTrackers, .unverified:
            impact(.light, intensity: 0.75)
        case .activeNeutralized, .rejected:
            impact(.medium, intensity: 0.85)
        }
        #endif
    }

    /// Subtle detent when zoom scale snaps to 100%.
    public static func scaleSnap() {
        #if canImport(UIKit)
        impact(.light, intensity: 0.6)
        #endif
    }

    /// General UI selection or control tap.
    public static func selection() {
        #if canImport(UIKit)
        let generator = UISelectionFeedbackGenerator()
        generator.prepare()
        generator.selectionChanged()
        #endif
    }

    /// Calm confirmation after creating a sterile copy.
    public static func sanitizeSuccess() {
        #if canImport(UIKit)
        impact(.soft, intensity: 0.75)
        #endif
    }

    #if canImport(UIKit)
    private static func impact(_ style: UIImpactFeedbackGenerator.FeedbackStyle, intensity: CGFloat) {
        let generator = UIImpactFeedbackGenerator(style: style)
        generator.prepare()
        generator.impactOccurred(intensity: intensity)
    }
    #endif
}
