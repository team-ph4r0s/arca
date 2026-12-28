// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// A single search hit located in a preview section.
public struct SearchHit: Sendable, Equatable, Hashable, Identifiable {
    public let id: String
    public let section: Int
    public let itemIndex: Int
    public let snippet: String

    public init(id: String, section: Int, itemIndex: Int, snippet: String) {
        self.id = id
        self.section = section
        self.itemIndex = itemIndex
        self.snippet = snippet
    }
}

/// Case- and diacritic-insensitive search across loaded preview items.
public actor DocSearch {
    /// Maximum query characters considered during search.
    public static let maxQueryLength = 200
    /// Maximum characters included in each returned snippet.
    public static let maxSnippetLength = 120

    public init() {}

    /// Folds text for case- and diacritic-insensitive matching.
    public static func fold(_ s: String) -> String {
        s.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
    }

    /// Extracts plain searchable and accessible text from a preview item.
    public static func itemText(_ item: PreviewItem) -> String {
        switch item {
        case .paragraph(let paragraph):
            return paragraphText(paragraph)
        case .tableRow(let row):
            return row.cells
                .map { cell in
                    cell.paragraphs.map(paragraphText).joined(separator: "\n")
                }
                .joined(separator: "\t")
        case .gridRow(let row):
            return row.cells.map(\.text).joined(separator: "\t")
        case .image(let image):
            return image.alt
        case .gridHeader, .horizontalRule:
            return ""
        }
    }

    /// Searches all provided sections deterministically while respecting task cancellation.
    public func search(
        query: String,
        itemsBySection: [Int: [PreviewItem]],
        maxHits: Int = 500
    ) -> [SearchHit] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, maxHits > 0 else { return [] }

        let clipped = String(trimmed.prefix(Self.maxQueryLength))
        let needle = Self.fold(clipped)
        guard !needle.isEmpty else { return [] }

        var hits: [SearchHit] = []
        let sortedSections = itemsBySection.keys.sorted()

        for section in sortedSections {
            guard let items = itemsBySection[section] else { continue }
            for (itemIndex, item) in items.enumerated() {
                if Task.isCancelled { return [] }
                let text = Self.itemText(item)
                guard !text.isEmpty, Self.fold(text).contains(needle) else { continue }

                let snippet = Self.makeSnippet(in: text, matching: clipped)
                hits.append(SearchHit(
                    id: "\(section):\(itemIndex)",
                    section: section,
                    itemIndex: itemIndex,
                    snippet: snippet
                ))
                if hits.count >= maxHits {
                    return hits
                }
            }
        }
        return hits
    }

    /// Returns sorted unique item indices for row filtering, keeping row 0 when `keepHeader` is true.
    public static func matchedIndices(in hits: [SearchHit], section: Int, keepHeader: Bool) -> [Int] {
        var indices = Set<Int>()
        if keepHeader {
            indices.insert(0)
        }
        for hit in hits where hit.section == section {
            indices.insert(hit.itemIndex)
        }
        return indices.sorted()
    }

    private static func paragraphText(_ paragraph: Paragraph) -> String {
        let body = paragraph.plainText
        guard !paragraph.marker.isEmpty else { return body }
        return body.isEmpty ? paragraph.marker : "\(paragraph.marker) \(body)"
    }

    private static func makeSnippet(in text: String, matching query: String) -> String {
        let singleLine = text
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\t", with: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)

        guard singleLine.count > maxSnippetLength else { return singleLine }

        guard let matchRange = singleLine.range(
            of: query,
            options: [.caseInsensitive, .diacriticInsensitive],
            locale: nil
        ) else {
            return String(singleLine.prefix(maxSnippetLength)) + "…"
        }

        let matchLength = singleLine.distance(from: matchRange.lowerBound, to: matchRange.upperBound)
        let padding = max(0, (maxSnippetLength - matchLength) / 2)
        let start = singleLine.index(
            matchRange.lowerBound,
            offsetBy: -padding,
            limitedBy: singleLine.startIndex
        ) ?? singleLine.startIndex
        let end = singleLine.index(
            start,
            offsetBy: maxSnippetLength,
            limitedBy: singleLine.endIndex
        ) ?? singleLine.endIndex

        let prefix = start > singleLine.startIndex ? "…" : ""
        let suffix = end < singleLine.endIndex ? "…" : ""
        return prefix + String(singleLine[start..<end]).trimmingCharacters(in: .whitespaces) + suffix
    }
}
