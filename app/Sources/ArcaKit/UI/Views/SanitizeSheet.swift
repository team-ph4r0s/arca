// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
import UniformTypeIdentifiers

/// Modal presenting the verified sterile document copy with safe sharing and export.
public struct SanitizeSheet: View {
    public let sanitized: SanitizedDocument
    @EnvironmentObject private var state: AppState
    @Environment(\.dismiss) private var dismiss

    @State private var exportURL: URL?
    @State private var exportFailed = false
    @State private var isExporterPresented = false
    @State private var savedFilename: String?
    @State private var didCopyHash = false
    @State private var copyResetTask: Task<Void, Never>?

    private nonisolated static let tempDirPrefix = "arca-sanitized-"

    public init(sanitized: SanitizedDocument) {
        self.sanitized = sanitized
    }

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                header
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(spacing: 16) {
                        summaryHeader
                        if state.sanitizedWithoutEncryption { unencryptedWarningBanner }
                        if !sanitized.info.verification.sha256.isEmpty { verificationHashCard }
                        if !sanitized.info.actions.isEmpty { actionsCard }
                        if let savedFilename {
                            statusNote(ArcaStrings.format("sanitize.saved", language: state.appLanguage, savedFilename), color: state.theme.safeColor)
                        } else if exportFailed {
                            statusNote(label("Не удалось подготовить файл для отправки.", "Could not prepare the file for sharing."), color: state.theme.dangerColor)
                        }
                    }
                    .padding(20)
                }
                footerActions
            }
        }
        .onAppear { Self.purgeStaleTempDirectories() }
        .task {
            let doc = sanitized
            let url = await Task.detached(priority: .userInitiated) { Self.writeTempFile(for: doc) }.value
            exportURL = url; exportFailed = (url == nil)
        }
        .fileExporter(isPresented: $isExporterPresented, document: SterileCopyDocument(data: sanitized.bytes), contentType: .data, defaultFilename: Self.safeFilename(for: sanitized.info.format)) { result in
            if case .success(let url) = result { savedFilename = url.lastPathComponent; ArcaHaptics.selection() }
            else if case .failure = result { exportFailed = true }
        }
        .onDisappear { copyResetTask?.cancel(); copyResetTask = nil }
    }

    private var header: some View {
        HStack {
            Text(text("sanitize.title")).font(.headline.weight(.semibold)).foregroundColor(state.theme.textPrimary).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 8)
            Button { state.sanitizedDocument = nil; dismiss() } label: {
                ArcaGlyph(.close, size: 18, color: state.theme.textSecondary)
                    .frame(minWidth: 44, minHeight: 44).background(state.theme.surfaceSecondary).clipShape(Circle()).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.close"))
        }
        .padding(.horizontal, 20).padding(.vertical, 12).background(state.theme.surface)
        .overlay(alignment: .bottom) { Rectangle().fill(state.theme.outline).frame(height: 1) }
    }

    private var summaryHeader: some View {
        VStack(spacing: 10) {
            ArcaGlyph(.sanitize, size: 40, color: verdictColor).accessibilityHidden(true)
            Text(label("Стерильная копия создана", "Sterile copy created"))
                .font(ArcaTheme.display(22)).foregroundColor(state.theme.textPrimary).multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
            Text(label("Копия пересобрана заново и повторно проверена. Макросы, внешние связи и метаданные удалены.", "The copy was rebuilt and checked again. Macros, external links and metadata were removed."))
                .font(.subheadline).foregroundColor(state.theme.textSecondary).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                Text(verdictLabel).font(.caption.weight(.semibold)).foregroundColor(verdictColor)
                Text("·").font(.caption).foregroundColor(state.theme.textSecondary).accessibilityHidden(true)
                Text(fileMetaText).font(.caption.monospacedDigit()).foregroundColor(state.theme.textSecondary)
            }
            .padding(.horizontal, 12).padding(.vertical, 6).background(state.theme.surface).clipShape(Capsule())
            .overlay(Capsule().strokeBorder(state.theme.outline, lineWidth: 1))
            .accessibilityElement(children: .combine)
        }
        .frame(maxWidth: .infinity).padding(.vertical, 8)
    }

    private var unencryptedWarningBanner: some View {
        HStack(alignment: .top, spacing: 10) {
            ArcaGlyph(.warning, size: 18, color: state.theme.warnColor).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(label("Копия без шифрования", "Unencrypted copy")).font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                Text(label("Эта копия открывается без пароля: её сможет прочитать любой, к кому она попадёт. Храните файл там, куда есть доступ только у вас.", "This copy opens without a password: anyone who gets it can read it. Store it somewhere only you can access."))
                    .font(.footnote).foregroundColor(state.theme.textPrimary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(state.theme.warnColor.opacity(0.10)).clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.warnColor.opacity(0.45), lineWidth: 1))
        .accessibilityElement(children: .combine)
    }

    private var verificationHashCard: some View {
        let hash = sanitized.info.verification.sha256
        let copyTitle = text(didCopyHash ? "common.copied" : "common.copy")
        let tint = didCopyHash ? state.theme.safeColor : state.theme.accent
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text("SHA-256").font(.footnote.weight(.semibold)).foregroundColor(state.theme.textSecondary)
                Spacer(minLength: 8)
                Button {
                    SafeClipboard.copy(hash); ArcaHaptics.selection(); didCopyHash = true
                    copyResetTask?.cancel()
                    copyResetTask = Task { @MainActor in
                        try? await Task.sleep(nanoseconds: 1_500_000_000)
                        guard !Task.isCancelled else { return }
                        didCopyHash = false
                    }
                } label: {
                    HStack(spacing: 6) {
                        ArcaGlyph(didCopyHash ? .check : .copy, size: 14, color: tint).accessibilityHidden(true)
                        Text(copyTitle).font(.footnote.weight(.semibold)).foregroundColor(tint)
                    }
                    .padding(.horizontal, 10).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(didCopyHash ? copyTitle : label("Копировать SHA-256", "Copy SHA-256 hash"))
            }
            Text(hash).font(.system(size: 12, weight: .regular, design: .monospaced)).foregroundColor(state.theme.textPrimary)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 14).padding(.vertical, 10).frame(maxWidth: .infinity, alignment: .leading)
        .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private var actionsCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(label("Выполненные действия", "Actions performed"))
                .font(.footnote.weight(.semibold)).foregroundColor(state.theme.textSecondary).accessibilityAddTraits(.isHeader)
            ForEach(Array(sanitized.info.actions.enumerated()), id: \.offset) { index, action in
                HStack(alignment: .top, spacing: 10) {
                    ArcaGlyph(.check, size: 14, color: state.theme.safeColor).padding(.top, 2).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(actionTitle(action.kind)).font(.subheadline.weight(.medium)).foregroundColor(state.theme.textPrimary)
                        if !action.target.isEmpty {
                            Text(action.target).font(.system(size: 11, weight: .regular, design: .monospaced)).foregroundColor(state.theme.textSecondary).lineLimit(2)
                        }
                    }
                }
                .padding(.vertical, 4).frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
                if index < sanitized.info.actions.count - 1 { Divider().background(state.theme.outline) }
            }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private func statusNote(_ message: String, color: Color) -> some View {
        Text(message).font(.footnote.weight(.medium)).foregroundColor(color).multilineTextAlignment(.center).frame(maxWidth: .infinity)
    }

    private var footerActions: some View {
        VStack(spacing: 10) {
            if let exportURL {
                ShareLink(item: exportURL) {
                    HStack(spacing: 8) {
                        ArcaGlyph(.share, size: 18, color: state.theme.onAccent).accessibilityHidden(true)
                        Text(text("common.share")).font(.body.weight(.semibold)).foregroundColor(state.theme.onAccent)
                    }
                    .frame(maxWidth: .infinity, minHeight: 48).background(state.theme.accent).clipShape(RoundedRectangle(cornerRadius: 12))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(text("common.share"))
            }
            Button { isExporterPresented = true; ArcaHaptics.selection() } label: {
                Text(text("common.save")).font(.body.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                    .frame(maxWidth: .infinity, minHeight: 48).background(state.theme.surfaceSecondary).clipShape(RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.save"))
        }
        .padding(.horizontal, 20).padding(.vertical, 14).background(state.theme.surface)
        .overlay(alignment: .top) { Rectangle().fill(state.theme.outline).frame(height: 1) }
    }

    private var verdictColor: Color {
        switch sanitized.info.verification.verdict {
        case .clean: return state.theme.safeColor
        case .hiddenTrackers: return state.theme.warnColor
        case .activeNeutralized, .rejected: return state.theme.dangerColor
        case .unverified: return state.theme.unknownColor
        }
    }

    private var verdictLabel: String {
        switch sanitized.info.verification.verdict {
        case .clean: return text("verdict.clean")
        case .hiddenTrackers: return text("verdict.trackers")
        case .activeNeutralized: return text("verdict.active")
        case .rejected: return text("verdict.rejected")
        case .unverified: return text("verdict.unverified")
        }
    }

    private var fileMetaText: String {
        "\(Self.safeExtension(from: sanitized.info.format).uppercased()) · \(ByteCountFormatter.string(fromByteCount: max(0, sanitized.info.size), countStyle: .file))"
    }

    private func actionTitle(_ kind: String) -> String {
        let map: [String: (String, String)] = [
            "RemovedPart": ("Удалён компонент пакета", "Package part removed"),
            "RemovedExternalReference": ("Удалена внешняя ссылка", "External reference removed"),
            "RemovedRelationship": ("Удалена внутренняя связь", "Internal relationship removed"),
            "NeutralizedField": ("Поле заменено текстом", "Field replaced with static text"),
            "RemovedFormula": ("Удалена формула", "Formula removed"),
            "RemovedElement": ("Удалён элемент", "Element removed"),
            "AcceptedRevisions": ("Приняты исправления", "Tracked changes accepted"),
            "RemovedComments": ("Удалены примечания", "Comments removed"),
            "StrippedMetadata": ("Удалены метаданные", "Metadata removed"),
            "ConvertedContentType": ("Тип файла изменён на безопасный", "Content type converted")
        ]
        guard let pair = map[kind] else { return kind }
        return label(pair.0, pair.1)
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }
    private func label(_ ru: String, _ en: String) -> String { isRussian ? ru : en }

    private var isRussian: Bool {
        switch state.appLanguage { case .russian: return true; case .english: return false; case .system: return Locale.current.language.languageCode?.identifier == "ru" }
    }
    private nonisolated static func safeExtension(from format: String) -> String {
        let cleaned = format.lowercased().filter { $0.isASCII && ($0.isLetter || $0.isNumber) }
        return (!cleaned.isEmpty && cleaned.count <= 12 && cleaned != "encryptedooxml") ? cleaned : "bin"
    }
    private nonisolated static func safeFilename(for format: String) -> String { "sanitized_copy.\(safeExtension(from: format))" }
    private nonisolated static func writeTempFile(for doc: SanitizedDocument) -> URL? {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(tempDirPrefix + UUID().uuidString, isDirectory: true)
        var fileURL = tempDir.appendingPathComponent(safeFilename(for: doc.info.format))
        do {
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            try doc.bytes.write(to: fileURL, options: .atomic)
            var excluded = URLResourceValues(); excluded.isExcludedFromBackup = true
            try? fileURL.setResourceValues(excluded)
            #if canImport(UIKit)
            try? fm.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: fileURL.path)
            #endif
            return fileURL
        } catch { try? fm.removeItem(at: tempDir); return nil }
    }
    private static func purgeStaleTempDirectories() {
        let fm = FileManager.default, cutoff = Date().addingTimeInterval(-600)
        guard let entries = try? fm.contentsOfDirectory(at: fm.temporaryDirectory, includingPropertiesForKeys: [.creationDateKey], options: [.skipsHiddenFiles]) else { return }
        for entry in entries where entry.lastPathComponent.hasPrefix(tempDirPrefix) {
            let created = (try? entry.resourceValues(forKeys: [.creationDateKey]))?.creationDate
            if created == nil || (created ?? .distantPast) < cutoff { try? fm.removeItem(at: entry) }
        }
    }
}

private struct SterileCopyDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.data] }
    let data: Data
    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { self.data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}
