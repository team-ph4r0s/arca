// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// Thread-safe localization helper resolving bundled `en.lproj` / `ru.lproj` strings
/// without depending on UIKit so SwiftPM tests run identically on macOS and iOS.
public enum ArcaStrings: Sendable {
    private static let supportedCodes: [String] = ["en", "ru"]
    private static let fallbackCode = "en"
    private static let missingSentinel = "\u{001F}__ARCA_MISSING__\u{001F}"
    private static let cache = BundleCache()

    /// Returns the localized `.lproj` bundle matching `language`, falling back to `en.lproj` or `Bundle.module`.
    public static func bundle(for language: AppLanguage) -> Bundle {
        let code = resolvedLanguageCode(for: language)
        return cache.bundle(forCode: code)
    }

    /// Returns the localized string for `key` in `language`, falling back to English and finally `key`.
    public static func text(_ key: String, language: AppLanguage = .system) -> String {
        let target = bundle(for: language)
        let resolved = target.localizedString(forKey: key, value: missingSentinel, table: nil)
        if resolved != missingSentinel {
            return resolved
        }
        return cache
            .bundle(forCode: fallbackCode)
            .localizedString(forKey: key, value: key, table: nil)
    }

    /// Returns the formatted localized string for `key` using the locale corresponding to `language`.
    public static func format(
        _ key: String,
        language: AppLanguage = .system,
        _ arguments: CVarArg...
    ) -> String {
        let template = text(key, language: language)
        let targetLocale = locale(for: language)
        return String(format: template, locale: targetLocale, arguments: arguments)
    }

    private static func resolvedLanguageCode(for language: AppLanguage) -> String {
        switch language {
        case .english:
            return "en"
        case .russian:
            return "ru"
        case .system:
            let preferred = Bundle.preferredLocalizations(
                from: supportedCodes,
                forPreferences: Locale.preferredLanguages
            )
            if let match = preferred.first, supportedCodes.contains(match) {
                return match
            }
            return fallbackCode
        }
    }

    private static func locale(for language: AppLanguage) -> Locale {
        switch language {
        case .english:
            return Locale(identifier: "en")
        case .russian:
            return Locale(identifier: "ru")
        case .system:
            return Locale.current
        }
    }
}

private final class BundleCache: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String: Bundle] = [:]

    func bundle(forCode code: String) -> Bundle {
        lock.lock()
        defer { lock.unlock() }

        if let cached = entries[code] {
            return cached
        }

        let resolved = Self.loadBundle(forCode: code)
        entries[code] = resolved
        return resolved
    }

    private static func loadBundle(forCode code: String) -> Bundle {
        if let path = Bundle.module.path(forResource: code, ofType: "lproj"),
           let localized = Bundle(path: path) {
            return localized
        }
        if code != "en",
           let fallbackPath = Bundle.module.path(forResource: "en", ofType: "lproj"),
           let fallback = Bundle(path: fallbackPath) {
            return fallback
        }
        return Bundle.module
    }
}
