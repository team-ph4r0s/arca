// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
import Combine

/// User-selectable theme mode controlling whether light/dark follows the system appearance.
public enum ThemeMode: String, CaseIterable, Identifiable, Sendable {
    case system
    case light
    case dark

    public var id: String { rawValue }
}

/// User-selectable interface language.
public enum AppLanguage: String, CaseIterable, Identifiable, Sendable {
    case system
    case russian
    case english

    public var id: String { rawValue }
}

/// High-level navigation state of the application.
public enum AppScreen: Sendable, Equatable {
    case idle
    case scanning(fileName: String)
    case report(report: Report, diagnostics: RunDiagnostics)
    case viewer(report: Report, meta: PreviewMeta, diagnostics: RunDiagnostics)
    case pages(report: Report, diagnostics: RunDiagnostics)
    case settings
    case diagnostics
    case licenses
    case about
}

/// Central state manager driving the entire user interface.
@MainActor
public final class AppState: ObservableObject {
    @Published public var currentScreen: AppScreen = .idle
    /// Whether the app follows the system appearance or locks light/dark mode.
    @Published public var themeMode: ThemeMode {
        didSet { UserDefaults.standard.set(themeMode.rawValue, forKey: Self.themeModeKey) }
    }
    /// Selected light palette (`.light` or `.paper`).
    @Published public var lightPalette: ArcaTheme {
        didSet {
            if lightPalette.isDark {
                lightPalette = .light
                return
            }
            UserDefaults.standard.set(lightPalette.rawValue, forKey: Self.lightPaletteKey)
            UserDefaults.standard.set(theme.rawValue, forKey: Self.themeKey)
        }
    }
    /// Selected dark palette (`.dark` or `.oled`).
    @Published public var darkPalette: ArcaTheme {
        didSet {
            if !darkPalette.isDark {
                darkPalette = .dark
                return
            }
            UserDefaults.standard.set(darkPalette.rawValue, forKey: Self.darkPaletteKey)
            UserDefaults.standard.set(theme.rawValue, forKey: Self.themeKey)
        }
    }
    /// Latest system color scheme reported by the root view environment.
    @Published private var systemColorScheme: ColorScheme = .light
    /// The effective palette resolved from `themeMode`, `systemColorScheme`, and selected light/dark palettes.
    public var theme: ArcaTheme {
        get {
            Self.resolveTheme(
                mode: themeMode,
                systemScheme: systemColorScheme,
                lightPalette: lightPalette,
                darkPalette: darkPalette
            )
        }
        set {
            if newValue.isDark {
                darkPalette = newValue
                themeMode = .dark
            } else {
                lightPalette = newValue
                themeMode = .light
            }
            UserDefaults.standard.set(newValue.rawValue, forKey: Self.themeKey)
        }
    }
    /// Color scheme override for the root view (`nil` tracks the system appearance).
    public var preferredColorScheme: ColorScheme? {
        switch themeMode {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
    /// Preferred interface language.
    @Published public var appLanguage: AppLanguage {
        didSet { UserDefaults.standard.set(appLanguage.rawValue, forKey: Self.languageKey) }
    }
    /// Reader text scale multiplier, clamped to `0.6...3.0`.
    @Published public var textScale: Double {
        didSet {
            let clamped = Self.clampTextScale(textScale)
            if clamped != textScale {
                textScale = clamped
                return
            }
            UserDefaults.standard.set(clamped, forKey: Self.textScaleKey)
        }
    }
    /// Whether embedded pictures load automatically in the viewer.
    @Published public var autoImages: Bool {
        didSet { UserDefaults.standard.set(autoImages, forKey: Self.autoImagesKey) }
    }
    /// Whether hidden document content is requested during preview generation.
    @Published public var revealHidden: Bool {
        didSet { UserDefaults.standard.set(revealHidden, forKey: Self.revealHiddenKey) }
    }
    /// Whether the app hides content from the app switcher snapshot when inactive.
    @Published public var screenProtection: Bool {
        didSet { UserDefaults.standard.set(screenProtection, forKey: Self.screenProtectionKey) }
    }
    /// Local Patron Passport counter flag (on by default; switching off wipes counters immediately).
    @Published public var statsEnabled: Bool {
        didSet {
            UserDefaults.standard.set(statsEnabled, forKey: PatronStore.enabledKey)
            let enabled = statsEnabled
            let store = patronStore
            Task { await store.setEnabled(enabled) }
        }
    }
    @Published public var isPasswordPromptVisible: Bool = false
    /// The last password tried did not open the document (the prompt says so).
    @Published public private(set) var passwordWasWrong: Bool = false
    @Published public var passwordInput: String = ""
    @Published public var isSanitizeInProgress: Bool = false
    @Published public var sanitizedDocument: SanitizedDocument?
    /// The engine asked for the user's consent to a copy without encryption (see `sanitizeCurrentDocument`).
    @Published public var isDecryptedCopyConsentVisible: Bool = false
    /// The sterile copy on screen was made from a decrypted document and is not encrypted.
    @Published public private(set) var sanitizedWithoutEncryption: Bool = false
    @Published public var inspectedMacro: MacroModule?
    @Published public var inspectedImage: DecodedImage?
    @Published public var activeError: ArcaError?
    /// What the sandbox spent on the most recent run (scan, preview or page render): the figures
    /// the viewer's metrics bar shows. Always set on the main actor, after the engine answered.
    @Published public private(set) var lastRun: SandboxRun?

    public let engine: ArcaEngine
    public let patronStore: PatronStore

    /// One sandbox run and its resource use.
    public struct SandboxRun: Sendable, Equatable {
        public enum Kind: String, Sendable { case scan, preview, render }
        public let kind: Kind
        public let diagnostics: RunDiagnostics
    }

    private var activeDocument: DocumentSession?
    private var previewSession: PreviewSession?
    private var pictureCache: [Int: CGImage] = [:]
    private var pictureOrder: [Int] = []
    private var pictureBytes: Int = 0
    private var activeDocumentName: String = ""
    private var didPreload: Bool = false

    private var sessionEpoch: UInt64 = 0
    private var activeTask: Task<Void, Never>?
    private var sanitizeTask: Task<Void, Never>?
    private var imageTask: Task<Void, Never>?

    private static let maxPictureBytes: Int = 48 << 20
    private static let textScaleRange: ClosedRange<Double> = 0.6...3.0

    private static let themeKey = "arca.theme"
    private static let themeModeKey = "arca.themeMode"
    private static let lightPaletteKey = "arca.lightPalette"
    private static let darkPaletteKey = "arca.darkPalette"
    private static let languageKey = "arca.language"
    private static let textScaleKey = "arca.textScale"
    private static let autoImagesKey = "arca.autoImages"
    private static let revealHiddenKey = "arca.revealHidden"
    private static let screenProtectionKey = "arca.screenProtection"

    public init(engine: ArcaEngine = .shared, patronStore: PatronStore = PatronStore()) {
        self.engine = engine
        self.patronStore = patronStore
        let defaults = UserDefaults.standard
        let legacyTheme = defaults.string(forKey: Self.themeKey).flatMap(ArcaTheme.init(rawValue:))
        let storedMode = defaults.string(forKey: Self.themeModeKey).flatMap(ThemeMode.init(rawValue:))
        let storedLight = defaults.string(forKey: Self.lightPaletteKey).flatMap(ArcaTheme.init(rawValue:))
        let storedDark = defaults.string(forKey: Self.darkPaletteKey).flatMap(ArcaTheme.init(rawValue:))
        let resolvedLight = storedLight.flatMap { $0.isDark ? nil : $0 }
            ?? legacyTheme.flatMap { $0.isDark ? nil : $0 }
            ?? .light
        let resolvedDark = storedDark.flatMap { $0.isDark ? $0 : nil }
            ?? legacyTheme.flatMap { $0.isDark ? $0 : nil }
            ?? .dark
        self.themeMode = storedMode ?? .system
        self.lightPalette = resolvedLight
        self.darkPalette = resolvedDark
        let storedLanguage = defaults.string(forKey: Self.languageKey).flatMap(AppLanguage.init(rawValue:))
        self.appLanguage = storedLanguage ?? .system
        let storedScale = defaults.object(forKey: Self.textScaleKey) as? Double ?? 1.0
        self.textScale = Self.clampTextScale(storedScale)
        self.autoImages = defaults.object(forKey: Self.autoImagesKey) as? Bool ?? false
        self.revealHidden = defaults.object(forKey: Self.revealHiddenKey) as? Bool ?? false
        self.screenProtection = defaults.object(forKey: Self.screenProtectionKey) as? Bool ?? true
        self.statsEnabled = defaults.object(forKey: PatronStore.enabledKey) as? Bool ?? true
    }

    /// Updates the cached system color scheme used when `themeMode` is `.system`.
    public func updateSystemColorScheme(_ scheme: ColorScheme) {
        guard systemColorScheme != scheme else { return }
        systemColorScheme = scheme
    }

    private static func resolveTheme(
        mode: ThemeMode,
        systemScheme: ColorScheme,
        lightPalette: ArcaTheme,
        darkPalette: ArcaTheme
    ) -> ArcaTheme {
        let safeLight = lightPalette.isDark ? ArcaTheme.light : lightPalette
        let safeDark = darkPalette.isDark ? darkPalette : ArcaTheme.dark
        switch mode {
        case .system:
            return systemScheme == .dark ? safeDark : safeLight
        case .light:
            return safeLight
        case .dark:
            return safeDark
        }
    }

    // MARK: - Startup

    /// Warms up the isolated sandbox parser once and syncs opt-in statistics preference.
    public func preloadIfNeeded() async {
        guard !didPreload else { return }
        didPreload = true
        await patronStore.setEnabled(statsEnabled)
        await engine.preloadGuest()
    }

    // MARK: - Document Intake

    /// Opens and scans a document from a file URL.
    public func openDocument(from url: URL) {
        let name = url.lastPathComponent
        let myEpoch = resetSession(fileName: name)

        activeTask = Task {
            do {
                let session = try await engine.openDocument(at: url)
                guard sessionEpoch == myEpoch, !Task.isCancelled else {
                    session.close()
                    return
                }
                self.activeDocument = session
                try await startScan(session: session, epoch: myEpoch)
            } catch is CancellationError {
                return
            } catch ArcaError.cancelled {
                return
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(.fault)
            }
        }
    }

    /// Opens and scans a document from in-memory Data without retaining the raw buffer on `AppState`.
    public func openDocument(data: Data, name: String) {
        let myEpoch = resetSession(fileName: name)

        activeTask = Task {
            do {
                let session = try await engine.openDocument(data: data)
                guard sessionEpoch == myEpoch, !Task.isCancelled else {
                    session.close()
                    return
                }
                self.activeDocument = session
                try await startScan(session: session, epoch: myEpoch)
            } catch is CancellationError {
                return
            } catch ArcaError.cancelled {
                return
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(.fault)
            }
        }
    }

    // MARK: - Scanning & Unlocking

    private func startScan(session: DocumentSession, password: String? = nil, epoch: UInt64) async throws {
        do {
            let result = try await engine.scan(document: session, password: password)
            guard sessionEpoch == epoch, !Task.isCancelled else { return }
            ArcaHaptics.shieldVerdict(result.report.verdict)

            // Update patron passport statistics (guarded internally by PatronStore opt-in state).
            await patronStore.recordDocumentOpened(
                trackers: Int(result.report.trackers),
                active: Int(result.report.active)
            )
            guard sessionEpoch == epoch, !Task.isCancelled else { return }

            lastRun = SandboxRun(kind: .scan, diagnostics: result.diagnostics)
            passwordWasWrong = false
            currentScreen = .report(report: result.report, diagnostics: result.diagnostics)
        } catch ArcaError.encrypted {
            guard sessionEpoch == epoch, !Task.isCancelled else { return }
            passwordWasWrong = false
            isPasswordPromptVisible = true
        } catch ArcaError.wrongPassword {
            guard sessionEpoch == epoch, !Task.isCancelled else { return }
            passwordWasWrong = true
            isPasswordPromptVisible = true
        }
    }

    /// Submits a password for an encrypted document.
    public func submitPassword() {
        guard let session = activeDocument, !passwordInput.isEmpty else { return }
        let pw = passwordInput
        passwordInput = ""
        isPasswordPromptVisible = false

        cancelAllTasks()
        sessionEpoch &+= 1
        let myEpoch = sessionEpoch
        currentScreen = .scanning(fileName: activeDocumentName)

        activeTask = Task {
            do {
                try await startScan(session: session, password: pw, epoch: myEpoch)
            } catch is CancellationError {
                return
            } catch ArcaError.cancelled {
                return
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(.fault)
            }
        }
    }

    // MARK: - Viewer Navigation

    /// Loads preview items for the document currently owned by the app state.
    public func previewItems(section: UInt32, from: UInt64, count: UInt32) async throws -> [PreviewItem] {
        // Slices come from the one preview run made when the viewer was opened.
        if let preview = previewSession {
            return try await preview.loadItems(section: section, from: from, count: count)
        }
        guard let session = activeDocument else { throw ArcaError.badHandle }
        return try await engine.previewItems(document: session, section: section, from: from, count: count)
    }

    /// Renders one page (0-based) of the active document into a vector drawing.
    ///
    /// The metrics of the render run are published on the main actor once the engine answered.
    public func renderPage(_ pageNumber: Int) async throws -> PageDrawing {
        guard let session = activeDocument else { throw ArcaError.badHandle }
        let myEpoch = sessionEpoch
        let result = try await engine.renderPageWithDiagnostics(
            document: session, pageNumber: UInt32(max(0, pageNumber)))
        if sessionEpoch == myEpoch, !Task.isCancelled {
            lastRun = SandboxRun(kind: .render, diagnostics: result.diagnostics)
        }
        return try PageDrawing.parse(result.json)
    }

    /// A picture of the active document decoded in the sandbox, or `nil` if it cannot be shown.
    public func picture(id: Int) async -> CGImage? {
        guard id >= 0, id < Int(Int32.max) else { return nil }
        if let cached = pictureCache[id] {
            touchPicture(id)
            return cached
        }
        guard let session = activeDocument else { return nil }
        let myEpoch = sessionEpoch
        guard let decoded = try? await engine.decodeImage(document: session, imageId: id),
            sessionEpoch == myEpoch,
            !Task.isCancelled,
            let image = Self.makeCGImage(from: decoded)
        else { return nil }
        if storePicture(image, for: id) {
            objectWillChange.send()
        }
        return image
    }

    /// The pictures decoded so far (the page canvas redraws when this grows).
    public var decodedPictures: [Int: CGImage] { pictureCache }

    /// Releases cached decoded pictures in response to system memory pressure.
    public func trimMemory() {
        guard !pictureCache.isEmpty || !pictureOrder.isEmpty || pictureBytes != 0 else { return }
        clearPictureCache()
        objectWillChange.send()
    }

    nonisolated static func makeCGImage(from img: DecodedImage) -> CGImage? {
        let width = img.facts.width
        let height = img.facts.height
        guard width > 0, height > 0, img.rgbaPixels.count == width * height * 4,
            let provider = CGDataProvider(data: img.rgbaPixels as CFData)
        else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
            bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    /// Transitions to the safe read-only preview viewer.
    public func proceedToViewer(report: Report, diagnostics: RunDiagnostics) {
        guard let session = activeDocument else { return }
        activeTask?.cancel()
        let myEpoch = sessionEpoch
        let includeHidden = revealHidden
        activeTask = Task {
            do {
                let preview = try await engine.openPreview(
                    document: session,
                    revealHidden: includeHidden,
                    password: nil
                )
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                previewSession = preview
                lastRun = SandboxRun(kind: .preview, diagnostics: preview.diagnostics)
                let meta = preview.meta
                currentScreen = .viewer(report: report, meta: meta, diagnostics: diagnostics)
                ArcaHaptics.selection()
            } catch is CancellationError {
                return
            } catch ArcaError.cancelled {
                return
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(.fault)
            }
        }
    }

    /// Opens the vector page renderer while keeping the active text preview session alive.
    public func openPages(report: Report, diagnostics: RunDiagnostics) {
        currentScreen = .pages(report: report, diagnostics: diagnostics)
        ArcaHaptics.selection()
    }

    /// Returns from the page renderer to the text viewer without recreating the preview session.
    public func backToViewer(report: Report, diagnostics: RunDiagnostics) {
        if let preview = previewSession {
            currentScreen = .viewer(report: report, meta: preview.meta, diagnostics: diagnostics)
            ArcaHaptics.selection()
        } else {
            proceedToViewer(report: report, diagnostics: diagnostics)
        }
    }

    // MARK: - One-Tap Sanitize

    /// Triggers one-tap sterilization of the currently active document.
    ///
    /// A document that was opened with a password (or the one Excel applies by itself) gets a
    /// copy without that encryption: the engine refuses it until the user agreed, so the first
    /// refusal shows the question (`isDecryptedCopyConsentVisible`) and the answer calls this
    /// again with `allowDecryptedCopy: true`.
    public func sanitizeCurrentDocument(allowDecryptedCopy: Bool = false) {
        guard let session = activeDocument else { return }
        sanitizeTask?.cancel()
        let myEpoch = sessionEpoch
        isSanitizeInProgress = true
        let flags = allowDecryptedCopy ? ArcaFlag.sanitizeAll | ArcaFlag.allowDecryptedCopy : ArcaFlag.sanitizeAll

        sanitizeTask = Task {
            do {
                let cleanDoc = try await engine.sanitize(document: session, flags: flags)
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                self.sanitizedWithoutEncryption = allowDecryptedCopy
                self.sanitizedDocument = cleanDoc
                self.isSanitizeInProgress = false
                ArcaHaptics.sanitizeSuccess()
            } catch is CancellationError {
                if sessionEpoch == myEpoch { self.isSanitizeInProgress = false }
            } catch ArcaError.cancelled {
                if sessionEpoch == myEpoch { self.isSanitizeInProgress = false }
            } catch ArcaError.decryptedCopyRefused {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                self.isSanitizeInProgress = false
                self.isDecryptedCopyConsentVisible = true
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                self.isSanitizeInProgress = false
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                self.isSanitizeInProgress = false
                handleError(.fault)
            }
        }
    }

    // MARK: - Image Inspection

    /// Fetches and opens an embedded sandboxed image raster in full screen.
    public func inspectImage(imageId: Int) {
        guard imageId >= 0, imageId < Int(Int32.max), let session = activeDocument else { return }
        imageTask?.cancel()
        let myEpoch = sessionEpoch
        imageTask = Task {
            do {
                let decoded = try await engine.decodeImage(document: session, imageId: imageId)
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                self.inspectedImage = decoded
                ArcaHaptics.selection()
            } catch is CancellationError {
                return
            } catch ArcaError.cancelled {
                return
            } catch let err as ArcaError {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(err)
            } catch {
                guard sessionEpoch == myEpoch, !Task.isCancelled else { return }
                handleError(.fault)
            }
        }
    }

    // MARK: - Close / Reset

    /// Closes the current document, wipes session memory, and returns to the home screen.
    public func closeDocument() {
        cancelAllTasks()
        sessionEpoch &+= 1
        clearActiveState()
        currentScreen = .idle
        ArcaHaptics.selection()
    }

    // MARK: - Private Helpers

    private func resetSession(fileName: String) -> UInt64 {
        cancelAllTasks()
        sessionEpoch &+= 1
        clearActiveState()
        activeDocumentName = fileName
        currentScreen = .scanning(fileName: fileName)
        return sessionEpoch
    }

    private func clearActiveState() {
        previewSession = nil
        clearPictureCache()
        lastRun = nil
        activeDocument?.close()
        activeDocument = nil
        activeDocumentName = ""
        sanitizedDocument = nil
        inspectedImage = nil
        inspectedMacro = nil
        isSanitizeInProgress = false
        isDecryptedCopyConsentVisible = false
        sanitizedWithoutEncryption = false
        isPasswordPromptVisible = false
        passwordInput = ""
        passwordWasWrong = false
        activeError = nil
    }

    private func cancelAllTasks() {
        activeTask?.cancel()
        activeTask = nil
        sanitizeTask?.cancel()
        sanitizeTask = nil
        imageTask?.cancel()
        imageTask = nil
    }

    private func clearPictureCache() {
        pictureCache.removeAll()
        pictureOrder.removeAll()
        pictureBytes = 0
    }

    private func touchPicture(_ id: Int) {
        if let idx = pictureOrder.firstIndex(of: id) {
            pictureOrder.remove(at: idx)
        }
        pictureOrder.append(id)
    }

    @discardableResult
    private func storePicture(_ image: CGImage, for id: Int) -> Bool {
        let cost = Self.pictureByteCount(image)
        if let previous = pictureCache.removeValue(forKey: id) {
            pictureBytes = max(0, pictureBytes - Self.pictureByteCount(previous))
            if let idx = pictureOrder.firstIndex(of: id) {
                pictureOrder.remove(at: idx)
            }
        }
        guard cost <= Self.maxPictureBytes else {
            return false
        }
        while !pictureOrder.isEmpty && pictureBytes > Self.maxPictureBytes - cost {
            let oldestId = pictureOrder.removeFirst()
            if let evicted = pictureCache.removeValue(forKey: oldestId) {
                pictureBytes = max(0, pictureBytes - Self.pictureByteCount(evicted))
            }
        }
        pictureCache[id] = image
        pictureOrder.append(id)
        pictureBytes += cost
        return true
    }

    private static func pictureByteCount(_ image: CGImage) -> Int {
        let (bytes, overflow) = image.bytesPerRow.multipliedReportingOverflow(by: image.height)
        return overflow ? Int.max : max(0, bytes)
    }

    private static func clampTextScale(_ value: Double) -> Double {
        guard value.isFinite else { return 1.0 }
        return min(max(value, textScaleRange.lowerBound), textScaleRange.upperBound)
    }

    private func handleError(_ error: ArcaError) {
        self.activeError = error
        if case .scanning = currentScreen {
            currentScreen = .idle
        }
    }
}
