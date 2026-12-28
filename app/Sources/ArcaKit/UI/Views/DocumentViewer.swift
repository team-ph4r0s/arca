// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// Safe read-only document preview coordinator wiring search, contents, text, grid, and page views.
public struct DocumentViewer: View {
    public let report: Report
    public let meta: PreviewMeta
    public let diagnostics: RunDiagnostics

    @EnvironmentObject private var state: AppState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var selectedSectionIndex = 0
    @State private var itemsBySection: [Int: [PreviewItem]] = [:]
    @State private var loadedCounts: [Int: UInt64] = [:]
    @State private var isLoadingItems = false
    @State private var hasSynthetic = false
    @State private var isFullscreen = false
    @State private var isSearchVisible = false
    @State private var isContentsPresented = false
    @State private var isNoticesExpanded = false
    @State private var activeExternalUrl: URL?
    @State private var searchQuery = ""
    @State private var onlyMatches = false
    @State private var searchHits: [SearchHit] = []
    @State private var currentHitIndex = 0
    @State private var outline: [OutlineEntry] = []
    @State private var bookmarks = BookmarksStore()
    @State private var currentItemIndex = 0
    @State private var scrollTarget: ScrollRequest?
    @State private var loadTask: Task<Void, Never>?
    @State private var searchTask: Task<Void, Never>?
    @State private var outlineTask: Task<Void, Never>?
    @State private var loadGeneration = UUID()
    @State private var goingToPages = false
    @State private var didRestoreState = false
    private let docSearch = DocSearch()
    private let docOutline = DocOutline()
    private static let minZoom = 0.6, maxZoom = 3.0, zoomStep = 0.2
    private static let batchSize: UInt32 = 64, maxAutoItemsPerSection: UInt64 = 10_000
    private static let sideRailWidth: CGFloat = 220, maxTextWidth: CGFloat = 820

    private struct ScrollRequest: Equatable { let token = UUID(); let section: Int; let itemIndex: Int }

    public init(report: Report, meta: PreviewMeta, diagnostics: RunDiagnostics) {
        self.report = report; self.meta = meta; self.diagnostics = diagnostics
    }

    public var body: some View {
        ZStack(alignment: .topTrailing) {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                if !isFullscreen {
                    headerBar
                    hairline
                    if isSearchVisible && !meta.sections.isEmpty {
                        DocumentSearchBar(
                            query: $searchQuery, hitCount: searchHits.count, currentHitIndex: currentHitIndex,
                            onlyMatches: $onlyMatches, showOnlyMatches: hasActiveSearch,
                            onSubmit: { runSearch(jumpToCurrent: true) },
                            onStep: { stepSearchHit($0) }, onClose: { closeSearch() }
                        )
                    }
                    if !meta.notices.isEmpty || meta.isTruncated { noticesBanner }
                    if hasSynthetic { syntheticLegendBanner }
                }
                GeometryReader { geo in mainLayout(width: geo.size.width) }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                if !isFullscreen && !meta.sections.isEmpty { bottomReadingBar }
            }
            if isFullscreen { fullscreenExitButton }
        }
        .onAppear { handleAppear() }
        .onDisappear { handleDisappear() }
        .onChange(of: meta) { _ in handleMetaChange() }
        .sheet(isPresented: $isContentsPresented) {
            DocumentContentsSheet(
                meta: meta, zoom: $state.textScale, bookmarks: bookmarks, outline: outline,
                currentSection: clampedSectionIndex, currentItemIndex: currentItemIndex,
                onToggleBookmark: { toggleCurrentBookmark() }, onRemoveBookmark: { bookmarks.remove(id: $0) },
                onJump: { jumpTo(section: $0, itemIndex: $1) }, onSelectSection: { selectSection($0) },
                onClose: { isContentsPresented = false }
            )
            .preferredColorScheme(state.theme.colorScheme)
        }
        .environment(\.openURL, OpenURLAction { url in activeExternalUrl = url; return .handled })
        .alert(text("link.title"), isPresented: Binding(get: { activeExternalUrl != nil }, set: { if !$0 { activeExternalUrl = nil } })) {
            if let url = activeExternalUrl, ExternalLink.isOpenable(url) { Button(isRussian ? "Открыть в браузере" : "Open in browser") { openExternalURL(url) } }
            Button(text("link.copy")) { if let url = activeExternalUrl { SafeClipboard.copy(url.absoluteString) } }
            Button(text("common.cancel"), role: .cancel) {}
        } message: { if let url = activeExternalUrl { Text(linkAlertMessage(for: url)) } }
    }

    // MARK: - Header & Banners

    private var headerBar: some View {
        HStack(spacing: 4) {
            Button { goingToPages = false; state.currentScreen = .report(report: report, diagnostics: diagnostics); ArcaHaptics.selection() } label: {
                HStack(spacing: 6) {
                    ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent).accessibilityHidden(true)
                    Text(isRussian ? "Отчёт" : "Report").font(.body.weight(.medium)).foregroundColor(state.theme.accent)
                }
                .padding(.horizontal, 8).frame(minWidth: 44, minHeight: 44, alignment: .leading).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityLabel(text("common.back"))
            Text(documentTitle).font(.headline).foregroundColor(state.theme.textPrimary).lineLimit(1).truncationMode(.middle).frame(maxWidth: .infinity).accessibilityAddTraits(.isHeader)
            if !meta.sections.isEmpty {
                iconButton(.search, label: text("common.search"), active: isSearchVisible) { isSearchVisible.toggle(); if !isSearchVisible { clearSearch() }; ArcaHaptics.selection() }
                iconButton(.list, label: text("preview.contents")) { refreshOutline(); isContentsPresented = true; ArcaHaptics.selection() }
            }
            iconButton(state.revealHidden ? .eyeOff : .eye, label: state.revealHidden ? (isRussian ? "Скрыть скрытое" : "Hide hidden content") : (isRussian ? "Показать скрытое" : "Show hidden content"), active: state.revealHidden) { toggleRevealHidden() }
            if Capabilities.canSanitize(report.format) {
                iconButton(.sanitize, label: text("verdict.sanitize"), disabled: state.isSanitizeInProgress) { state.sanitizeCurrentDocument(); ArcaHaptics.selection() }
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 4).background(state.theme.surface)
    }

    private func iconButton(_ glyph: ArcaGlyphKind, label: String, active: Bool = false, disabled: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ArcaGlyph(glyph, size: 18, color: active ? state.theme.accent : state.theme.textPrimary)
                .frame(width: 44, height: 44).background(active ? state.theme.surfaceSecondary : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
        }.buttonStyle(.plain).disabled(disabled).opacity(disabled ? 0.45 : 1).accessibilityLabel(label)
    }

    private var noticesBanner: some View {
        let count = meta.notices.count + (meta.isTruncated ? 1 : 0), expanded = isNoticesExpanded || meta.sections.isEmpty
        return VStack(alignment: .leading, spacing: 0) {
            Button { isNoticesExpanded.toggle(); ArcaHaptics.selection() } label: {
                HStack(spacing: 8) {
                    ArcaGlyph(.info, size: 15, color: state.theme.unknownColor).accessibilityHidden(true)
                    Text(isRussian ? "Примечания (\(count))" : "Notes (\(count))").font(.footnote.weight(.medium)).foregroundColor(state.theme.textSecondary)
                    Spacer()
                    ArcaGlyph(expanded ? .chevronUp : .chevronDown, size: 14, color: state.theme.textSecondary).accessibilityHidden(true)
                }.padding(.horizontal, 16).frame(minHeight: 44).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityValue(expanded ? (isRussian ? "Развёрнуто" : "Expanded") : (isRussian ? "Свёрнуто" : "Collapsed"))
            if expanded {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(meta.notices) { n in
                        Text(n.count > 0 ? "\(n.detail.isEmpty ? n.kind : n.detail) (\(n.count))" : (n.detail.isEmpty ? n.kind : n.detail))
                            .font(.caption).foregroundColor(state.theme.textSecondary).fixedSize(horizontal: false, vertical: true)
                    }
                    if meta.isTruncated {
                        Text(isRussian ? "Предпросмотр ограничен по размеру." : "Preview was truncated to stay responsive.")
                            .font(.caption).foregroundColor(state.theme.textSecondary)
                    }
                }.padding(.horizontal, 16).padding(.bottom, 10)
            }
            hairline
        }.background(state.theme.surfaceSecondary)
    }

    private var syntheticLegendBanner: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(text("preview.synthetic_legend")).font(.caption).foregroundColor(state.theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true).padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
            hairline
        }.background(state.theme.surface)
    }

    // MARK: - Main Layout & Section Navigation

    @ViewBuilder
    private func mainLayout(width: CGFloat) -> some View {
        if meta.sections.isEmpty {
            VStack(spacing: 12) {
                ArcaGlyph(.document, size: 28, color: state.theme.textSecondary).accessibilityHidden(true)
                Text(isRussian ? "Нет текста для показа." : "Nothing to display in this preview.").font(.subheadline).foregroundColor(state.theme.textSecondary)
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if !isFullscreen && meta.sections.count > 1 && usesSideRail(width: width) {
            HStack(spacing: 0) {
                ScrollView(.vertical, showsIndicators: true) {
                    LazyVStack(alignment: .leading, spacing: 4) { ForEach(Array(meta.sections.enumerated()), id: \.offset) { sectionButton(index: $0, section: $1, fullWidth: true) } }.padding(10)
                }.frame(width: Self.sideRailWidth).background(state.theme.surface)
                state.theme.outline.frame(width: 1)
                sectionContent
            }
        } else {
            VStack(spacing: 0) {
                if !isFullscreen && meta.sections.count > 1 {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) { ForEach(Array(meta.sections.enumerated()), id: \.offset) { sectionButton(index: $0, section: $1, fullWidth: false) } }.padding(.horizontal, 12).padding(.vertical, 6)
                    }.background(state.theme.surface)
                    hairline
                }
                sectionContent
            }
        }
    }

    private func usesSideRail(width: CGFloat) -> Bool {
        #if os(iOS)
        return horizontalSizeClass == .regular
        #else
        return width >= 760
        #endif
    }

    private func sectionButton(index: Int, section: SectionInfo, fullWidth: Bool) -> some View {
        let isSelected = index == clampedSectionIndex
        let label = sectionLabel(section, at: index)
        return Button { selectSection(index) } label: {
            HStack(spacing: 6) {
                Text(label).font(.footnote.weight(isSelected ? .semibold : .medium))
                    .foregroundColor(isSelected ? state.theme.onAccent : state.theme.textPrimary).lineLimit(1)
                if fullWidth { Spacer(minLength: 4) }
                if section.isHidden {
                    ArcaGlyph(.eyeOff, size: 12, color: isSelected ? state.theme.onAccent : state.theme.textSecondary).accessibilityHidden(true)
                }
            }
            .padding(.horizontal, 12)
            .frame(minWidth: 44, minHeight: 44, alignment: fullWidth ? .leading : .center)
            .frame(maxWidth: fullWidth ? .infinity : nil)
            .background(isSelected ? state.theme.accent : state.theme.surfaceSecondary)
            .clipShape(RoundedRectangle(cornerRadius: fullWidth ? 8 : 22))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(section.isHidden ? "\(label), \(isRussian ? "скрытый" : "hidden")" : label)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    // MARK: - Section Content

    @ViewBuilder
    private var sectionContent: some View {
        let sec = clampedSectionIndex, items = itemsBySection[sec] ?? [], trimmedQuery = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines), activeHitIndex = currentHitItemIndex(in: sec)
        if items.isEmpty && isLoadingItems {
            ProgressView().tint(state.theme.accent).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if items.isEmpty {
            Text(isRussian ? "Этот раздел пуст." : "This section is empty.").font(.subheadline).foregroundColor(state.theme.textSecondary).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if isGridSection(items) {
            let header = firstGridHeader(in: items)
            DocumentGridView(header: header, rows: filteredGridRows(items: items, section: sec, keepHeader: header != nil), columnNames: accessColumnNames(in: items), scale: CGFloat(state.textScale), searchQuery: trimmedQuery, currentHitItemIndex: activeHitIndex, onOpenLink: { activeExternalUrl = $0 }).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            let filtered = filteredTextItems(items: items, section: sec)
            ScrollViewReader { proxy in
                ScrollView(.vertical, showsIndicators: true) {
                    DocumentTextView(items: filtered.items, itemIndices: filtered.indices, scale: CGFloat(state.textScale), searchQuery: trimmedQuery, currentHitItemIndex: activeHitIndex, onOpenLink: { activeExternalUrl = $0 }, onHasSynthetic: { if !hasSynthetic { hasSynthetic = true } })
                        .padding(.horizontal, 16).padding(.vertical, 12).frame(maxWidth: Self.maxTextWidth, alignment: .leading).frame(maxWidth: .infinity)
                }
                .onChange(of: scrollTarget) { target in
                    guard let target, target.section == sec else { return }
                    if reduceMotion {
                        proxy.scrollTo(target.itemIndex, anchor: .top)
                    } else {
                        withAnimation(.easeInOut(duration: 0.2)) { proxy.scrollTo(target.itemIndex, anchor: .top) }
                    }
                }
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Bottom Reading Bar & Fullscreen Exit

    private var bottomReadingBar: some View {
        VStack(spacing: 0) {
            hairline
            VStack(spacing: 2) {
                Text(readingInfoLine)
                    .font(.caption.monospacedDigit()).foregroundColor(state.theme.textSecondary)
                    .lineLimit(1).truncationMode(.tail).frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12).padding(.top, 6)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        zoomControls
                        Spacer(minLength: 12)
                        if Capabilities.canRender(report.format) {
                            barButton(Capabilities.isPresentation(report.format) ? text("pages.slides_title") : (isRussian ? "Страницы" : "Pages"), glyph: .document, prominent: true) {
                                goingToPages = true; saveNavState(); state.openPages(report: report, diagnostics: diagnostics)
                            }
                        }
                        iconButton(isFullscreen ? .fullscreenExit : .fullscreen, label: text(isFullscreen ? "preview.fullscreen_exit" : "preview.fullscreen_enter")) {
                            isFullscreen.toggle(); ArcaHaptics.selection()
                        }
                        barButton(text(state.autoImages ? "preview.pictures_hide" : "preview.pictures_show"), glyph: .image, prominent: false) {
                            state.autoImages.toggle(); ArcaHaptics.selection()
                        }
                    }
                    .padding(.horizontal, 8).padding(.bottom, 4).frame(minWidth: 320)
                }
            }
            .background(state.theme.surface.ignoresSafeArea(edges: .bottom))
        }
    }

    private var zoomControls: some View {
        HStack(spacing: 0) {
            iconButton(.minus, label: isRussian ? "Уменьшить масштаб" : "Zoom out", disabled: state.textScale <= Self.minZoom + 0.001) { adjustZoom(-Self.zoomStep) }
            Button { state.textScale = 1.0; ArcaHaptics.scaleSnap() } label: {
                Text("\(Int((state.textScale * 100).rounded()))%")
                    .font(.caption.weight(.semibold).monospacedDigit()).foregroundColor(state.theme.textPrimary)
                    .frame(minWidth: 48, minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("pages.zoom_reset"))
            .accessibilityValue("\(Int((state.textScale * 100).rounded()))%")
            iconButton(.plus, label: isRussian ? "Увеличить масштаб" : "Zoom in", disabled: state.textScale >= Self.maxZoom - 0.001) { adjustZoom(Self.zoomStep) }
        }
    }

    private func barButton(_ title: String, glyph: ArcaGlyphKind, prominent: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                ArcaGlyph(glyph, size: 15, color: prominent ? state.theme.accent : state.theme.textPrimary).accessibilityHidden(true)
                Text(title).font(.footnote.weight(prominent ? .semibold : .medium)).foregroundColor(prominent ? state.theme.accent : state.theme.textPrimary).lineLimit(1)
            }.padding(.horizontal, 10).frame(minWidth: 44, minHeight: 44).background(prominent ? state.theme.surfaceSecondary : Color.clear).clipShape(RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private var fullscreenExitButton: some View {
        Button { isFullscreen = false; ArcaHaptics.selection() } label: {
            ArcaGlyph(.fullscreenExit, size: 18, color: state.theme.textPrimary).frame(width: 48, height: 48).background(state.theme.surface).clipShape(Circle())
                .overlay(Circle().strokeBorder(state.theme.outline, lineWidth: 1)).contentShape(Circle())
        }.buttonStyle(.plain).padding(14).accessibilityLabel(text("preview.fullscreen_exit"))
    }

    private var hairline: some View { state.theme.outline.frame(height: 1) }

    // MARK: - Lifecycle, Loading & Actions

    private func handleAppear() {
        goingToPages = false
        if !didRestoreState {
            didRestoreState = true
            if let saved = ViewerNavMemory.restore(for: navSessionKey) {
                selectedSectionIndex = saved.section; currentItemIndex = saved.itemIndex; bookmarks = saved.bookmarks
                if saved.itemIndex > 0 { scrollTarget = ScrollRequest(section: saved.section, itemIndex: saved.itemIndex) }
            }
        }
        selectedSectionIndex = clampedSectionIndex; ensureSectionLoaded(clampedSectionIndex)
    }
    private func handleDisappear() { cancelTasks(); if goingToPages { saveNavState() } else { ViewerNavMemory.reset() } }
    private func handleMetaChange() { resetLoadedData(resetBookmarks: false); selectedSectionIndex = clampedSectionIndex; ensureSectionLoaded(clampedSectionIndex) }
    private func toggleRevealHidden() { resetLoadedData(resetBookmarks: true); ViewerNavMemory.reset(); state.revealHidden.toggle(); state.proceedToViewer(report: report, diagnostics: diagnostics); ArcaHaptics.selection() }
    private func resetLoadedData(resetBookmarks: Bool) {
        cancelTasks(); itemsBySection.removeAll(); loadedCounts.removeAll(); searchHits = []; currentHitIndex = 0; outline = []; hasSynthetic = false
        if resetBookmarks { bookmarks.reset() }
    }

    private func ensureSectionLoaded(_ section: Int) {
        guard meta.sections.indices.contains(section) else { return }
        let limit = min(UInt64(max(0, meta.sections[section].totalItems)), Self.maxAutoItemsPerSection)
        let already = loadedCounts[section] ?? 0
        guard already < limit else { refreshOutline(); if hasActiveSearch { runSearch(jumpToCurrent: false) }; return }
        loadTask?.cancel()
        let generation = UUID(); loadGeneration = generation; isLoadingItems = already == 0
        loadTask = Task {
            var offset = already
            while offset < limit && !Task.isCancelled && loadGeneration == generation {
                do {
                    let batch = try await state.previewItems(section: UInt32(section), from: offset, count: Self.batchSize)
                    guard !Task.isCancelled && loadGeneration == generation else { return }
                    if batch.isEmpty { break }
                    var list = itemsBySection[section] ?? []; list.append(contentsOf: batch)
                    itemsBySection[section] = list; offset += UInt64(batch.count); loadedCounts[section] = offset
                    isLoadingItems = false; await Task.yield()
                } catch is CancellationError { return }
                catch let err as ArcaError {
                    guard loadGeneration == generation else { return }
                    isLoadingItems = false; state.activeError = err; return
                } catch {
                    guard loadGeneration == generation else { return }
                    isLoadingItems = false; state.activeError = .fault; return
                }
            }
            guard !Task.isCancelled && loadGeneration == generation else { return }
            isLoadingItems = false; refreshOutline()
            if hasActiveSearch { runSearch(jumpToCurrent: false) }
        }
    }

    private func runSearch(jumpToCurrent: Bool) {
        searchTask?.cancel()
        guard hasActiveSearch else { searchHits = []; currentHitIndex = 0; onlyMatches = false; return }
        let query = searchQuery, snapshot = itemsBySection
        searchTask = Task {
            let hits = await docSearch.search(query: query, itemsBySection: snapshot)
            guard !Task.isCancelled else { return }
            searchHits = hits
            guard !hits.isEmpty else { currentHitIndex = 0; return }
            currentHitIndex = min(currentHitIndex, hits.count - 1)
            if jumpToCurrent {
                let hit = hits[currentHitIndex]
                selectedSectionIndex = min(max(0, hit.section), max(0, meta.sections.count - 1))
                currentItemIndex = hit.itemIndex
                scrollTarget = ScrollRequest(section: selectedSectionIndex, itemIndex: hit.itemIndex)
            }
        }
    }

    private func stepSearchHit(_ delta: Int) {
        guard !searchHits.isEmpty else { return }
        let count = searchHits.count
        currentHitIndex = (currentHitIndex + delta % count + count) % count
        jumpTo(section: searchHits[currentHitIndex].section, itemIndex: searchHits[currentHitIndex].itemIndex)
    }

    private func closeSearch() { isSearchVisible = false; clearSearch() }
    private func clearSearch() { searchTask?.cancel(); searchQuery = ""; onlyMatches = false; searchHits = []; currentHitIndex = 0 }

    private func refreshOutline() {
        outlineTask?.cancel(); let snapshot = itemsBySection
        outlineTask = Task { let entries = await docOutline.extract(itemsBySection: snapshot); if !Task.isCancelled { outline = entries } }
    }
    private func toggleCurrentBookmark() {
        let sec = clampedSectionIndex
        let label = (itemsBySection[sec].flatMap { $0.indices.contains(currentItemIndex) ? DocSearch.itemText($0[currentItemIndex]) : nil }).flatMap { $0.isEmpty ? nil : $0 }
            ?? (meta.sections.indices.contains(sec) ? sectionLabel(meta.sections[sec], at: sec) : documentTitle)
        bookmarks.toggle(section: sec, itemIndex: currentItemIndex, label: label); ArcaHaptics.selection()
    }
    private func selectSection(_ index: Int) { guard meta.sections.indices.contains(index) else { return }; selectedSectionIndex = index; currentItemIndex = 0; ensureSectionLoaded(index); ArcaHaptics.selection() }
    private func jumpTo(section: Int, itemIndex: Int) { guard meta.sections.indices.contains(section) else { return }; selectedSectionIndex = section; currentItemIndex = max(0, itemIndex); isContentsPresented = false; ensureSectionLoaded(section); scrollTarget = ScrollRequest(section: section, itemIndex: currentItemIndex); ArcaHaptics.selection() }
    private func adjustZoom(_ delta: Double) { state.textScale = min(max(((state.textScale + delta) * 10).rounded() / 10, Self.minZoom), Self.maxZoom); ArcaHaptics.selection() }
    private func cancelTasks() { loadTask?.cancel(); loadTask = nil; searchTask?.cancel(); searchTask = nil; outlineTask?.cancel(); outlineTask = nil }
    private func saveNavState() { ViewerNavMemory.save(key: navSessionKey, section: clampedSectionIndex, itemIndex: currentItemIndex, bookmarks: bookmarks) }

    // MARK: - Helpers

    private var clampedSectionIndex: Int { meta.sections.isEmpty ? 0 : min(max(0, selectedSectionIndex), meta.sections.count - 1) }
    private var hasActiveSearch: Bool { !searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    private var navSessionKey: String { "\(report.sha256)|\(meta.format)|\(meta.sections.count)|\(meta.totalItems)|\(state.revealHidden)" }
    private func currentHitItemIndex(in section: Int) -> Int? {
        guard searchHits.indices.contains(currentHitIndex), searchHits[currentHitIndex].section == section else { return nil }
        return searchHits[currentHitIndex].itemIndex
    }
    private func isGridSection(_ items: [PreviewItem]) -> Bool {
        items.contains { if case .gridHeader = $0 { return true }; if case .gridRow = $0 { return true }; return false }
    }
    private func firstGridHeader(in items: [PreviewItem]) -> GridHeader? {
        for item in items { if case .gridHeader(let gh) = item { return gh } }; return nil
    }
    private func accessColumnNames(in items: [PreviewItem]) -> [String] {
        guard meta.format.hasPrefix("Access"), let gh = firstGridHeader(in: items) else { return [] }
        let cols = min(max(gh.cols, 0), 200)
        for item in items {
            if case .gridRow(let gr) = item {
                var names = Array(repeating: "", count: cols)
                for c in gr.cells where c.column >= 0 && c.column < cols { names[c.column] = c.text }
                return names
            }
        }
        return []
    }
    private func filteredGridRows(items: [PreviewItem], section: Int, keepHeader: Bool) -> [(itemIndex: Int, row: GridRow)] {
        let allowed = (onlyMatches && hasActiveSearch) ? Set(DocSearch.matchedIndices(in: searchHits, section: section, keepHeader: keepHeader)) : nil
        return items.enumerated().compactMap { idx, item in
            guard case .gridRow(let row) = item, allowed?.contains(idx) ?? true else { return nil }; return (itemIndex: idx, row: row)
        }
    }
    private func filteredTextItems(items: [PreviewItem], section: Int) -> (items: [PreviewItem], indices: [Int]) {
        guard onlyMatches && hasActiveSearch else { return (items, Array(items.indices)) }
        let allowed = Set(DocSearch.matchedIndices(in: searchHits, section: section, keepHeader: false))
        var outItems: [PreviewItem] = [], outIndices: [Int] = []
        for (idx, item) in items.enumerated() where allowed.contains(idx) { outItems.append(item); outIndices.append(idx) }
        return (outItems, outIndices)
    }
    private var readingInfoLine: String {
        let sec = clampedSectionIndex, loaded = itemsBySection[sec]?.count ?? 0
        let total = meta.sections.indices.contains(sec) ? max(0, Int(meta.sections[sec].totalItems)) : 0
        var parts = [isRussian ? "Раздел \(sec + 1) / \(max(1, meta.sections.count))" : "Section \(sec + 1) / \(max(1, meta.sections.count))"]
        if total > 0 { parts.append("\(min(loaded, total)) / \(total)") }
        if meta.isTruncated { parts.append(isRussian ? "часть документа" : "truncated") }
        return parts.joined(separator: " · ")
    }
    private var documentTitle: String {
        report.meta.first {
            let k = $0.key.lowercased(), n = $0.name.lowercased()
            return (k == "title" || n == "title" || n == "название") && !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }?.value ?? text("preview.title")
    }
    private func sectionLabel(_ section: SectionInfo, at index: Int) -> String {
        if !section.name.isEmpty { return section.name }
        let map: [String: (String, String)] = ["Sheet": ("Лист", "Sheet"), "Slide": ("Слайд", "Slide"), "Page": ("Страница", "Page"), "Comments": ("Комментарии", "Comments"), "Notes": ("Заметки", "Notes"), "Headers": ("Колонтитулы", "Headers")]
        let pair = map[section.kind] ?? ("Раздел", "Section"); return "\(isRussian ? pair.0 : pair.1) \(index + 1)"
    }
    private func linkAlertMessage(for url: URL) -> String {
        let inspection = ExternalLink.inspect(url.absoluteString)
        var lines = [url.absoluteString]
        if inspection.isSuspicious { lines.append("\n\((isRussian ? "Предупреждение: " : "Warning: "))" + inspection.warnings.map(warningLabel).joined(separator: ", ")) }
        lines.append("\n" + (ExternalLink.isOpenable(url)
            ? (isRussian ? "Открывайте ссылку, только если доверяете этому адресу." : "Only open this link if you trust the address.")
            : (isRussian ? "Такие адреса Arca не открывает — можно только скопировать." : "Arca does not open this address type. You can copy it instead.")))
        return lines.joined(separator: "\n")
    }
    private func warningLabel(_ w: ExternalLink.HostWarning) -> String {
        switch w {
        case .punycodeIDN: return "Punycode / IDN"
        case .nonASCIIHost: return isRussian ? "символы не ASCII" : "non-ASCII host"
        case .mixedScripts: return isRussian ? "смешанные алфавиты" : "mixed scripts"
        case .userinfoTrick: return isRussian ? "подмена через @" : "userinfo (@) trick"
        case .backslashInAuthority: return isRussian ? "обратная косая черта" : "backslash in authority"
        case .nonWebScheme: return isRussian ? "не веб-ссылка" : "non-web scheme"
        case .emptyHost: return isRussian ? "пустой адрес" : "empty host"
        }
    }
    private func openExternalURL(_ url: URL) {
        #if canImport(UIKit)
        UIApplication.shared.open(url)
        #elseif canImport(AppKit)
        NSWorkspace.shared.open(url)
        #endif
    }
    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }
    private var isRussian: Bool { state.appLanguage == .russian || (state.appLanguage == .system && (Locale.preferredLanguages.first?.hasPrefix("ru") ?? false)) }
}

/// In-memory navigation state surviving `Text <-> Pages` round trips (never persisted to disk).
@MainActor private enum ViewerNavMemory {
    struct Snapshot { let key: String; let section: Int; let itemIndex: Int; let bookmarks: BookmarksStore }
    private static var current: Snapshot?
    static func save(key: String, section: Int, itemIndex: Int, bookmarks: BookmarksStore) { current = Snapshot(key: key, section: section, itemIndex: itemIndex, bookmarks: bookmarks) }
    static func restore(for key: String) -> Snapshot? { current?.key == key ? current : nil }
    static func reset() { current = nil }
}
