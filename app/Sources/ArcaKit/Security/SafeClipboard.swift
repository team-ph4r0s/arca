// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation
#if canImport(UIKit)
import UIKit
import UniformTypeIdentifiers
#elseif canImport(AppKit)
import AppKit
#endif

/// Privacy-hardened pasteboard helper for document text, hashes, and links.
///
/// On iOS, items are marked `.localOnly` (preventing sync through Universal Clipboard / iCloud)
/// and given an automatic `.expirationDate` so sensitive strings do not linger on the pasteboard.
public enum SafeClipboard {
    /// Default lifetime for copied items on platforms that support pasteboard expiration.
    public static let defaultExpirationSeconds: TimeInterval = 120

    /// Copies plain text to the system pasteboard without cloud sync and with expiration.
    public static func copy(_ text: String, expirationSeconds: TimeInterval = defaultExpirationSeconds) {
        let ttl = expirationSeconds.isFinite ? max(0, expirationSeconds) : defaultExpirationSeconds
        #if canImport(UIKit)
        UIPasteboard.general.setItems(
            [[UTType.plainText.identifier: text]],
            options: [
                .localOnly: true,
                .expirationDate: Date().addingTimeInterval(ttl)
            ]
        )
        #elseif canImport(AppKit)
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        #endif
    }

    /// Clears all items from the system pasteboard.
    public static func clear() {
        #if canImport(UIKit)
        UIPasteboard.general.items = []
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        #endif
    }
}
