// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation
import UniformTypeIdentifiers

enum ShareLimits {
    static let maxInputBytes: Int64 = 256 * 1024 * 1024, copyChunkSize = 64 * 1024, maxFileNameLength = 120
    static let appGroupID = "group.org.arca.viewer"
}
struct ShareFileSummary: Equatable, Sendable { let fileName: String; let byteCount: Int64; let typeLabel: String }
enum ShareImportError: Error, Equatable { case unsupportedWebLink, noSupportedAttachment, invalidFile, emptyFile, fileTooLarge, copyFailed }

enum ShareCopy {
    static var isRu: Bool { Locale.preferredLanguages.first?.hasPrefix("ru") ?? false }
    static var loading: String { isRu ? "Проверка файла" : "Checking file" }
    static var ready: String { isRu ? "Файл готов для Arca" : "Ready for Arca" }
    static var errorTitle: String { isRu ? "Не удалось открыть файл" : "Could not prepare file" }
    static var open: String { isRu ? "Открыть в Arca" : "Open in Arca" }
    static var done: String { isRu ? "Готово" : "Done" }
    static var cancel: String { isRu ? "Отмена" : "Cancel" }
    static var handoffReady: String { isRu ? "Нажмите «Открыть в Arca», чтобы проверить файл офлайн." : "Tap Open in Arca to inspect this file offline." }
    static var handoffManual: String { isRu ? "Сохраните файл в «Файлы» и выберите «Открыть в Arca» для изолированного просмотра." : "Save this file to Files and choose Open in Arca for isolated viewing." }
    static var openFailed: String { isRu ? "Система не открыла Arca автоматически. Откройте файл через «Файлы»." : "Arca could not be opened automatically. Open the file from Files instead." }

    static func message(_ error: ShareImportError) -> String {
        switch error {
        case .unsupportedWebLink: return isRu ? "Веб-ссылки не поддерживаются. Передайте локальный файл." : "Web links are not supported. Share a local file."
        case .noSupportedAttachment: return isRu ? "Поддерживаемый файл не найден." : "No supported file attachment was found."
        case .invalidFile: return isRu ? "Не удалось прочитать выбранный файл." : "The shared item is not a readable regular file."
        case .emptyFile: return isRu ? "Файл пуст." : "The shared file is empty."
        case .fileTooLarge: return isRu ? "Размер файла превышает лимит 256 МиБ." : "The file exceeds the 256 MiB limit."
        case .copyFailed: return isRu ? "Не удалось безопасно скопировать файл." : "Failed to copy the file safely."
        }
    }
}

enum ShareFileHelper {
    private static let concreteTypes: [UTType] = [.pdf, .image, .vCard, .calendarEvent, .rtf, .plainText, .movie, .audio, .archive]
    private static let genericTypes: [UTType] = [.data, .content, .item]

    static func selectTypeIdentifier(for provider: NSItemProvider) -> String? {
        if let match = concreteTypes.first(where: { provider.hasItemConformingToTypeIdentifier($0.identifier) }) { return match.identifier }
        let isWebURL = provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) && !provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier)
        return isWebURL ? nil : genericTypes.first(where: { provider.hasItemConformingToTypeIdentifier($0.identifier) })?.identifier
    }

    static func describeType(url: URL, typeID: String) -> String {
        let label = (UTType(filenameExtension: url.pathExtension) ?? UTType(typeID))?.localizedDescription
        return (label?.isEmpty == false ? label : nil) ?? (ShareCopy.isRu ? "Документ" : "Document")
    }

    static func sanitizeFileName(_ raw: String) -> String {
        let scalars = (raw as NSString).lastPathComponent.unicodeScalars.filter { $0.value >= 0x20 && $0 != "/" && $0 != "\\" && $0 != ":" }
        let clean = String(String.UnicodeScalarView(scalars)).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, clean != ".", clean != ".." else { return "document" }
        guard clean.count > ShareLimits.maxFileNameLength else { return clean }
        let ext = (clean as NSString).pathExtension
        if !ext.isEmpty && ext.count < 16 { return "\(clean.prefix(max(1, ShareLimits.maxFileNameLength - ext.count - 1))).\(ext)" }
        return String(clean.prefix(ShareLimits.maxFileNameLength))
    }

    static func makeHandoffURL(inboxID: String, fileName: String) -> URL? {
        var c = URLComponents(); c.scheme = "arca"; c.host = "open"
        c.queryItems = [URLQueryItem(name: "id", value: inboxID), URLQueryItem(name: "file", value: fileName)]
        return c.url
    }

    static func copyBounded(from src: URL, to dst: URL, maxBytes: Int64 = ShareLimits.maxInputBytes) throws -> Int64 {
        let fm = FileManager.default
        let attrs = try fm.attributesOfItem(atPath: src.path)
        guard (attrs[.type] as? FileAttributeType) == .typeRegular else { throw ShareImportError.invalidFile }
        if let size = attrs[.size] as? NSNumber, size.int64Value > maxBytes { throw ShareImportError.fileTooLarge }

        var dstAttrs: [FileAttributeKey: Any] = [.posixPermissions: 0o600]
        #if os(iOS)
        dstAttrs[.protectionKey] = FileProtectionType.complete
        #endif
        guard fm.createFile(atPath: dst.path, contents: nil, attributes: dstAttrs) else { throw ShareImportError.copyFailed }

        do {
            let reader = try FileHandle(forReadingFrom: src); defer { try? reader.close() }
            let writer = try FileHandle(forWritingTo: dst); defer { try? writer.close() }
            var total: Int64 = 0
            while true {
                #if canImport(ObjectiveC)
                let chunk = try autoreleasepool { try reader.read(upToCount: ShareLimits.copyChunkSize) }
                #else
                let chunk = try reader.read(upToCount: ShareLimits.copyChunkSize)
                #endif
                guard let data = chunk, !data.isEmpty else { break }
                guard total <= maxBytes - Int64(data.count) else { throw ShareImportError.fileTooLarge }
                try writer.write(contentsOf: data)
                total += Int64(data.count)
            }
            guard total > 0 else { throw ShareImportError.emptyFile }
            return total
        } catch {
            removeSafely(dst); throw error
        }
    }

    static func removeSafely(_ url: URL?) { if let url { try? FileManager.default.removeItem(at: url) } }
}

#if canImport(UIKit)
import SwiftUI
import UIKit

private enum SharePalette {
    static let bg = adaptive(0xF7F8F9, 0x111518), surface = adaptive(0xFFFFFF, 0x191F24)
    static let border = adaptive(0xDCE2E6, 0x2D3740), text = adaptive(0x11181C, 0xEDF2F4)
    static let muted = adaptive(0x4C5962, 0x9BA8B2), accent = adaptive(0x0B6B63, 0x4FD1C5)
    static let onAccent = adaptive(0xFFFFFF, 0x072624), danger = adaptive(0xB91C1C, 0xF87171)

    private static func adaptive(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(uiColor: UIColor { t in
            let h = t.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: CGFloat((h >> 16) & 0xff) / 255, green: CGFloat((h >> 8) & 0xff) / 255, blue: CGFloat(h & 0xff) / 255, alpha: 1)
        })
    }
}

private enum ShareScreenState: Equatable { case loading; case ready(ShareFileSummary, canOpenHost: Bool, note: String?); case error(String) }
@MainActor private final class ShareViewModel: ObservableObject { @Published var state: ShareScreenState = .loading }

private struct ShareSheetView: View {
    @ObservedObject var viewModel: ShareViewModel
    let onOpenHost: () -> Void; let onCancel: () -> Void; let onDone: () -> Void

    var body: some View {
        ZStack {
            SharePalette.bg.ignoresSafeArea()
            VStack(spacing: 16) {
                HStack {
                    Text("Arca").font(.headline).foregroundStyle(SharePalette.text).accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button(ShareCopy.cancel, action: onCancel).font(.body).foregroundStyle(SharePalette.accent).frame(minWidth: 44, minHeight: 44)
                }
                ScrollView { card }
                Spacer(minLength: 0)
                if case .ready(_, true, _) = viewModel.state {
                    button(ShareCopy.open, fill: SharePalette.accent, fg: SharePalette.onAccent, bordered: false, action: onOpenHost)
                }
                button(ShareCopy.done, fill: SharePalette.surface, fg: SharePalette.text, bordered: true, action: onDone)
            }.padding(20)
        }
    }

    private var card: some View {
        VStack(alignment: .leading, spacing: 12) {
            switch viewModel.state {
            case .loading: HStack(spacing: 12) { ProgressView().tint(SharePalette.accent); Text(ShareCopy.loading).foregroundStyle(SharePalette.text) }
            case .ready(let s, let canOpen, let note):
                Text(ShareCopy.ready).font(.title3.weight(.semibold)).foregroundStyle(SharePalette.text).accessibilityAddTraits(.isHeader)
                VStack(alignment: .leading, spacing: 4) {
                    Text(s.fileName).font(.body.weight(.medium)).foregroundStyle(SharePalette.text).lineLimit(3)
                    Text("\(s.typeLabel) · \(ByteCountFormatter.string(fromByteCount: s.byteCount, countStyle: .file))").font(.subheadline).foregroundStyle(SharePalette.muted)
                }.accessibilityElement(children: .combine)
                Text(note ?? (canOpen ? ShareCopy.handoffReady : ShareCopy.handoffManual)).font(.footnote).foregroundStyle(SharePalette.muted)
            case .error(let msg):
                Text(ShareCopy.errorTitle).font(.title3.weight(.semibold)).foregroundStyle(SharePalette.danger).accessibilityAddTraits(.isHeader)
                Text(msg).font(.body).foregroundStyle(SharePalette.text)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(16).background(SharePalette.surface)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(SharePalette.border, lineWidth: 1))
    }

    private func button(_ title: String, fill: Color, fg: Color, bordered: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.body.weight(bordered ? .medium : .semibold)).frame(maxWidth: .infinity, minHeight: 48)
                .background(fill).foregroundStyle(fg).clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(SharePalette.border, lineWidth: bordered ? 1 : 0))
        }
    }
}

final class ShareViewController: UIViewController {
    private let viewModel = ShareViewModel(), lock = NSLock()
    private var isCancelled = false, activeProgress: Progress?, stagingDir: URL?, handoffURL: URL?

    deinit { activeProgress?.cancel(); ShareFileHelper.removeSafely(stagingDir) }

    override func viewDidLoad() {
        super.viewDidLoad()
        let host = UIHostingController(rootView: ShareSheetView(
            viewModel: viewModel, onOpenHost: { [weak self] in self?.attemptHostOpen() },
            onCancel: { [weak self] in self?.finish(cancelled: true) }, onDone: { [weak self] in self?.finish(cancelled: false) }
        ))
        addChild(host); host.view.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.topAnchor.constraint(equalTo: view.topAnchor), host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor), host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor)
        ])
        host.didMove(toParent: self); loadSharedAttachment()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed { cancelAndCleanup(deleteFiles: true) }
    }

    private func loadSharedAttachment() {
        let providers = ((extensionContext?.inputItems as? [NSExtensionItem]) ?? []).flatMap { $0.attachments ?? [] }
        for provider in providers {
            guard let typeID = ShareFileHelper.selectTypeIdentifier(for: provider) else { continue }
            let progress = provider.loadFileRepresentation(forTypeIdentifier: typeID) { [weak self] url, err in
                self?.handleLoadedFile(url: url, typeID: typeID, error: err)
            }
            let cancelled: Bool = synced { activeProgress = progress; return isCancelled }
            if cancelled { progress.cancel() }
            return
        }
        let hasWeb = providers.contains { $0.hasItemConformingToTypeIdentifier(UTType.url.identifier) }
        viewModel.state = .error(ShareCopy.message(hasWeb ? .unsupportedWebLink : .noSupportedAttachment))
    }

    private func handleLoadedFile(url: URL?, typeID: String, error: Error?) {
        guard !synced({ isCancelled }) else { return }
        guard error == nil, let src = url else { return publishError(.invalidFile) }
        let fm = FileManager.default
        let safeName = ShareFileHelper.sanitizeFileName(src.lastPathComponent)
        let typeLabel = ShareFileHelper.describeType(url: src, typeID: typeID)
        let tempDir = fm.temporaryDirectory.appendingPathComponent("arca-share-\(UUID().uuidString)", isDirectory: true)
        let tempFile = tempDir.appendingPathComponent(safeName, isDirectory: false)
        defer { ShareFileHelper.removeSafely(tempDir) }
        do {
            try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
            let bytes = try ShareFileHelper.copyBounded(from: src, to: tempFile)
            guard !synced({ isCancelled }) else { return }
            let summary = ShareFileSummary(fileName: safeName, byteCount: bytes, typeLabel: typeLabel)
            var resolved: URL?
            if let group = fm.containerURL(forSecurityApplicationGroupIdentifier: ShareLimits.appGroupID) {
                let id = UUID().uuidString, inbox = group.appendingPathComponent("Inbox/\(id)", isDirectory: true)
                try fm.createDirectory(at: inbox, withIntermediateDirectories: true)
                try fm.moveItem(at: tempFile, to: inbox.appendingPathComponent(safeName, isDirectory: false))
                resolved = ShareFileHelper.makeHandoffURL(inboxID: id, fileName: safeName)
                let cancelledNow: Bool = synced { stagingDir = inbox; handoffURL = resolved; return isCancelled }
                if cancelledNow { return clearStaging(deleteFiles: true) }
            }
            DispatchQueue.main.async { [weak self] in guard let self, !self.synced({ self.isCancelled }) else { return }; self.viewModel.state = .ready(summary, canOpenHost: resolved != nil, note: nil) }
        } catch let e as ShareImportError { publishError(e) } catch { publishError(.copyFailed) }
    }

    private func attemptHostOpen() {
        guard let url = synced({ handoffURL }), let ctx = extensionContext else { return }
        ctx.open(url) { [weak self] opened in
            DispatchQueue.main.async {
                guard let self else { return }
                if opened { self.clearStaging(deleteFiles: false); self.extensionContext?.completeRequest(returningItems: nil) }
                else {
                    self.clearStaging(deleteFiles: true)
                    if case .ready(let s, _, _) = self.viewModel.state { self.viewModel.state = .ready(s, canOpenHost: false, note: ShareCopy.openFailed) }
                }
            }
        }
    }

    private func finish(cancelled: Bool) {
        cancelAndCleanup(deleteFiles: true)
        if cancelled { extensionContext?.cancelRequest(withError: NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError)) }
        else { extensionContext?.completeRequest(returningItems: nil) }
    }

    private func cancelAndCleanup(deleteFiles: Bool) {
        let p: Progress? = synced { isCancelled = true; let cur = activeProgress; activeProgress = nil; return cur }
        p?.cancel(); clearStaging(deleteFiles: deleteFiles)
    }

    private func clearStaging(deleteFiles: Bool) {
        let d: URL? = synced { let cur = stagingDir; stagingDir = nil; handoffURL = nil; return cur }
        if deleteFiles { ShareFileHelper.removeSafely(d) }
    }

    private func synced<T>(_ body: () -> T) -> T { lock.lock(); defer { lock.unlock() }; return body() }
    private func publishError(_ error: ShareImportError) {
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.synced({ self.isCancelled }) else { return }
            self.viewModel.state = .error(ShareCopy.message(error))
        }
    }
}
#endif
