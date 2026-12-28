// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Displays the Arca AGPLv3 license, section 7 additional terms, and third-party notices.
public struct LicensesView: View {
    private enum LicenseTab: Hashable { case app, notices }

    @EnvironmentObject private var state: AppState
    @State private var selectedTab: LicenseTab = .app
    @State private var agplText = ""
    @State private var additionalTermsRu = ""
    @State private var additionalTermsEn = ""
    @State private var thirdPartyNotices: String?
    @State private var loadError: String?
    @State private var isLoading = false

    private static let maxContentWidth: CGFloat = 720

    public init() {}

    public var body: some View {
        VStack(spacing: 0) {
            topBar
            tabBar
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 20) {
                    if isLoading {
                        loadingRow
                    } else if selectedTab == .app {
                        appLicenseContent
                    } else {
                        noticesContent
                    }
                }
                .frame(maxWidth: Self.maxContentWidth, alignment: .leading)
                .padding(20)
                .background(state.theme.surface)
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
                .padding(20)
                .frame(maxWidth: .infinity)
            }
        }
        .background(state.theme.background.ignoresSafeArea())
        .task { await loadTexts() }
    }

    // MARK: - Top Bar & Tabs

    private var topBar: some View {
        HStack(spacing: 8) {
            Button {
                state.currentScreen = .idle
                ArcaHaptics.selection()
            } label: {
                HStack(spacing: 6) {
                    ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent)
                    Text(text("common.back")).font(.body.weight(.medium)).foregroundColor(state.theme.accent)
                }
                .frame(minWidth: 44, minHeight: 44, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.back"))

            Spacer(minLength: 8)
            Text(text("licenses.title"))
                .font(ArcaTheme.display(18))
                .foregroundColor(state.theme.textPrimary)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 8)
            Color.clear.frame(width: 44, height: 44).accessibilityHidden(true)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .background(state.theme.surface)
    }

    private var tabBar: some View {
        HStack(spacing: 0) {
            tabButton(.app, title: text("licenses.app"))
            tabButton(.notices, title: text("licenses.notices"))
        }
        .background(state.theme.surface)
        .overlay(alignment: .bottom) { Rectangle().fill(state.theme.outline).frame(height: 1) }
    }

    private func tabButton(_ tab: LicenseTab, title: String) -> some View {
        let isSelected = selectedTab == tab
        return Button {
            selectedTab = tab
            ArcaHaptics.selection()
        } label: {
            Text(title)
                .font(.subheadline.weight(isSelected ? .semibold : .regular))
                .foregroundColor(isSelected ? state.theme.textPrimary : state.theme.textSecondary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, minHeight: 44)
                .overlay(alignment: .bottom) {
                    Rectangle().fill(isSelected ? state.theme.accent : Color.clear).frame(height: 2)
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }

    // MARK: - Content

    private var loadingRow: some View {
        HStack(spacing: 12) {
            ProgressView().tint(state.theme.accent).accessibilityHidden(true)
            Text(isRussian ? "Загрузка…" : "Loading…").font(.subheadline).foregroundColor(state.theme.textSecondary)
            Spacer()
        }
    }

    @ViewBuilder
    private var appLicenseContent: some View {
        if let error = loadError {
            Text(error).font(.subheadline).foregroundColor(state.theme.dangerColor)
        } else {
            let sections: [(String, String)] = isRussian
                ? [
                    ("Дополнительные условия (AGPLv3 §7)", additionalTermsRu),
                    ("Additional terms (non-binding English translation)", additionalTermsEn),
                    ("GNU Affero General Public License v3.0", agplText)
                ]
                : [
                    ("Additional terms (AGPLv3 §7, English translation)", additionalTermsEn),
                    ("Дополнительные условия (AGPLv3 §7, оригинал)", additionalTermsRu),
                    ("GNU Affero General Public License v3.0", agplText)
                ]
            let visible = sections.filter { !$0.1.isEmpty }
            ForEach(Array(visible.enumerated()), id: \.offset) { index, section in
                if index > 0 { Rectangle().fill(state.theme.outline).frame(height: 1) }
                licenseBlock(title: section.0, body: section.1)
            }
        }
    }

    @ViewBuilder
    private var noticesContent: some View {
        if let notices = thirdPartyNotices {
            Text(notices)
                .font(.system(.footnote, design: .monospaced))
                .foregroundColor(state.theme.textPrimary)
                .lineSpacing(4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        } else {
            Text(
                isRussian
                    ? "Файл уведомлений о сторонних компонентах (THIRD_PARTY_NOTICES.txt) не включён в эту сборку."
                    : "The third-party notices file (THIRD_PARTY_NOTICES.txt) is not bundled with this build."
            )
            .font(.body)
            .foregroundColor(state.theme.textSecondary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func licenseBlock(title: String, body: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(.headline).foregroundColor(state.theme.textPrimary).accessibilityAddTraits(.isHeader)
            Text(body)
                .font(.system(.footnote, design: .monospaced))
                .foregroundColor(state.theme.textPrimary)
                .lineSpacing(4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
    }

    // MARK: - Loading

    private func loadTexts() async {
        isLoading = true
        loadError = nil
        let engine = state.engine

        // Selector codes per include/arca.h: 0 = AGPLv3, 1 = Additional Terms (RU), 2 = English translation.
        async let noticesLoad = Task.detached(priority: .utility) { Self.readThirdPartyNotices() }.value

        do {
            let loaded = try await Task.detached(priority: .utility) {
                (
                    try await engine.licenseText(which: 0),
                    try await engine.licenseText(which: 1),
                    try await engine.licenseText(which: 2)
                )
            }.value
            guard !Task.isCancelled else { return }
            (agplText, additionalTermsRu, additionalTermsEn) = loaded
        } catch is CancellationError {
            return
        } catch let error as ArcaError {
            guard !Task.isCancelled else { return }
            loadError = error.errorDescription ?? fallbackLoadError
        } catch {
            guard !Task.isCancelled else { return }
            loadError = fallbackLoadError
        }

        let loadedNotices = await noticesLoad
        guard !Task.isCancelled else { return }
        thirdPartyNotices = loadedNotices
        isLoading = false
    }

    private nonisolated static func readThirdPartyNotices() -> String? {
        guard let url = Bundle.main.url(forResource: "THIRD_PARTY_NOTICES", withExtension: "txt"),
              let data = try? Data(contentsOf: url),
              let content = String(data: data, encoding: .utf8)
        else { return nil }
        let trimmed = content.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private var fallbackLoadError: String {
        isRussian ? "Не удалось загрузить текст лицензии." : "Could not load license text."
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }
}
