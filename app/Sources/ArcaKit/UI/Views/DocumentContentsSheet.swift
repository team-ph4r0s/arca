// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Contents, bookmarks, headings, sections, and zoom sheet for safe document preview.
struct DocumentContentsSheet: View {
    let meta: PreviewMeta
    @Binding var zoom: Double
    let bookmarks: BookmarksStore
    let outline: [OutlineEntry]
    let currentSection: Int
    let currentItemIndex: Int
    let onToggleBookmark: () -> Void
    let onRemoveBookmark: (String) -> Void
    let onJump: (Int, Int) -> Void
    let onSelectSection: (Int) -> Void
    let onClose: () -> Void

    @EnvironmentObject private var state: AppState

    private static let zoomRange: ClosedRange<Double> = 0.6...3.0
    private static let zoomStep: Double = 0.2

    init(
        meta: PreviewMeta,
        zoom: Binding<Double>,
        bookmarks: BookmarksStore,
        outline: [OutlineEntry],
        currentSection: Int,
        currentItemIndex: Int,
        onToggleBookmark: @escaping () -> Void,
        onRemoveBookmark: @escaping (String) -> Void,
        onJump: @escaping (Int, Int) -> Void,
        onSelectSection: @escaping (Int) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.meta = meta
        self._zoom = zoom
        self.bookmarks = bookmarks
        self.outline = outline
        self.currentSection = currentSection
        self.currentItemIndex = currentItemIndex
        self.onToggleBookmark = onToggleBookmark
        self.onRemoveBookmark = onRemoveBookmark
        self.onJump = onJump
        self.onSelectSection = onSelectSection
        self.onClose = onClose
    }

    var body: some View {
        VStack(spacing: 0) {
            headerBar
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 20) {
                    zoomSection
                    hairline
                    bookmarksSection
                    hairline
                    outlineSection
                    if meta.sections.count > 1 {
                        hairline
                        sectionsSection
                    }
                }
                .padding(20)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(state.theme.background)
        }
        .background(state.theme.background)
    }

    // MARK: - Header

    private var headerBar: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text(text("preview.contents"))
                    .font(ArcaTheme.display(18))
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Button { ArcaHaptics.selection(); onClose() } label: {
                    ArcaGlyph(.close, size: 18, color: state.theme.textPrimary)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(text("common.close"))
            }
            .padding(.leading, 20)
            .padding(.trailing, 8)
            .padding(.vertical, 6)
            .background(state.theme.surface)
            hairline
        }
    }

    // MARK: - Zoom

    private var zoomSection: some View {
        let canOut = zoom > Self.zoomRange.lowerBound + 0.001
        let canIn = zoom < Self.zoomRange.upperBound - 0.001
        let percent = Int((zoom * 100).rounded())
        return VStack(alignment: .leading, spacing: 10) {
            sectionTitle(isRussian ? "Масштаб текста" : "Text zoom")
            HStack(spacing: 10) {
                zoomBtn(.minus, enabled: canOut, label: isRussian ? "Уменьшить текст" : "Decrease text size") {
                    adjustZoom(by: -Self.zoomStep)
                }
                Button { zoom = 1.0; ArcaHaptics.scaleSnap() } label: {
                    Text("\(percent)%")
                        .font(.body.monospacedDigit().weight(.semibold))
                        .foregroundColor(state.theme.textPrimary)
                        .frame(minWidth: 72, minHeight: 44)
                        .background(state.theme.surfaceSecondary)
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(state.theme.outline, lineWidth: 1))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(percent)% — \(text("pages.zoom_reset"))")
                .accessibilityAddTraits(.updatesFrequently)
                zoomBtn(.plus, enabled: canIn, label: isRussian ? "Увеличить текст" : "Increase text size") {
                    adjustZoom(by: Self.zoomStep)
                }
                Spacer(minLength: 0)
            }
        }
    }

    private func zoomBtn(_ glyph: ArcaGlyphKind, enabled: Bool, label: String, action: @escaping () -> Void) -> some View {
        Button { guard enabled else { return }; ArcaHaptics.selection(); action() } label: {
            ArcaGlyph(glyph, size: 16, color: enabled ? state.theme.textPrimary : state.theme.textSecondary.opacity(0.4))
                .frame(minWidth: 44, minHeight: 44)
                .background(state.theme.surfaceSecondary)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(state.theme.outline, lineWidth: 1))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
    }

    private func adjustZoom(by delta: Double) {
        let stepped = ((zoom + delta) * 10).rounded() / 10
        zoom = min(max(stepped, Self.zoomRange.lowerBound), Self.zoomRange.upperBound)
    }

    // MARK: - Bookmarks

    private var bookmarksSection: some View {
        let marked = bookmarks.contains(section: currentSection, itemIndex: currentItemIndex)
        let title = marked
            ? (isRussian ? "Убрать закладку здесь" : "Remove bookmark here")
            : (isRussian ? "Добавить закладку здесь" : "Add bookmark here")
        return VStack(alignment: .leading, spacing: 10) {
            sectionTitle(text("preview.bookmarks"))
            Button { ArcaHaptics.selection(); onToggleBookmark() } label: {
                HStack(spacing: 8) {
                    ArcaGlyph(.bookmark, size: 16, color: marked ? state.theme.accent : state.theme.textPrimary)
                    Text(title).font(.subheadline.weight(.medium)).foregroundColor(marked ? state.theme.accent : state.theme.textPrimary)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(marked ? state.theme.accent.opacity(state.theme.isDark ? 0.22 : 0.14) : state.theme.surfaceSecondary)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(marked ? state.theme.accent : state.theme.outline, lineWidth: 1))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(marked ? [.isButton, .isSelected] : [.isButton])

            if bookmarks.entries.isEmpty {
                emptyNote(isRussian
                    ? "Закладок пока нет. Они хранятся только в памяти до закрытия документа."
                    : "No bookmarks yet. They stay in memory only until you close the document.")
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(bookmarks.entries.enumerated()), id: \.element.id) { index, entry in
                        bookmarkRow(entry)
                        if index + 1 < bookmarks.entries.count { hairline }
                    }
                }
            }
        }
    }

    private func bookmarkRow(_ entry: BookmarkEntry) -> some View {
        let label = entry.label.isEmpty ? sectionLabel(index: entry.section) : entry.label
        return HStack(spacing: 4) {
            Button { ArcaHaptics.selection(); onJump(entry.section, entry.itemIndex) } label: {
                Text(label)
                    .font(.body)
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .padding(.vertical, 6)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            Button { ArcaHaptics.selection(); onRemoveBookmark(entry.id) } label: {
                ArcaGlyph(.close, size: 15, color: state.theme.textSecondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(text("common.delete")): \(label)")
        }
    }

    // MARK: - Outline

    private var outlineSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            sectionTitle(text("preview.outline"))
            if outline.isEmpty {
                emptyNote(isRussian ? "Заголовки не найдены." : "No headings found.")
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(outline.enumerated()), id: \.element.id) { index, entry in
                        Button { ArcaHaptics.selection(); onJump(entry.section, entry.itemIndex) } label: {
                            Text(entry.title)
                                .font(entry.level <= 1 ? .body.weight(.semibold) : .body)
                                .foregroundColor(state.theme.textPrimary)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                                .padding(.leading, CGFloat(min(max(entry.level, 0), 6) * 12))
                                .padding(.vertical, 8)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        if index + 1 < outline.count { hairline }
                    }
                }
            }
        }
    }

    // MARK: - Sections

    private var sectionsSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            sectionTitle(isRussian ? "Разделы" : "Sections")
            VStack(spacing: 0) {
                ForEach(Array(meta.sections.enumerated()), id: \.offset) { index, section in
                    let selected = index == currentSection
                    Button { ArcaHaptics.selection(); onSelectSection(index) } label: {
                        HStack(spacing: 8) {
                            Text(sectionLabel(index: index))
                                .font(selected ? .body.weight(.semibold) : .body)
                                .foregroundColor(selected ? state.theme.accent : state.theme.textPrimary)
                                .lineLimit(1)
                            if section.isHidden {
                                ArcaGlyph(.lock, size: 13, color: state.theme.textSecondary)
                                    .accessibilityLabel(isRussian ? "Скрытый раздел" : "Hidden section")
                            }
                            Spacer(minLength: 8)
                            if selected {
                                ArcaGlyph(.check, size: 16, color: state.theme.accent).accessibilityHidden(true)
                            }
                        }
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
                    if index + 1 < meta.sections.count { hairline }
                }
            }
        }
    }

    // MARK: - Helpers

    private func sectionLabel(index: Int) -> String {
        guard meta.sections.indices.contains(index) else { return isRussian ? "Раздел \(index + 1)" : "Section \(index + 1)" }
        let sec = meta.sections[index]
        if !sec.name.isEmpty { return sec.name }
        switch sec.kind {
        case "Sheet": return isRussian ? "Лист \(index + 1)" : "Sheet \(index + 1)"
        case "Slide": return isRussian ? "Слайд \(index + 1)" : "Slide \(index + 1)"
        case "Page": return isRussian ? "Страница \(index + 1)" : "Page \(index + 1)"
        case "Comments": return isRussian ? "Комментарии \(index + 1)" : "Comments \(index + 1)"
        case "Notes": return isRussian ? "Заметки \(index + 1)" : "Notes \(index + 1)"
        case "Headers": return isRussian ? "Колонтитулы \(index + 1)" : "Headers \(index + 1)"
        default: return isRussian ? "Раздел \(index + 1)" : "Section \(index + 1)"
        }
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title).font(ArcaTheme.display(16)).foregroundColor(state.theme.textPrimary).accessibilityAddTraits(.isHeader)
    }

    private func emptyNote(_ message: String) -> some View {
        Text(message).font(.footnote).foregroundColor(state.theme.textSecondary).padding(.vertical, 4)
    }

    private var hairline: some View {
        Rectangle().fill(state.theme.outline).frame(height: 1).accessibilityHidden(true)
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }
}
