// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Appearance, privacy and navigation preferences matching Android's hairline-grouped settings.
public struct SettingsView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var isResetConfirmPresented = false
    @State private var didResetStats = false

    private static let maxContentWidth: CGFloat = 640
    private static let textSizePresets: [TextSizePreset] = [
        TextSizePreset(scale: 0.85, label: "85%", enName: "Small", ruName: "Мелкий"),
        TextSizePreset(scale: 1.0, label: "100%", enName: "Normal", ruName: "Обычный"),
        TextSizePreset(scale: 1.2, label: "120%", enName: "Large", ruName: "Крупный"),
        TextSizePreset(scale: 1.4, label: "140%", enName: "Huge", ruName: "Очень крупный")
    ]

    public init() {}

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                topBar
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 0) {
                        appearanceSection
                        sectionBreak(top: 24, bottom: 24)
                        privacySection
                        sectionBreak(top: 24, bottom: 8)
                        navigationSection
                    }
                    .frame(maxWidth: Self.maxContentWidth, alignment: .leading)
                    .padding(.horizontal, 20)
                    .padding(.vertical, 20)
                    .frame(maxWidth: .infinity)
                }
            }
        }
        .alert(isRussian ? "Обнулить счётчик?" : "Zero the counter?", isPresented: $isResetConfirmPresented) {
            Button(text("common.delete"), role: .destructive) {
                Task {
                    await state.patronStore.reset()
                    didResetStats = true
                    ArcaHaptics.selection()
                }
            }
            Button(text("common.cancel"), role: .cancel) {}
        } message: {
            Text(isRussian
                ? "Итоги, которые хранятся на этом устройстве, стираются сразу и не восстанавливаются. Ваши документы не затрагиваются."
                : "The totals stored on this device are erased at once and cannot be restored. Your documents are not affected.")
        }
    }

    // MARK: - Top Bar

    private var topBar: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button {
                    state.currentScreen = .idle
                    ArcaHaptics.selection()
                } label: {
                    HStack(spacing: 6) {
                        ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent)
                        Text(text("common.back"))
                            .font(.body.weight(.medium))
                            .foregroundColor(state.theme.accent)
                    }
                    .frame(minWidth: 44, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(text("common.back"))

                Spacer(minLength: 8)
                Text(text("settings.title"))
                    .font(ArcaTheme.display(17))
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Color.clear.frame(minWidth: 44, minHeight: 44).accessibilityHidden(true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)
            .background(state.theme.surface)
            hairline
        }
    }

    // MARK: - Appearance

    private var appearanceSection: some View {
        VStack(alignment: .leading, spacing: 16) {
            sectionHeading(text("settings.appearance"))

            VStack(alignment: .leading, spacing: 8) {
                fieldLabel(text("settings.theme_mode", fallback: isRussian ? "Режим темы" : "Theme mode"))
                themeModePicker
            }

            paletteSection

            VStack(alignment: .leading, spacing: 8) {
                fieldLabel(text("settings.text_size"))
                textSizePicker
                textSamplePreview
            }

            VStack(alignment: .leading, spacing: 8) {
                fieldLabel(text("settings.language"))
                languagePicker
            }
        }
    }

    private var themeModePicker: some View {
        segmentedContainer(isVertical: dynamicTypeSize.isAccessibilitySize) {
            ForEach(ThemeMode.allCases) { mode in
                let title = themeModeLabel(mode)
                let selected = state.themeMode == mode
                segmentButton(title: title, selected: selected, accessibilityLabel: title) {
                    guard !selected else { return }
                    state.themeMode = mode
                    ArcaHaptics.selection()
                }
            }
        }
    }

    private func themeModeLabel(_ mode: ThemeMode) -> String {
        switch mode {
        case .system:
            return text("settings.theme_mode.system", fallback: isRussian ? "Системная" : "System")
        case .light:
            return text("settings.theme_mode.light", fallback: isRussian ? "Светлая" : "Light")
        case .dark:
            return text("settings.theme_mode.dark", fallback: isRussian ? "Тёмная" : "Dark")
        }
    }

    @ViewBuilder
    private var paletteSection: some View {
        switch state.themeMode {
        case .system:
            Text(text(
                "settings.theme_mode.system_note",
                fallback: isRussian
                    ? "Выбор палитры доступен при явном выборе светлого или тёмного режима."
                    : "Palette selection is available when Light or Dark mode is chosen."
            ))
            .font(.footnote)
            .foregroundColor(state.theme.textSecondary)
            .lineSpacing(3)
            .fixedSize(horizontal: false, vertical: true)
        case .light:
            VStack(alignment: .leading, spacing: 8) {
                fieldLabel(text("theme.title"))
                LazyVGrid(columns: swatchColumns, spacing: 8) {
                    themeSwatch(.light, selected: state.lightPalette == .light) {
                        state.lightPalette = .light
                    }
                    themeSwatch(.paper, selected: state.lightPalette == .paper) {
                        state.lightPalette = .paper
                    }
                }
            }
        case .dark:
            VStack(alignment: .leading, spacing: 8) {
                fieldLabel(text("theme.title"))
                LazyVGrid(columns: swatchColumns, spacing: 8) {
                    themeSwatch(.dark, selected: state.darkPalette == .dark) {
                        state.darkPalette = .dark
                    }
                    themeSwatch(.oled, selected: state.darkPalette == .oled) {
                        state.darkPalette = .oled
                    }
                }
            }
        }
    }

    private var swatchColumns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 8), count: dynamicTypeSize.isAccessibilitySize ? 1 : 2)
    }

    private func themeSwatch(_ palette: ArcaTheme, selected: Bool, onSelect: @escaping () -> Void) -> some View {
        let name = palette.displayName(language: state.appLanguage)
        return Button {
            guard !selected else { return }
            onSelect()
            ArcaHaptics.selection()
        } label: {
            VStack(spacing: 6) {
                ZStack {
                    if selected {
                        Circle().strokeBorder(state.theme.accent, lineWidth: 2).frame(width: 48, height: 48)
                    }
                    Circle()
                        .fill(palette.background)
                        .frame(width: 38, height: 38)
                        .overlay(Circle().strokeBorder(selected ? palette.accent : palette.outline, lineWidth: 1))
                    if selected {
                        ArcaGlyph(.check, size: 16, color: palette.accent)
                    } else {
                        Circle().fill(palette.accent).frame(width: 10, height: 10)
                    }
                }
                .frame(width: 48, height: 48)

                Text(name)
                    .font(.footnote.weight(selected ? .semibold : .regular))
                    .foregroundColor(selected ? state.theme.textPrimary : state.theme.textSecondary)
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                    .minimumScaleFactor(0.85)
            }
            .frame(maxWidth: .infinity, minHeight: 44)
            .padding(.horizontal, 4)
            .padding(.vertical, 8)
            .background(selected ? state.theme.surfaceSecondary : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(text("theme.title")): \(name)")
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
    }

    private var textSizePicker: some View {
        segmentedContainer(isVertical: dynamicTypeSize.isAccessibilitySize) {
            ForEach(Self.textSizePresets) { preset in
                let selected = abs(state.textScale - preset.scale) < 0.01
                segmentButton(
                    title: preset.label,
                    selected: selected,
                    accessibilityLabel: "\(preset.localizedName(isRussian: isRussian)), \(preset.label)"
                ) {
                    guard !selected else { return }
                    state.textScale = preset.scale
                    ArcaHaptics.selection()
                }
            }
        }
    }

    private var textSamplePreview: some View {
        HStack(alignment: .top, spacing: 12) {
            Rectangle().fill(state.theme.accent).frame(width: 2)
            Text(isRussian
                ? "Съешь ещё этих мягких французских булок, да выпей чаю."
                : "The quick brown fox jumps over the lazy dog.")
                .font(.system(size: 16 * state.textScale))
                .foregroundColor(state.theme.textSecondary)
                .lineSpacing(4)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 6)
        .accessibilityHidden(true)
    }

    private var languagePicker: some View {
        segmentedContainer(isVertical: dynamicTypeSize.isAccessibilitySize) {
            ForEach(AppLanguage.allCases) { lang in
                let title = languageLabel(lang)
                let selected = state.appLanguage == lang
                segmentButton(title: title, selected: selected, accessibilityLabel: title) {
                    guard !selected else { return }
                    state.appLanguage = lang
                    ArcaHaptics.selection()
                }
            }
        }
    }

    private func languageLabel(_ language: AppLanguage) -> String {
        switch language {
        case .system: return text("lang.system")
        case .russian: return text("lang.russian")
        case .english: return text("lang.english")
        }
    }

    // MARK: - Privacy

    private var privacySection: some View {
        VStack(alignment: .leading, spacing: 0) {
            sectionHeading(text("settings.privacy")).padding(.bottom, 8)

            toggleRow(title: text("settings.screen_protection"),
                      description: text("settings.screen_protection_desc"),
                      isOn: $state.screenProtection)
            hairline
            toggleRow(title: text("settings.auto_images"),
                      description: text("settings.auto_images_desc"),
                      isOn: $state.autoImages)
            hairline
            toggleRow(title: text("settings.reveal_hidden"),
                      description: text("settings.reveal_hidden_desc"),
                      isOn: $state.revealHidden)
            hairline
            toggleRow(title: text("settings.stats"),
                      description: text("settings.stats_desc"),
                      isOn: $state.statsEnabled)

            Button(role: .destructive) {
                didResetStats = false
                isResetConfirmPresented = true
            } label: {
                Text(text("settings.stats_reset"))
                    .font(.body.weight(.medium))
                    .foregroundColor(state.theme.dangerColor)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .padding(.horizontal, 16)
                    .background(state.theme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.dangerColor.opacity(0.45), lineWidth: 1))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.top, 8)

            if didResetStats {
                Text(isRussian ? "Счётчик обнулён" : "Counter zeroed")
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .padding(.top, 8)
            }

            Text(text("home.privacy_note"))
                .font(.footnote)
                .foregroundColor(state.theme.textSecondary)
                .lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 14)
        }
    }

    private func toggleRow(title: String, description: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.body).foregroundColor(state.theme.textPrimary)
                Text(description)
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .lineSpacing(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.trailing, 12)
        }
        .tint(state.theme.accent)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .padding(.vertical, 12)
    }

    // MARK: - Navigation

    private var navigationSection: some View {
        VStack(spacing: 0) {
            navRow(title: text("settings.diagnostics")) { state.currentScreen = .diagnostics }
            hairline
            navRow(title: text("settings.about")) { state.currentScreen = .about }
            hairline
            navRow(title: text("settings.licenses")) { state.currentScreen = .licenses }
        }
    }

    private func navRow(title: String, action: @escaping () -> Void) -> some View {
        Button {
            ArcaHaptics.selection()
            action()
        } label: {
            HStack(spacing: 12) {
                Text(title).font(.body).foregroundColor(state.theme.textPrimary).frame(maxWidth: .infinity, alignment: .leading)
                ArcaGlyph(.chevronRight, size: 16, color: state.theme.textSecondary)
            }
            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityAddTraits(.isButton)
    }

    // MARK: - Shared Helpers

    private func segmentedContainer<Content: View>(isVertical: Bool, @ViewBuilder content: () -> Content) -> some View {
        Group {
            if isVertical { VStack(spacing: 3) { content() } } else { HStack(spacing: 3) { content() } }
        }
        .padding(3)
        .background(state.theme.surfaceSecondary)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private func segmentButton(title: String, selected: Bool, accessibilityLabel: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.footnote.weight(selected ? .semibold : .medium))
                .foregroundColor(selected ? state.theme.accent : state.theme.textSecondary)
                .multilineTextAlignment(.center)
                .lineLimit(2)
                .minimumScaleFactor(0.85)
                .frame(maxWidth: .infinity, minHeight: 44)
                .padding(.horizontal, 6)
                .background(selected ? state.theme.accent.opacity(state.theme.isDark ? 0.22 : 0.14) : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: 9))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
    }

    private func sectionHeading(_ title: String) -> some View {
        Text(title).font(ArcaTheme.display(18)).foregroundColor(state.theme.textPrimary).accessibilityAddTraits(.isHeader)
    }

    private func fieldLabel(_ title: String) -> some View {
        Text(title).font(.subheadline).foregroundColor(state.theme.textSecondary)
    }

    private var hairline: some View {
        Rectangle().fill(state.theme.outline).frame(height: 1).accessibilityHidden(true)
    }

    private func sectionBreak(top: CGFloat, bottom: CGFloat) -> some View {
        hairline.padding(.top, top).padding(.bottom, bottom)
    }

    private func text(_ key: String) -> String {
        ArcaStrings.text(key, language: state.appLanguage)
    }

    private func text(_ key: String, fallback: String) -> String {
        let resolved = ArcaStrings.text(key, language: state.appLanguage)
        return resolved == key ? fallback : resolved
    }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }
}

private struct TextSizePreset: Identifiable, Sendable {
    let scale: Double
    let label: String
    let enName: String
    let ruName: String

    var id: Double { scale }
    func localizedName(isRussian: Bool) -> String { isRussian ? ruName : enName }
}
