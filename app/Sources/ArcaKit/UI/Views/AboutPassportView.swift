// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// "About & Support" screen complying with AGPLv3 section 7 attribution requirements.
/// Matches Android's calm `AboutScreen`: upstream creators first, explicit visible URLs checked
/// with `ExternalLink.inspect` before opening, optional local passport totals only when opted in,
/// and hairline navigation rows to Licenses and Diagnostics.
public struct AboutPassportView: View {
    @EnvironmentObject private var state: AppState
    @State private var about: AboutInfo?
    @State private var passport: PassportInfo?
    @State private var isLoaded = false
    @State private var pendingLink: PendingExternalLink?
    @State private var copiedValue: String?
    @State private var copyResetTask: Task<Void, Never>?

    private static let maxContentWidth: CGFloat = 600
    private static let minTouchTarget: CGFloat = 44
    private static let navRowMinHeight: CGFloat = 52

    public init() {}

    public var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider().overlay(state.theme.outline)
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 20) {
                    identityHeader
                    attributionContent
                    supportSection
                    if state.statsEnabled, let info = passport { passportCard(info) }
                    legalAndFingerprintSection
                    navigationCard
                }
                .frame(maxWidth: Self.maxContentWidth, alignment: .leading)
                .padding(20)
                .frame(maxWidth: .infinity)
            }
        }
        .background(state.theme.background.ignoresSafeArea())
        .task(id: "\(state.appLanguage.rawValue)-\(state.statsEnabled)") { await loadData() }
        .onDisappear { copyResetTask?.cancel(); copyResetTask = nil }
        .alert(
            text("link.title"),
            isPresented: Binding(get: { pendingLink != nil }, set: { if !$0 { pendingLink = nil } }),
            presenting: pendingLink
        ) { link in
            if let url = link.url, canOpenInBrowser(url, inspection: link.inspection) {
                Button(isRussian ? "Открыть в браузере" : "Open in browser") { openVerifiedURL(url) }
            }
            Button(text("link.copy")) { copyToClipboard(link.urlString) }
            Button(text("common.cancel"), role: .cancel) {}
        } message: { link in
            Text(alertMessage(for: link))
        }
    }

    // MARK: - Header & Identity

    private var headerBar: some View {
        HStack(spacing: 8) {
            Button { state.currentScreen = .idle; ArcaHaptics.selection() } label: {
                HStack(spacing: 6) {
                    ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent)
                    Text(text("common.back")).font(.body.weight(.medium)).foregroundColor(state.theme.accent)
                }
                .frame(minWidth: Self.minTouchTarget, minHeight: Self.minTouchTarget, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain).accessibilityLabel(text("common.back"))
            Spacer()
            Text(text("about.title")).font(.headline).foregroundColor(state.theme.textPrimary).lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            Spacer()
            Color.clear.frame(width: Self.minTouchTarget, height: Self.minTouchTarget)
        }
        .padding(.horizontal, 16).padding(.vertical, 6).background(state.theme.surface)
    }

    private var identityHeader: some View {
        let appTitle = (about?.appName).flatMap { $0.isEmpty ? nil : $0 } ?? text("app.name")
        return HStack(spacing: 16) {
            ZStack {
                roundedSurface(fill: state.theme.surfaceSecondary, radius: 14)
                ArcaGlyph(.shieldCheck, size: 24, color: state.theme.accent)
            }
            .frame(width: 48, height: 48).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(appTitle).font(ArcaTheme.display(22)).foregroundColor(state.theme.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                if let version = appVersion {
                    Text(isRussian ? "Версия \(version)" : "Version \(version)")
                        .font(.caption.monospacedDigit()).foregroundColor(state.theme.textSecondary)
                }
                Text(text("about.subtitle")).font(.footnote).foregroundColor(state.theme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: - Attribution (AGPLv3 §7, Upstream First)

    @ViewBuilder
    private var attributionContent: some View {
        if let info = about {
            let cards = info.screen.cards.filter(\.isUpstream) + info.screen.cards.filter { !$0.isUpstream }
            ForEach(Array(cards.enumerated()), id: \.offset) { _, card in attributionCard(card) }
            if let modified = info.screen.modified, !modified.isEmpty {
                cardContainer {
                    Text(modified).font(.footnote).foregroundColor(state.theme.textSecondary)
                        .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        } else if isLoaded {
            cardContainer {
                Text(isRussian ? "Сведения об авторах временно недоступны." : "Attribution details are currently unavailable.")
                    .font(.subheadline).foregroundColor(state.theme.textSecondary)
            }
        }
    }

    private func attributionCard(_ card: PatronCard) -> some View {
        let supportLinks = card.support.filter { !$0.url.isEmpty }
        return cardContainer {
            VStack(alignment: .leading, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    if !card.title.isEmpty {
                        Text(card.title).font(.subheadline.weight(.semibold))
                            .foregroundColor(card.isUpstream ? state.theme.accent : state.theme.textSecondary)
                            .accessibilityAddTraits(.isHeader)
                    }
                    if !card.project.isEmpty {
                        Text(card.project).font(.title3.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                    }
                }
                ForEach(Array(card.people.enumerated()), id: \.offset) { _, person in
                    if !person.name.isEmpty || !(person.url ?? "").isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            if !person.name.isEmpty { Text(person.name).font(.body).foregroundColor(state.theme.textPrimary) }
                            if let url = person.url, !url.isEmpty {
                                explicitURLRow(label: person.name.isEmpty ? url : person.name, urlString: url)
                            }
                        }
                    }
                }
                if !card.modifications.isEmpty {
                    Text(card.modifications).font(.footnote).foregroundColor(state.theme.textSecondary)
                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                if !supportLinks.isEmpty {
                    Divider().overlay(state.theme.outline)
                    if !card.supportLabel.isEmpty {
                        Text(card.supportLabel).font(.subheadline.weight(.semibold))
                            .foregroundColor(card.isUpstream ? state.theme.accent : state.theme.textPrimary)
                    }
                    ForEach(Array(supportLinks.enumerated()), id: \.offset) { _, link in
                        labeledURLBlock(label: link.label.isEmpty ? link.url : link.label, urlString: link.url)
                    }
                }
                if !card.homepage.isEmpty || !card.source.isEmpty {
                    Divider().overlay(state.theme.outline)
                    if !card.homepage.isEmpty { labeledURLBlock(label: isRussian ? "Сайт проекта" : "Homepage", urlString: card.homepage) }
                    if !card.source.isEmpty { labeledURLBlock(label: text("about.source_code"), urlString: card.source) }
                }
            }
        }
    }

    private func labeledURLBlock(label: String, urlString: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if label != urlString {
                Text(label).font(.caption.weight(.medium)).foregroundColor(state.theme.textSecondary)
            }
            explicitURLRow(label: label, urlString: urlString)
        }
    }

    private func explicitURLRow(label: String, urlString: String) -> some View {
        let inspection = ExternalLink.inspect(urlString)
        let parsedURL = ExternalLink.url(from: urlString)
        let openable = parsedURL.map { canOpenInBrowser($0, inspection: inspection) } ?? false
        let isCopied = copiedValue == urlString
        let openLabel = isRussian ? "Открыть" : "Open"

        return VStack(alignment: .leading, spacing: 8) {
            Text(verbatim: urlString)
                .font(.footnote.monospaced()).foregroundColor(state.theme.textSecondary)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                if openable, let parsedURL {
                    actionChip(.externalLink, openLabel, state.theme.accent, state.theme.surfaceSecondary, true, "\(openLabel): \(label)") {
                        pendingLink = PendingExternalLink(label: label, urlString: urlString, url: parsedURL, inspection: inspection)
                        ArcaHaptics.selection()
                    }
                }
                actionChip(
                    isCopied ? .check : .copy, text(isCopied ? "common.copied" : "common.copy"),
                    isCopied ? state.theme.safeColor : state.theme.textPrimary, state.theme.surface,
                    !openable, "\(text("common.copy")): \(label)"
                ) { copyToClipboard(urlString) }
            }
        }
    }

    // MARK: - Optional Support & Opt-In Local Passport

    private var supportSection: some View {
        cardContainer {
            VStack(alignment: .leading, spacing: 6) {
                Text(text("about.support_title")).font(.subheadline.weight(.semibold))
                    .foregroundColor(state.theme.textPrimary).accessibilityAddTraits(.isHeader)
                Text(text("about.support_note")).font(.footnote)
                    .foregroundColor(state.theme.textSecondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func passportCard(_ info: PassportInfo) -> some View {
        cardContainer {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 8) {
                    ArcaGlyph(.passport, size: 18, color: state.theme.accent).accessibilityHidden(true)
                    Text(info.title.isEmpty ? (isRussian ? "Локальные итоги" : "Local totals") : info.title)
                        .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    if info.daysInUse > 0 {
                        Text(isRussian ? "\(info.daysInUse) дн." : "\(info.daysInUse) d")
                            .font(.caption.monospacedDigit()).foregroundColor(state.theme.textSecondary)
                    }
                }
                if !info.body.isEmpty {
                    Text(info.body).font(.footnote).foregroundColor(state.theme.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 10) {
                    counterCell(isRussian ? "Документов" : "Documents", info.documentsOpened, state.theme.textPrimary)
                    counterCell(isRussian ? "Трекеров" : "Trackers", info.trackersBlocked, state.theme.warnColor)
                    counterCell(isRussian ? "Обезврежено" : "Neutralized", info.activeContentNeutralized, state.theme.dangerColor)
                }
            }
        }
    }

    private func counterCell(_ label: String, _ value: Int64, _ color: Color) -> some View {
        VStack(spacing: 2) {
            Text("\(value)").font(.headline.monospacedDigit()).foregroundColor(color)
            Text(label).font(.caption).foregroundColor(state.theme.textSecondary).lineLimit(1)
        }
        .frame(maxWidth: .infinity).padding(.vertical, 10)
        .background(state.theme.surfaceSecondary)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .combine)
    }

    // MARK: - Legal, Fingerprint & Navigation

    private var legalAndFingerprintSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let legal = about?.screen.legal, !legal.isEmpty {
                Text(legal).font(.caption).foregroundColor(state.theme.textSecondary)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            Text(text("home.privacy_note")).font(.caption).foregroundColor(state.theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            if let fingerprint = about?.fingerprint, !fingerprint.isEmpty {
                Divider().overlay(state.theme.outline)
                VStack(alignment: .leading, spacing: 4) {
                    Text(isRussian ? "Отпечаток сборки" : "Build fingerprint")
                        .font(.caption.weight(.medium)).foregroundColor(state.theme.textSecondary)
                    Text(verbatim: Self.groupHex(fingerprint))
                        .font(.caption.monospaced()).foregroundColor(state.theme.textSecondary)
                        .textSelection(.enabled)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var navigationCard: some View {
        VStack(spacing: 0) {
            navRow(title: text("about.licenses")) { state.currentScreen = .licenses; ArcaHaptics.selection() }
            Divider().overlay(state.theme.outline).padding(.horizontal, 18)
            navRow(title: text("about.diagnostics")) { state.currentScreen = .diagnostics; ArcaHaptics.selection() }
        }
        .background(roundedSurface(fill: state.theme.surface, radius: 16))
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    private func navRow(title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Text(title).font(.body).foregroundColor(state.theme.textPrimary).frame(maxWidth: .infinity, alignment: .leading)
                ArcaGlyph(.chevronRight, size: 18, color: state.theme.textSecondary).accessibilityHidden(true)
            }
            .padding(.horizontal, 18).padding(.vertical, 14)
            .frame(minHeight: Self.navRowMinHeight).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(title)
    }

    // MARK: - Shared UI Helpers

    private func actionChip(
        _ glyph: ArcaGlyphKind, _ title: String, _ fg: Color, _ fill: Color, _ expand: Bool,
        _ a11y: String, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 6) {
                ArcaGlyph(glyph, size: 15, color: fg)
                Text(title).font(.subheadline.weight(.medium)).foregroundColor(fg)
            }
            .frame(maxWidth: expand ? .infinity : nil, minWidth: Self.minTouchTarget, minHeight: Self.minTouchTarget)
            .padding(.horizontal, 12)
            .background(roundedSurface(fill: fill, radius: 10))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(a11y)
    }

    private func cardContainer<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        content().frame(maxWidth: .infinity, alignment: .leading).padding(18)
            .background(roundedSurface(fill: state.theme.surface, radius: 16))
    }

    private func roundedSurface(fill: Color, radius: CGFloat) -> some View {
        RoundedRectangle(cornerRadius: radius, style: .continuous).fill(fill)
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    // MARK: - Data & Link Helpers

    private func loadData() async {
        let ru = isRussian
        let loadedAbout = try? await state.engine.about(isRussian: ru)
        guard !Task.isCancelled else { return }
        about = loadedAbout
        isLoaded = true
        guard state.statsEnabled else { passport = nil; return }
        let record = await state.patronStore.loadRecord()
        guard !Task.isCancelled, state.statsEnabled else { passport = nil; return }
        passport = try? await state.engine.passport(record: record, isRussian: ru)
    }

    private func canOpenInBrowser(_ url: URL, inspection: ExternalLink.HostInspection) -> Bool {
        ExternalLink.isOpenable(url)
            && !inspection.warnings.contains(.nonWebScheme)
            && !inspection.warnings.contains(.emptyHost)
    }

    private func alertMessage(for link: PendingExternalLink) -> String {
        guard link.inspection.isSuspicious else { return link.urlString }
        let warning = isRussian
            ? "В адресе есть необычные символы или структура. Проверьте его внимательно перед открытием."
            : text("link.warning_suspicious")
        return "\(link.urlString)\n\n\(warning)"
    }

    private func copyToClipboard(_ value: String) {
        SafeClipboard.copy(value); copiedValue = value; ArcaHaptics.selection()
        copyResetTask?.cancel()
        copyResetTask = Task {
            try? await Task.sleep(nanoseconds: 1_800_000_000)
            guard !Task.isCancelled, copiedValue == value else { return }
            copiedValue = nil
        }
    }

    private func openVerifiedURL(_ url: URL) {
        #if canImport(UIKit)
        UIApplication.shared.open(url)
        #elseif canImport(AppKit)
        NSWorkspace.shared.open(url)
        #endif
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }

    private var appVersion: String? {
        let raw = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
        return (raw?.isEmpty == false) ? raw : nil
    }

    private static func groupHex(_ value: String) -> String {
        let clean = value.filter { !$0.isWhitespace }
        return stride(from: 0, to: clean.count, by: 4).map { offset in
            let start = clean.index(clean.startIndex, offsetBy: offset)
            let end = clean.index(start, offsetBy: min(4, clean.count - offset))
            return String(clean[start..<end])
        }.joined(separator: " ")
    }
}

private struct PendingExternalLink: Identifiable, Sendable {
    let id = UUID()
    let label: String
    let urlString: String
    let url: URL?
    let inspection: ExternalLink.HostInspection
}
