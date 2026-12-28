// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// A single in-memory bookmark inside an open document.
public struct BookmarkEntry: Sendable, Equatable, Identifiable {
    public let id: String
    public let section: Int
    public let itemIndex: Int
    public let label: String

    public init(id: String, section: Int, itemIndex: Int, label: String) {
        self.id = id
        self.section = section
        self.itemIndex = itemIndex
        self.label = label
    }
}

/// In-memory bookmark collection for the currently open document (never persisted to disk).
public struct BookmarksStore: Sendable, Equatable {
    /// Maximum characters retained per bookmark label.
    public static let maxLabelLength = 80

    public private(set) var entries: [BookmarkEntry] = []

    public init() {}

    /// Returns whether the given section and item index is bookmarked.
    public func contains(section: Int, itemIndex: Int) -> Bool {
        entries.contains { $0.section == section && $0.itemIndex == itemIndex }
    }

    /// Adds a bookmark at `(section, itemIndex)` or removes it if already present.
    public mutating func toggle(section: Int, itemIndex: Int, label: String) {
        if let existingIndex = entries.firstIndex(where: { $0.section == section && $0.itemIndex == itemIndex }) {
            entries.remove(at: existingIndex)
            return
        }

        let normalized = label
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let clipped = String(normalized.prefix(Self.maxLabelLength))
        let entry = BookmarkEntry(
            id: "\(section):\(itemIndex)",
            section: section,
            itemIndex: itemIndex,
            label: clipped
        )
        entries.append(entry)
        entries.sort { ($0.section, $0.itemIndex) < ($1.section, $1.itemIndex) }
    }

    /// Removes the bookmark with the matching identifier, if present.
    public mutating func remove(id: String) {
        entries.removeAll { $0.id == id }
    }

    /// Clears all in-memory bookmarks.
    public mutating func reset() {
        entries.removeAll()
    }
}
