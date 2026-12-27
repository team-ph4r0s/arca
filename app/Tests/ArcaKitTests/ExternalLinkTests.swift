// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import XCTest
@testable import ArcaKit

final class ExternalLinkTests: XCTestCase {
    func testOnlyWebAddressesWithAHostCanBeOpened() throws {
        for href in ["https://example.org/a?b=c", "http://example.org", "HTTPS://Example.org/"] {
            let url = try XCTUnwrap(ExternalLink.url(from: href), href)
            XCTAssertTrue(ExternalLink.isOpenable(url), href)
        }
        for href in [
            "tel:+10000000000", "sms:+10000000000", "mailto:someone@example.org",
            "ms-msdt:/id PCWDiagnostic", "ms-word:ofe|u|https://example.org/x.docx",
            "file:///etc/passwd", "javascript:alert(1)", "arca-custom://open", "https://", "http:///path",
        ] {
            if let url = ExternalLink.url(from: href) {
                XCTAssertFalse(ExternalLink.isOpenable(url), href)
            }
        }
    }

    func testNoLinkIsMadeFromNothingOrFromAnOverlongAddress() {
        XCTAssertNil(ExternalLink.url(from: nil))
        XCTAssertNil(ExternalLink.url(from: ""))
        XCTAssertNil(ExternalLink.url(from: "no scheme at all"))
        XCTAssertNil(ExternalLink.url(from: "https://example.org/" + String(repeating: "a", count: ExternalLink.maxLength)))
    }

    func testSuspiciousHostDetectsPunycodeHomographUserinfoBackslashAndSchemes() {
        let puny = ExternalLink.inspect("https://xn--e1afmkfd.xn--p1ai/path")
        XCTAssertTrue(puny.isSuspicious)
        XCTAssertTrue(ExternalLink.hasSuspiciousHost("https://xn--e1afmkfd.xn--p1ai/path"))
        XCTAssertTrue(puny.warnings.contains(.punycodeIDN))

        // Cyrillic small letter 'a' (U+0430) mixed into Latin host.
        let homograph = "https://p\u{0430}ypal.com/login"
        let homographResult = ExternalLink.inspect(homograph)
        XCTAssertTrue(homographResult.isSuspicious)
        XCTAssertTrue(homographResult.warnings.contains(.nonASCIIHost))
        XCTAssertTrue(homographResult.warnings.contains(.mixedScripts))

        for userinfo in [
            "https://bank.example@evil.example/login",
            "https://bank.example%40evil.example/login",
        ] {
            let result = ExternalLink.inspect(userinfo)
            XCTAssertTrue(result.isSuspicious, userinfo)
            XCTAssertTrue(result.warnings.contains(.userinfoTrick), userinfo)
        }

        for backslash in [
            "https://good.example\\@evil.example/",
            "https://good.example%5Cevil.example/",
        ] {
            let result = ExternalLink.inspect(backslash)
            XCTAssertTrue(result.isSuspicious, backslash)
            XCTAssertTrue(result.warnings.contains(.backslashInAuthority), backslash)
        }

        for nonWeb in ["javascript:alert(1)", "file:///etc/passwd", "mailto:user@example.org", "no-scheme"] {
            let result = ExternalLink.inspect(nonWeb)
            XCTAssertTrue(result.isSuspicious, nonWeb)
            XCTAssertEqual(result.warnings, [.nonWebScheme], nonWeb)
        }

        for emptyHost in ["https://", "https:///path"] {
            let result = ExternalLink.inspect(emptyHost)
            XCTAssertTrue(result.isSuspicious, emptyHost)
            XCTAssertTrue(result.warnings.contains(.emptyHost), emptyHost)
        }

        for clean in ["https://example.org/docs?q=1#top", "http://sub.example.com:8080/a"] {
            let result = ExternalLink.inspect(clean)
            XCTAssertFalse(result.isSuspicious, clean)
            XCTAssertFalse(ExternalLink.hasSuspiciousHost(clean), clean)
            XCTAssertTrue(result.warnings.isEmpty, clean)
        }
    }
}
