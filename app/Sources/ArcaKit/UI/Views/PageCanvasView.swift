// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Vector page renderer backed by the isolated sandbox (`ARCA_OP_RENDER`).
/// Supports a virtualized continuous strip (default) and single-page viewing, bounded LRU caching,
/// pinch/step/double-tap zoom, dark paper inversion, go-to-page navigation, and image inspection.
struct PageCanvasView: View {
    let onBackToText: (() -> Void)?
    let isSlides: Bool

    @EnvironmentObject private var state: AppState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var pageIndex = 0
    @State private var totalPages = 0
    @State private var isStripMode = true

    @State private var pageCache: [Int: PageDrawing] = [:]
    @State private var pageOrder: [Int] = []
    @State private var failedPages: Set<Int> = []
    @State private var loadingPages: Set<Int> = []
    @State private var loadTasks: [Int: Task<Void, Never>] = [:]
    @State private var prefetchTask: Task<Void, Never>?
    @State private var pictureTask: Task<Void, Never>?
    @State private var visiblePages: Set<Int> = []
    @State private var lastJumpAt: Date = .distantPast
    @State private var hasInitialized = false

    @State private var zoom: CGFloat = 1.0
    @State private var pinchStart: CGFloat = 1.0
    @State private var referenceAspect: CGFloat = 1.414
    @State private var isGoToPresented = false
    @State private var goToInput = ""
    @State private var scrollRequest: ScrollRequest?

    private struct ScrollRequest: Equatable { let token = UUID(); let page: Int }

    private static let maxCachedPages = 12
    private static let autoPictureLimit = 24
    private static let minZoom: CGFloat = 1.0, maxZoom: CGFloat = 4.0, zoomStep: CGFloat = 0.25
    private static let pageGap: CGFloat = 12, sideInset: CGFloat = 12, touchTarget: CGFloat = 44

    init(onBackToText: (() -> Void)? = nil, isSlides: Bool = false) {
        self.onBackToText = onBackToText
        self.isSlides = isSlides
    }

    var body: some View {
        VStack(spacing: 0) {
            topBar
            hairline
            canvasArea
            if totalPages > 0 { bottomBar }
        }
        .background(state.theme.background)
        .onAppear { handleAppear() }
        .onDisappear { cancelAllTasks() }
        .onChange(of: state.autoImages) { enabled in
            if enabled, let current = pageCache[pageIndex] { schedulePictures(for: current) }
        }
        .alert(text("pages.goto"), isPresented: $isGoToPresented) {
            TextField(goToHintText, text: $goToInput).autocorrectionDisabled(true)
                #if os(iOS)
                .keyboardType(.numberPad)
                .textInputAutocapitalization(.never)
                #endif
            Button(text("pages.goto")) { submitGoTo() }
            Button(text("common.cancel"), role: .cancel) { goToInput = "" }
        } message: { Text(goToHintText) }
    }

    // MARK: - Top Bar

    private var topBar: some View {
        let modeKey = isStripMode ? "pages.mode_single" : "pages.mode_strip"
        let zoomPercent = Int((zoom * 100).rounded())
        return HStack(spacing: 4) {
            labeledBarButton(text(modeKey), glyph: isStripMode ? .document : .list, tinted: true, prominent: false, action: toggleMode)
                .accessibilityLabel(text(modeKey))
            Spacer(minLength: 4)
            HStack(spacing: 0) {
                barIconButton(.minus, label: isRussian ? "Уменьшить масштаб" : "Zoom out", color: state.theme.textPrimary, disabled: zoom <= Self.minZoom + 0.001) { adjustZoom(-Self.zoomStep) }
                Button { animateZoom { setZoom(Self.minZoom) }; ArcaHaptics.scaleSnap() } label: {
                    Text("\(zoomPercent)%").font(.footnote.weight(.semibold).monospacedDigit()).foregroundColor(state.theme.textPrimary)
                        .frame(minWidth: 48, minHeight: Self.touchTarget).contentShape(Rectangle())
                }
                .buttonStyle(.plain).accessibilityLabel("\(zoomPercent)%, \(text("pages.zoom_reset"))")
                barIconButton(.plus, label: isRussian ? "Увеличить масштаб" : "Zoom in", color: state.theme.textPrimary, disabled: zoom >= Self.maxZoom - 0.001) { adjustZoom(Self.zoomStep) }
            }
        }
        .padding(.horizontal, 4).background(state.theme.surface)
    }

    // MARK: - Canvas Area

    private var canvasArea: some View {
        GeometryReader { geo in
            let fitWidth = max(1, geo.size.width - Self.sideInset * 2)
            Group {
                if totalPages == 0 {
                    firstPagePlaceholder(fitWidth: fitWidth, minHeight: geo.size.height)
                } else if isStripMode {
                    stripContent(fitWidth: fitWidth)
                } else {
                    singleContent(fitWidth: fitWidth, viewport: geo.size)
                }
            }
            .simultaneousGesture(
                MagnificationGesture()
                    .onChanged { value in zoom = Self.clampZoom(pinchStart * value) }
                    .onEnded { _ in
                        if zoom < 1.03 { animateZoom { setZoom(Self.minZoom) }; ArcaHaptics.scaleSnap() } else { pinchStart = zoom }
                    }
            )
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func stripContent(fitWidth: CGFloat) -> some View {
        ScrollViewReader { proxy in
            ScrollView([.vertical, .horizontal]) {
                LazyVStack(spacing: Self.pageGap) {
                    ForEach(0..<pageCount, id: \.self) { index in
                        pageSlot(index: index, fitWidth: fitWidth).id(index)
                            .onAppear { visiblePages.insert(index); ensurePageLoaded(index); syncStripPageIndex() }
                            .onDisappear { visiblePages.remove(index); if index != pageIndex { cancelLoad(index) }; syncStripPageIndex() }
                    }
                }
                .padding(.horizontal, Self.sideInset).padding(.vertical, Self.pageGap)
            }
            .onChange(of: scrollRequest) { request in
                guard let request else { return }
                let action = { proxy.scrollTo(request.page, anchor: .top) }
                if reduceMotion { action() } else { withAnimation(.easeInOut(duration: 0.2), action) }
            }
        }
    }

    private func singleContent(fitWidth: CGFloat, viewport: CGSize) -> some View {
        ScrollView([.vertical, .horizontal]) {
            pageSlot(index: pageIndex, fitWidth: fitWidth).padding(Self.sideInset)
                .frame(minWidth: viewport.width, minHeight: viewport.height, alignment: .center)
        }
    }

    @ViewBuilder
    private func firstPagePlaceholder(fitWidth: CGFloat, minHeight: CGFloat) -> some View {
        if failedPages.contains(0) {
            errorState(index: 0, width: fitWidth).frame(maxWidth: .infinity).frame(minHeight: min(minHeight, 260))
        } else {
            ProgressView().tint(state.theme.accent).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func pageSlot(index: Int, fitWidth: CGFloat) -> some View {
        let width = fitWidth * zoom
        if let drawing = pageCache[index], drawing.width > 0, drawing.height > 0 {
            let height = max(1, width * CGFloat(drawing.height / drawing.width))
            let pictures = state.decodedPictures, invert = state.theme.invertSheet
            VStack(alignment: .leading, spacing: 6) {
                Canvas { context, size in
                    PageCanvasRenderer.paint(drawing, pictures: pictures, invertSheet: invert, in: &context, size: size)
                }
                .frame(width: width, height: height).background(invert ? state.theme.surface : Color.white)
                .overlay(RoundedRectangle(cornerRadius: 2).strokeBorder(state.theme.outline, lineWidth: 1))
                .contentShape(Rectangle())
                .gesture(
                    SpatialTapGesture(count: 2)
                        .onEnded { _ in animateZoom { setZoom(zoom > 1.05 ? Self.minZoom : 2.0) }; ArcaHaptics.scaleSnap() }
                        .exclusively(before: SpatialTapGesture(count: 1).onEnded { value in
                            handleCanvasTap(value.location, in: drawing, width: width)
                        })
                )
                .accessibilityLabel(pageAccessibilityLabel(index))
                if drawing.isTruncated || drawing.isApproximate {
                    Text(noticeText(truncated: drawing.isTruncated)).font(.caption2).foregroundColor(state.theme.textSecondary)
                }
            }
        } else if failedPages.contains(index) {
            errorState(index: index, width: width)
        } else {
            RoundedRectangle(cornerRadius: 2).fill(state.theme.surface)
                .overlay(RoundedRectangle(cornerRadius: 2).strokeBorder(state.theme.outline, lineWidth: 1))
                .overlay(ProgressView().tint(state.theme.accent))
                .frame(width: width, height: max(120, width * referenceAspect))
                .accessibilityLabel(pageAccessibilityLabel(index))
        }
    }

    private func errorState(index: Int, width: CGFloat) -> some View {
        VStack(spacing: 10) {
            Text(isRussian ? "Эту страницу не удалось отрисовать." : "This page could not be rendered.")
                .font(.footnote).foregroundColor(state.theme.textSecondary).multilineTextAlignment(.center)
            Button { failedPages.remove(index); ensurePageLoaded(index); ArcaHaptics.selection() } label: {
                Text(text("common.retry")).font(.footnote.weight(.semibold)).foregroundColor(state.theme.accent)
                    .padding(.horizontal, 14).frame(minWidth: Self.touchTarget, minHeight: Self.touchTarget)
                    .background(state.theme.surfaceSecondary).clipShape(RoundedRectangle(cornerRadius: 8))
            }.buttonStyle(.plain)
        }
        .padding(16).frame(width: width).frame(minHeight: 180).background(state.theme.surface)
        .overlay(RoundedRectangle(cornerRadius: 2).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    // MARK: - Bottom Bar (edge-to-edge)

    private var bottomBar: some View {
        VStack(spacing: 0) {
            hairline
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    if pageCount > 1 {
                        Slider(
                            value: Binding(get: { Double(min(max(0, pageIndex), pageCount - 1)) }, set: { goToPage(Int($0.rounded())) }),
                            in: 0...Double(pageCount - 1), step: 1
                        )
                        .tint(state.theme.accent).frame(minHeight: Self.touchTarget)
                        .accessibilityLabel(text(isSlides ? "pages.slides_title" : "pages.title"))
                    } else { Spacer() }
                    Button {
                        guard pageCount > 1 else { return }
                        goToInput = "\(pageIndex + 1)"; isGoToPresented = true; ArcaHaptics.selection()
                    } label: {
                        Text("\(pageIndex + 1) / \(pageCount)").font(.footnote.weight(.semibold).monospacedDigit())
                            .foregroundColor(state.theme.textPrimary).padding(.horizontal, 10)
                            .frame(minWidth: 48, minHeight: Self.touchTarget).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).disabled(pageCount <= 1)
                    .accessibilityLabel(pageCount > 1 ? "\(pageIndex + 1) / \(pageCount), \(text("pages.goto"))" : "\(pageIndex + 1) / \(pageCount)")
                }
                .padding(.horizontal, 12)

                HStack(spacing: 4) {
                    if let onBackToText {
                        labeledBarButton(text("pages.text_tab"), glyph: .document, tinted: true, prominent: true) {
                            ArcaHaptics.selection(); onBackToText()
                        }
                    }
                    labeledBarButton(
                        text(state.autoImages ? "preview.pictures_hide" : "preview.pictures_show"),
                        glyph: .image, tinted: state.autoImages, prominent: false
                    ) { state.autoImages.toggle(); ArcaHaptics.selection() }
                    Spacer(minLength: 4)
                    barIconButton(.back, label: text("pages.prev"), color: state.theme.accent, disabled: pageIndex <= 0) { goToPage(pageIndex - 1) }
                    barIconButton(.chevronRight, label: text("pages.next"), color: state.theme.accent, disabled: pageIndex + 1 >= pageCount) { goToPage(pageIndex + 1) }
                }
                .padding(.horizontal, 8).padding(.bottom, 2)
            }
            .background(state.theme.surface.ignoresSafeArea(edges: .bottom))
        }
    }

    private func barIconButton(_ glyph: ArcaGlyphKind, label: String, color: Color, disabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ArcaGlyph(glyph, size: 17, color: disabled ? state.theme.textSecondary.opacity(0.45) : color)
                .frame(width: Self.touchTarget, height: Self.touchTarget).contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(disabled).accessibilityLabel(label)
    }

    private func labeledBarButton(_ title: String, glyph: ArcaGlyphKind, tinted: Bool, prominent: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                ArcaGlyph(glyph, size: 15, color: tinted ? state.theme.accent : state.theme.textSecondary).accessibilityHidden(true)
                Text(title).font(.footnote.weight(prominent ? .semibold : .medium))
                    .foregroundColor(tinted ? state.theme.accent : state.theme.textPrimary)
                    .lineLimit(1).minimumScaleFactor(0.8)
            }
            .padding(.horizontal, prominent ? 10 : 8).frame(minWidth: Self.touchTarget, minHeight: Self.touchTarget)
            .background(prominent ? state.theme.surfaceSecondary : Color.clear).clipShape(RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private var hairline: some View { state.theme.outline.frame(height: 1) }

    // MARK: - Loading, LRU Cache & Prefetch

    private func handleAppear() {
        guard !hasInitialized else { return }
        hasInitialized = true
        if isSlides { referenceAspect = 9.0 / 16.0 }
        ensurePageLoaded(pageIndex)
    }

    private func ensurePageLoaded(_ index: Int) {
        guard index >= 0, (totalPages == 0 || index < totalPages) else { return }
        if let cached = pageCache[index] {
            touchPage(index)
            if index == pageIndex { schedulePictures(for: cached); schedulePrefetch(around: index) }
            return
        }
        guard !loadingPages.contains(index) else { return }
        loadingPages.insert(index); failedPages.remove(index)
        loadTasks[index] = Task {
            do {
                let page = try await state.renderPage(index)
                guard !Task.isCancelled else { return }
                loadingPages.remove(index); loadTasks.removeValue(forKey: index)
                storePage(page, for: index)
                if index == pageIndex {
                    schedulePictures(for: page); schedulePrefetch(around: index)
                } else if isStripMode, abs(index - pageIndex) <= 1, state.autoImages {
                    await decodePictures(for: page)
                }
            } catch {
                guard !Task.isCancelled else { return }
                loadingPages.remove(index); loadTasks.removeValue(forKey: index)
                if !(error is CancellationError) { failedPages.insert(index) }
            }
        }
    }

    private func schedulePrefetch(around center: Int) {
        prefetchTask?.cancel()
        guard totalPages > 1 else { return }
        let neighbors = [center + 1, center - 1].filter { $0 >= 0 && $0 < totalPages && pageCache[$0] == nil && !loadingPages.contains($0) }
        guard !neighbors.isEmpty else { return }
        prefetchTask = Task {
            for target in neighbors {
                if Task.isCancelled { return }
                if pageCache[target] != nil || loadingPages.contains(target) { continue }
                if let page = try? await state.renderPage(target), !Task.isCancelled { storePage(page, for: target) }
            }
        }
    }

    private func schedulePictures(for drawing: PageDrawing) {
        pictureTask?.cancel()
        guard state.autoImages, !drawing.imageIds.isEmpty else { return }
        pictureTask = Task { await decodePictures(for: drawing) }
    }

    private func decodePictures(for drawing: PageDrawing) async {
        guard state.autoImages else { return }
        for id in drawing.imageIds.prefix(Self.autoPictureLimit) {
            if Task.isCancelled { return }
            _ = await state.picture(id: id)
        }
    }

    private func touchPage(_ index: Int) {
        if let pos = pageOrder.firstIndex(of: index) { pageOrder.remove(at: pos) }
        pageOrder.append(index)
    }

    private func storePage(_ drawing: PageDrawing, for index: Int) {
        totalPages = drawing.pages > 0 ? drawing.pages : max(1, totalPages)
        if drawing.width > 0, drawing.height > 0, (index == pageIndex || pageCache.isEmpty) {
            let ratio = CGFloat(drawing.height / drawing.width)
            if ratio.isFinite { referenceAspect = min(4.0, max(0.3, ratio)) }
        }
        pageCache[index] = drawing; touchPage(index)
        while pageOrder.count > Self.maxCachedPages {
            let candidate = pageOrder.removeFirst()
            if candidate == pageIndex, !pageOrder.isEmpty { pageOrder.append(candidate); continue }
            pageCache.removeValue(forKey: candidate)
        }
    }

    private func cancelLoad(_ index: Int) { loadTasks.removeValue(forKey: index)?.cancel(); loadingPages.remove(index) }

    private func cancelAllTasks() {
        prefetchTask?.cancel(); prefetchTask = nil; pictureTask?.cancel(); pictureTask = nil
        for task in loadTasks.values { task.cancel() }
        loadTasks.removeAll(); loadingPages.removeAll()
    }

    // MARK: - Actions & Helpers

    private var pageCount: Int { max(1, totalPages) }

    private func toggleMode() {
        isStripMode.toggle()
        if isStripMode { lastJumpAt = Date(); scrollRequest = ScrollRequest(page: pageIndex) } else { ensurePageLoaded(pageIndex) }
        ArcaHaptics.selection()
    }

    private func goToPage(_ rawIndex: Int) {
        let clamped = min(max(0, rawIndex), pageCount - 1)
        guard clamped != pageIndex else { return }
        pageIndex = clamped; lastJumpAt = Date(); ensurePageLoaded(clamped)
        if isStripMode { scrollRequest = ScrollRequest(page: clamped) }
        ArcaHaptics.selection()
    }

    private func syncStripPageIndex() {
        guard isStripMode, Date().timeIntervalSince(lastJumpAt) > 0.35, let first = visiblePages.min() else { return }
        let clamped = min(max(0, first), pageCount - 1)
        guard clamped != pageIndex else { return }
        pageIndex = clamped
        if let current = pageCache[clamped] { schedulePictures(for: current); schedulePrefetch(around: clamped) }
    }

    private func submitGoTo() {
        let trimmed = goToInput.trimmingCharacters(in: .whitespacesAndNewlines); goToInput = ""
        guard let target = Int(trimmed), (1...pageCount).contains(target) else { return }
        goToPage(target - 1)
    }

    private func handleCanvasTap(_ location: CGPoint, in drawing: PageDrawing, width: CGFloat) {
        let scale = width / CGFloat(max(drawing.width, 1))
        guard scale > 0, let imageId = PageCanvasRenderer.hitTestImage(in: drawing, at: CGPoint(x: location.x / scale, y: location.y / scale)) else { return }
        state.inspectImage(imageId: imageId); ArcaHaptics.selection()
    }

    private static func clampZoom(_ value: CGFloat) -> CGFloat { value.isFinite ? min(maxZoom, max(minZoom, value)) : minZoom }
    private func setZoom(_ value: CGFloat) { zoom = Self.clampZoom(value); pinchStart = zoom }
    private func adjustZoom(_ delta: CGFloat) { animateZoom { setZoom(((zoom + delta) * 4).rounded() / 4) }; ArcaHaptics.selection() }
    private func animateZoom(_ updates: () -> Void) { if reduceMotion { updates() } else { withAnimation(.easeInOut(duration: 0.2), updates) } }
    private var goToHintText: String { ArcaStrings.format("pages.goto_hint", language: state.appLanguage, pageCount) }
    private func pageAccessibilityLabel(_ index: Int) -> String { "\(text(isSlides ? "pages.slides_title" : "pages.title")), \(index + 1) / \(pageCount)" }
    private func noticeText(truncated: Bool) -> String {
        truncated ? (isRussian ? "Страница показана не полностью." : "Page content was truncated.") : (isRussian ? "Вёрстка приблизительная." : "Layout is approximate.")
    }
    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }
    private var isRussian: Bool { state.appLanguage == .russian || (state.appLanguage == .system && (Locale.preferredLanguages.first?.hasPrefix("ru") ?? false)) }
}
