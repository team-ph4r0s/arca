// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
import UniformTypeIdentifiers

/// Initial intake screen: document-first, calm surface for opening or dropping a file.
public struct DropZoneView: View {
    @EnvironmentObject private var state: AppState
    @State private var isImporterPresented = false
    @State private var isTargeted = false
    @State private var passport: PassportInfo?

    private static let dropDirPrefix = "arca-drop-"
    private static let maxCardWidth: CGFloat = 520

    public init() {}

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                topBar
                GeometryReader { geo in
                    ScrollView(.vertical, showsIndicators: false) {
                        VStack(spacing: 20) {
                            Spacer(minLength: 16)
                            dropSurface
                            privacyNote
                            if state.statsEnabled, let info = passport { compactStats(info) }
                            Spacer(minLength: 16)
                        }
                        .frame(maxWidth: Self.maxCardWidth)
                        .frame(minHeight: geo.size.height)
                        .padding(.horizontal, 24)
                        .frame(maxWidth: .infinity)
                    }
                }
            }
        }
        .fileImporter(
            isPresented: $isImporterPresented,
            allowedContentTypes: [.item, .content, .data],
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let url = urls.first {
                state.openDocument(from: url)
            } else if case .failure = result {
                state.activeError = .io
            }
        }
        .onAppear { Self.purgeStaleDropTempDirectories() }
        .task(id: "\(state.statsEnabled)-\(state.appLanguage.rawValue)") {
            await loadStatsIfEnabled()
        }
    }

    private var topBar: some View {
        HStack(spacing: 8) {
            Text(text("home.title"))
                .font(ArcaTheme.display(26))
                .foregroundColor(state.theme.textPrimary)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 16)
            topIconButton(.info, label: text("home.about")) { state.currentScreen = .about; ArcaHaptics.selection() }
            topIconButton(.settings, label: text("home.settings")) { state.currentScreen = .settings; ArcaHaptics.selection() }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
    }

    private func topIconButton(_ glyph: ArcaGlyphKind, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ArcaGlyph(glyph, size: 20, color: state.theme.textSecondary).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private var dropSurface: some View {
        VStack(spacing: 20) {
            ArcaGlyph(.document, size: 32, color: isTargeted ? state.theme.accent : state.theme.textSecondary)
                .accessibilityHidden(true)
            Text(text("home.subtitle"))
                .font(.subheadline).foregroundColor(state.theme.textSecondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            Button { isImporterPresented = true; ArcaHaptics.selection() } label: {
                Text(text("home.open_file"))
                    .font(.body.weight(.semibold)).foregroundColor(state.theme.onAccent)
                    .frame(maxWidth: 280, minHeight: 48).padding(.horizontal, 20)
                    .background(state.theme.accent).clipShape(RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("home.open_file"))
            .accessibilityHint(text("home.drop_hint"))
            Text(text("home.drop_hint"))
                .font(.footnote).foregroundColor(state.theme.textSecondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity).padding(.horizontal, 28).padding(.vertical, 44)
        .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(isTargeted ? state.theme.accent : state.theme.outline, lineWidth: isTargeted ? 1.5 : 1))
        .onDrop(of: [.item, .content, .data, .fileURL], isTargeted: $isTargeted, perform: handleDrop)
    }

    private var privacyNote: some View {
        HStack(spacing: 6) {
            ArcaGlyph(.lock, size: 12, color: state.theme.textSecondary).accessibilityHidden(true)
            Text(text("home.privacy_note"))
                .font(.footnote)
                .foregroundColor(state.theme.textSecondary)
                .multilineTextAlignment(.center)
        }
        .accessibilityElement(children: .combine)
    }

    private func compactStats(_ info: PassportInfo) -> some View {
        let ru = isRussian
        return HStack(spacing: 12) {
            statCell(ru ? "Открыто" : "Opened", info.documentsOpened)
            statCell(ru ? "Трекеры" : "Trackers", info.trackersBlocked)
            statCell(ru ? "Очищено" : "Neutralized", info.activeContentNeutralized)
        }
        .padding(.horizontal, 16).padding(.vertical, 12).frame(maxWidth: .infinity)
        .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private func statCell(_ label: String, _ value: Int64) -> some View {
        VStack(spacing: 2) {
            Text("\(value)").font(.subheadline.weight(.semibold).monospacedDigit()).foregroundColor(state.theme.textPrimary)
            Text(label).font(.caption).foregroundColor(state.theme.textSecondary).lineLimit(1)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }

    private func loadStatsIfEnabled() async {
        guard state.statsEnabled else { passport = nil; return }
        let record = await state.patronStore.loadRecord()
        guard !Task.isCancelled, state.statsEnabled else { passport = nil; return }
        passport = try? await state.engine.passport(record: record, isRussian: isRussian)
    }

    private func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        guard let provider = providers.first else { return false }
        let fileURLID = UTType.fileURL.identifier
        let typeID = provider.registeredTypeIdentifiers.first(where: { id in
            guard id != fileURLID, let ut = UTType(id) else { return false }
            return ut.conforms(to: .content) || ut.conforms(to: .data)
        }) ?? (provider.hasItemConformingToTypeIdentifier(UTType.data.identifier)
            ? UTType.data.identifier : (provider.registeredTypeIdentifiers.first ?? UTType.item.identifier))
        let appState = state
        provider.loadFileRepresentation(forTypeIdentifier: typeID) { url, _ in
            guard let sourceURL = url, let localURL = Self.copyDroppedFile(from: sourceURL) else {
                Task { @MainActor in appState.activeError = .io }
                return
            }
            Task { @MainActor in
                appState.openDocument(from: localURL)
                Self.scheduleCleanup(of: localURL.deletingLastPathComponent(), watching: appState)
            }
        }
        return true
    }

    private nonisolated static func copyDroppedFile(from sourceURL: URL) -> URL? {
        let fm = FileManager.default
        let vals = try? sourceURL.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
        guard vals?.isSymbolicLink != true, vals?.isRegularFile != false else { return nil }
        let rawName = sourceURL.lastPathComponent
        let fileName = (rawName.isEmpty || rawName == "." || rawName == "..") ? "document" : rawName
        let tempDir = fm.temporaryDirectory.appendingPathComponent(dropDirPrefix + UUID().uuidString, isDirectory: true)
        let destURL = tempDir.appendingPathComponent(fileName)
        do {
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            try fm.copyItem(at: sourceURL, to: destURL)
            var excluded = URLResourceValues(); excluded.isExcludedFromBackup = true
            var mutableDest = destURL; try? mutableDest.setResourceValues(excluded)
            return destURL
        } catch {
            try? fm.removeItem(at: tempDir)
            return nil
        }
    }

    @MainActor
    private static func scheduleCleanup(of tempDir: URL, watching state: AppState) {
        Task { @MainActor in
            for _ in 0..<180 {
                try? await Task.sleep(nanoseconds: 500_000_000)
                if state.isPasswordPromptVisible { break }
                if case .scanning = state.currentScreen { continue }
                break
            }
            try? FileManager.default.removeItem(at: tempDir)
        }
    }

    private static func purgeStaleDropTempDirectories() {
        let fm = FileManager.default
        let cutoff = Date().addingTimeInterval(-300)
        guard let entries = try? fm.contentsOfDirectory(
            at: fm.temporaryDirectory, includingPropertiesForKeys: [.creationDateKey], options: [.skipsHiddenFiles]
        ) else { return }
        for entry in entries where entry.lastPathComponent.hasPrefix(dropDirPrefix) {
            let created = (try? entry.resourceValues(forKeys: [.creationDateKey]))?.creationDate
            if created == nil || (created ?? .distantPast) < cutoff { try? fm.removeItem(at: entry) }
        }
    }
}
