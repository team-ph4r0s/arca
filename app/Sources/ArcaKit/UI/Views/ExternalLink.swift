// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// What may be done with a link from a document. The address comes from the document and is not
/// trusted: a tap never opens it directly. The reader sees the full address first and may copy
/// it; only `http` and `https` addresses with a host can be opened, in the browser, never `tel:`,
/// `sms:`, `ms-*:`, `file:` or an app's own scheme (the same rule as the Android app).
public enum ExternalLink {
    /// Why a document link's host or scheme warrants a warning before opening or trusting it.
    public enum HostWarning: String, Sendable, Equatable, CaseIterable {
        case nonWebScheme
        case emptyHost
        case userinfoTrick
        case backslashInAuthority
        case punycodeIDN
        case nonASCIIHost
        case mixedScripts
    }

    /// Result of inspecting a URL string locally without resolving DNS or fetching anything.
    public struct HostInspection: Sendable, Equatable {
        public let scheme: String?
        public let host: String?
        public let warnings: [HostWarning]

        public var isSuspicious: Bool { !warnings.isEmpty }
    }

    /// The longest address that is turned into a tappable link (longer ones stay plain text).
    public static let maxLength = 4096

    /// The address as a URL the viewer can attach to the text, or `nil` when it cannot be one.
    public static func url(from href: String?) -> URL? {
        guard let href, !href.isEmpty, href.count <= maxLength else { return nil }
        let trimmed = href.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed), url.scheme != nil else { return nil }
        return url
    }

    /// Whether the address may be opened in the browser (after the reader confirmed it).
    public static func isOpenable(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else {
            return false
        }
        guard let host = url.host, !host.isEmpty else { return false }
        return true
    }

    /// Returns `true` when the link uses a non-http(s) scheme, an empty host, userinfo `@`
    /// or backslash authority tricks, `xn--` punycode IDN labels, non-ASCII characters,
    /// or mixed Unicode scripts in its host (matching Android's `Ui.showAddress` warning rule).
    public static func hasSuspiciousHost(_ urlString: String) -> Bool {
        inspect(urlString).isSuspicious
    }

    /// Inspects a link string locally for suspicious scheme or host characteristics.
    public static func inspect(_ urlString: String) -> HostInspection {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        var warnings: [HostWarning] = []

        guard let parsedScheme = extractScheme(from: trimmed) else {
            return HostInspection(scheme: nil, host: nil, warnings: [.nonWebScheme])
        }
        let scheme = parsedScheme.scheme
        guard scheme == "http" || scheme == "https" else {
            return HostInspection(scheme: scheme, host: nil, warnings: [.nonWebScheme])
        }

        let afterColon = parsedScheme.afterColon
        guard afterColon.hasPrefix("//") else {
            return HostInspection(scheme: scheme, host: nil, warnings: [.nonWebScheme])
        }

        let rest = afterColon.dropFirst(2)
        let authorityEnd = rest.firstIndex { $0 == "/" || $0 == "?" || $0 == "#" } ?? rest.endIndex
        let rawAuthority = String(rest[..<authorityEnd])
        let decodedAuthority = rawAuthority.removingPercentEncoding ?? rawAuthority

        if rawAuthority.contains("\\") || decodedAuthority.contains("\\") {
            appendUnique(.backslashInAuthority, to: &warnings)
        }

        let primaryAuthority: String
        if let slashIndex = rawAuthority.firstIndex(of: "\\") {
            primaryAuthority = String(rawAuthority[..<slashIndex])
        } else {
            primaryAuthority = rawAuthority
        }
        let decodedPrimary = primaryAuthority.removingPercentEncoding ?? primaryAuthority

        if primaryAuthority.contains("@") || decodedPrimary.contains("@") {
            appendUnique(.userinfoTrick, to: &warnings)
        }

        let rawHost = extractHost(fromAuthority: primaryAuthority)
        let decodedHost = rawHost.removingPercentEncoding ?? rawHost

        guard !rawHost.isEmpty else {
            appendUnique(.emptyHost, to: &warnings)
            return HostInspection(scheme: scheme, host: nil, warnings: warnings)
        }

        if hasPunycodeLabel(rawHost) || hasPunycodeLabel(decodedHost) {
            appendUnique(.punycodeIDN, to: &warnings)
        }
        if hasNonASCIIOrControl(rawHost) || hasNonASCIIOrControl(decodedHost) {
            appendUnique(.nonASCIIHost, to: &warnings)
        }
        if hasMixedScripts(rawHost) || hasMixedScripts(decodedHost) {
            appendUnique(.mixedScripts, to: &warnings)
        }

        return HostInspection(scheme: scheme, host: rawHost, warnings: warnings)
    }

    // MARK: - Helpers

    private enum HostScript: Hashable {
        case latin
        case cyrillic
        case greek
        case arabic
        case hebrew
        case han
        case hiragana
        case katakana
        case hangul
        case devanagari
        case thai
        case armenian
        case georgian
        case other
    }

    private static func appendUnique(_ warning: HostWarning, to list: inout [HostWarning]) {
        if !list.contains(warning) {
            list.append(warning)
        }
    }

    private static func extractScheme(from trimmed: String) -> (scheme: String, afterColon: Substring)? {
        guard let colonIdx = trimmed.firstIndex(of: ":") else {
            return nil
        }
        let candidate = trimmed[..<colonIdx]
        guard let first = candidate.unicodeScalars.first,
              (first.value >= 0x41 && first.value <= 0x5A) || (first.value >= 0x61 && first.value <= 0x7A)
        else {
            return nil
        }
        for scalar in candidate.unicodeScalars.dropFirst() {
            let v = scalar.value
            let isValid = (v >= 0x41 && v <= 0x5A)
                || (v >= 0x61 && v <= 0x7A)
                || (v >= 0x30 && v <= 0x39)
                || v == 0x2B || v == 0x2D || v == 0x2E
            if !isValid {
                return nil
            }
        }
        return (candidate.lowercased(), trimmed[trimmed.index(after: colonIdx)...])
    }

    private static func extractHost(fromAuthority authority: String) -> String {
        var hostPart = authority
        if let atIdx = hostPart.lastIndex(of: "@") {
            hostPart = String(hostPart[hostPart.index(after: atIdx)...])
        }
        if hostPart.hasPrefix("[") {
            if let closeBracket = hostPart.firstIndex(of: "]") {
                return String(hostPart[hostPart.index(after: hostPart.startIndex)..<closeBracket])
            }
            return hostPart
        }
        if let colonIdx = hostPart.lastIndex(of: ":") {
            hostPart = String(hostPart[..<colonIdx])
        }
        return hostPart
    }

    private static func hasPunycodeLabel(_ host: String) -> Bool {
        host.lowercased()
            .split(separator: ".", omittingEmptySubsequences: true)
            .contains { $0.hasPrefix("xn--") }
    }

    private static func hasNonASCIIOrControl(_ host: String) -> Bool {
        host.unicodeScalars.contains { scalar in
            let v = scalar.value
            return v > 0x7F || v < 0x20 || v == 0x7F
        }
    }

    private static func hasMixedScripts(_ host: String) -> Bool {
        var scripts: Set<HostScript> = []
        for scalar in host.unicodeScalars {
            if let script = script(for: scalar) {
                scripts.insert(script)
                if scripts.count > 1 {
                    return true
                }
            }
        }
        return false
    }

    private static func script(for scalar: Unicode.Scalar) -> HostScript? {
        guard scalar.properties.isAlphabetic else {
            return nil
        }
        switch scalar.value {
        case 0x0041...0x005A, 0x0061...0x007A, 0x00C0...0x024F, 0x1E00...0x1EFF:
            return .latin
        case 0x0370...0x03FF, 0x1F00...0x1FFF:
            return .greek
        case 0x0400...0x052F, 0x1C80...0x1C8F, 0x2DE0...0x2DFF, 0xA640...0xA69F:
            return .cyrillic
        case 0x0530...0x058F:
            return .armenian
        case 0x0590...0x05FF:
            return .hebrew
        case 0x0600...0x06FF, 0x0750...0x077F, 0x08A0...0x08FF:
            return .arabic
        case 0x0900...0x097F:
            return .devanagari
        case 0x0E00...0x0E7F:
            return .thai
        case 0x10A0...0x10FF:
            return .georgian
        case 0x1100...0x11FF, 0xAC00...0xD7AF:
            return .hangul
        case 0x3040...0x309F:
            return .hiragana
        case 0x30A0...0x30FF:
            return .katakana
        case 0x3400...0x4DBF, 0x4E00...0x9FFF:
            return .han
        default:
            return .other
        }
    }
}
