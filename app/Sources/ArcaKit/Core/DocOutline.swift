// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// A single title or heading entry in a document outline.
public struct OutlineEntry: Sendable, Equatable, Identifiable {
    public let id: String
    public let section: Int
    public let itemIndex: Int
    public let level: Int
    public let title: String

    public init(id: String, section: Int, itemIndex: Int, level: Int, title: String) {
        self.id = id
        self.section = section
        self.itemIndex = itemIndex
        self.level = level
        self.title = title
    }
}

/// Extracts document titles and headings (`Title`, `Heading1`...`Heading6`) from preview items.
public actor DocOutline {
    /// Maximum characters retained per outline title.
    public static let maxTitleLength = 120
    /// Maximum outline entries collected from a document.
    public static let maxEntries = 2_000

    public init() {}

    /// Extracts headings deterministically across sections, skipping empty titles.
    public func extract(itemsBySection: [Int: [PreviewItem]]) -> [OutlineEntry] {
        var entries: [OutlineEntry] = []
        let sortedSections = itemsBySection.keys.sorted()

        for section in sortedSections {
            guard let items = itemsBySection[section] else { continue }
            for (itemIndex, item) in items.enumerated() {
                if Task.isCancelled { return [] }
                guard case .paragraph(let paragraph) = item,
                      let level = Self.headingLevel(for: paragraph.style) else {
                    continue
                }

                let normalized = paragraph.plainText
                    .replacingOccurrences(of: "\r", with: " ")
                    .replacingOccurrences(of: "\n", with: " ")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                guard !normalized.isEmpty else { continue }

                let title = String(normalized.prefix(Self.maxTitleLength))
                entries.append(OutlineEntry(
                    id: "\(section):\(itemIndex)",
                    section: section,
                    itemIndex: itemIndex,
                    level: level,
                    title: title
                ))
                if entries.count >= Self.maxEntries {
                    return entries
                }
            }
        }
        return entries
    }

    private static func headingLevel(for style: String) -> Int? {
        switch style {
        case "Title": return 0
        case "Heading1": return 1
        case "Heading2": return 2
        case "Heading3": return 3
        case "Heading4": return 4
        case "Heading5": return 5
        case "Heading6": return 6
        default: return nil
        }
    }
}
