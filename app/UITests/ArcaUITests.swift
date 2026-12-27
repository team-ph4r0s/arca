// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import XCTest

final class ArcaUITests: XCTestCase {
    private let defaultTimeout: TimeInterval = 10
    private let selfTestTimeout: TimeInterval = 30

    private let homeTitles = ["Inspect and preview documents", "Проверка и просмотр документов"]
    private let openFileLabels = ["Open a document", "Открыть документ"]
    private let homeAboutLabels = ["About and support", "О программе и поддержка"]
    private let homeSettingsLabels = ["Settings", "Настройки"]
    private let backLabels = ["Back", "Назад"]

    private let settingsTitles = ["Settings", "Настройки"]
    private let modeSystemLabels = ["System", "Как в системе"]
    private let modeLightLabels = ["Light", "Светлый"]
    private let modeDarkLabels = ["Dark", "Тёмный"]
    private let systemModeNotes = [
        "Follows your device appearance automatically.",
        "Подстраивается под тему устройства автоматически."
    ]
    private let lightPaletteLabels = ["Palette: Light", "Палитра: Светлая"]
    private let paperPaletteLabels = ["Palette: Paper", "Палитра: Бумага"]
    private let darkPaletteLabels = ["Palette: Dark", "Палитра: Тёмная"]
    private let oledPaletteLabels = ["Palette: OLED Black", "Палитра: OLED-чёрная"]

    private let diagnosticsLabels = ["Diagnostics", "Диагностика"]
    private let runSelfTestLabels = ["Run the self-test", "Запустить самопроверку"]
    private let selfTestPassLabels = ["All checks passed", "Все проверки пройдены"]
    private let selfTestFailLabels = ["Some checks failed", "Некоторые проверки не пройдены"]

    private let licencesLabels = ["Licences", "Лицензии"]
    private let agplTabLabels = ["AGPLv3"]
    private let noticesTabLabels = ["Third-party notices", "Сторонние компоненты"]

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    func testHomeLoadsCleanly() {
        let app = launchApp()

        XCTAssertTrue(staticText(in: app, matching: homeTitles).waitForExistence(timeout: defaultTimeout))
        XCTAssertTrue(button(in: app, matching: openFileLabels).waitForExistence(timeout: defaultTimeout))
        XCTAssertTrue(button(in: app, matching: homeAboutLabels).exists)
        XCTAssertTrue(button(in: app, matching: homeSettingsLabels).exists)
    }

    func testSettingsThemeModeAndLanguageToggle() {
        let app = launchApp()
        openSettings(in: app)

        // Switch to System first to verify palette swatches stay hidden in automatic mode.
        let systemModeButton = topmostButton(in: app, matching: modeSystemLabels)
        XCTAssertNotNil(systemModeButton, "Expected System mode button in Settings")
        systemModeButton?.tap()

        XCTAssertTrue(staticText(in: app, matching: systemModeNotes).waitForExistence(timeout: defaultTimeout))
        assertPaletteHidden(in: app, matching: lightPaletteLabels)
        assertPaletteHidden(in: app, matching: paperPaletteLabels)
        assertPaletteHidden(in: app, matching: darkPaletteLabels)
        assertPaletteHidden(in: app, matching: oledPaletteLabels)

        // Light mode exposes Light and Paper palettes only.
        let lightModeButton = button(in: app, matching: modeLightLabels)
        XCTAssertTrue(lightModeButton.waitForExistence(timeout: defaultTimeout))
        lightModeButton.tap()

        XCTAssertTrue(button(in: app, matching: lightPaletteLabels).waitForExistence(timeout: defaultTimeout))
        XCTAssertTrue(button(in: app, matching: paperPaletteLabels).exists)
        assertPaletteHidden(in: app, matching: darkPaletteLabels)
        assertPaletteHidden(in: app, matching: oledPaletteLabels)

        // Dark mode exposes Dark and OLED palettes only.
        let darkModeButton = button(in: app, matching: modeDarkLabels)
        XCTAssertTrue(darkModeButton.waitForExistence(timeout: defaultTimeout))
        darkModeButton.tap()

        XCTAssertTrue(button(in: app, matching: darkPaletteLabels).waitForExistence(timeout: defaultTimeout))
        XCTAssertTrue(button(in: app, matching: oledPaletteLabels).exists)
        assertPaletteHidden(in: app, matching: lightPaletteLabels)
        assertPaletteHidden(in: app, matching: paperPaletteLabels)

        // Return to System mode and verify palettes hide again.
        let systemModeAgain = topmostButton(in: app, matching: modeSystemLabels)
        XCTAssertNotNil(systemModeAgain, "Expected System mode button after switching to Dark")
        systemModeAgain?.tap()
        XCTAssertTrue(staticText(in: app, matching: systemModeNotes).waitForExistence(timeout: defaultTimeout))
        assertPaletteHidden(in: app, matching: darkPaletteLabels)
        assertPaletteHidden(in: app, matching: oledPaletteLabels)

        // Toggle RU and back to EN cleanly.
        let russianButton = scrollToElement(button(in: app, matching: ["Русский"]), in: app)
        XCTAssertTrue(russianButton.exists)
        russianButton.tap()
        XCTAssertTrue(staticText(in: app, matching: ["Настройки"]).waitForExistence(timeout: defaultTimeout))

        let englishButton = scrollToElement(button(in: app, matching: ["English"]), in: app)
        XCTAssertTrue(englishButton.exists)
        englishButton.tap()
        XCTAssertTrue(staticText(in: app, matching: ["Settings"]).waitForExistence(timeout: defaultTimeout))

        button(in: app, matching: backLabels).tap()
        XCTAssertTrue(staticText(in: app, matching: homeTitles).waitForExistence(timeout: defaultTimeout))
    }

    func testDiagnosticsSelfTestPasses() {
        let app = launchApp()
        openSettings(in: app)

        let diagnosticsRow = scrollToElement(button(in: app, matching: diagnosticsLabels), in: app)
        XCTAssertTrue(diagnosticsRow.exists)
        diagnosticsRow.tap()

        XCTAssertTrue(staticText(in: app, matching: diagnosticsLabels).waitForExistence(timeout: defaultTimeout))
        let runButton = button(in: app, matching: runSelfTestLabels)
        XCTAssertTrue(runButton.waitForExistence(timeout: defaultTimeout))
        runButton.tap()

        // Allow generous time for the simulator Wasm interpreter to execute all self-test steps.
        let passPredicate = containsPredicate(for: selfTestPassLabels)
        let failPredicate = containsPredicate(for: selfTestFailLabels)
        let passElement = app.descendants(matching: .any).matching(passPredicate).firstMatch
        let failElement = app.descendants(matching: .any).matching(failPredicate).firstMatch

        let passed = passElement.waitForExistence(timeout: selfTestTimeout)
        XCTAssertFalse(failElement.exists, "Diagnostics self-test reported failure")
        XCTAssertTrue(passed, "Diagnostics self-test did not show pass status within \(Int(selfTestTimeout))s")

        button(in: app, matching: backLabels).tap()
        XCTAssertTrue(staticText(in: app, matching: homeTitles).waitForExistence(timeout: defaultTimeout))
    }

    func testAboutAndLicencesNavigation() {
        let app = launchApp()

        let aboutButton = button(in: app, matching: homeAboutLabels)
        XCTAssertTrue(aboutButton.waitForExistence(timeout: defaultTimeout))
        aboutButton.tap()

        XCTAssertTrue(staticText(in: app, matching: homeAboutLabels).waitForExistence(timeout: defaultTimeout))

        let licencesRow = scrollToElement(button(in: app, matching: licencesLabels), in: app)
        XCTAssertTrue(licencesRow.exists)
        licencesRow.tap()

        XCTAssertTrue(staticText(in: app, matching: licencesLabels).waitForExistence(timeout: defaultTimeout))
        let agplTab = button(in: app, matching: agplTabLabels)
        let noticesTab = button(in: app, matching: noticesTabLabels)
        XCTAssertTrue(agplTab.waitForExistence(timeout: defaultTimeout))
        XCTAssertTrue(noticesTab.exists)

        noticesTab.tap()
        XCTAssertTrue(noticesTab.isSelected || noticesTab.exists)

        agplTab.tap()
        button(in: app, matching: backLabels).tap()
        XCTAssertTrue(staticText(in: app, matching: homeTitles).waitForExistence(timeout: defaultTimeout))
    }

    func testHomeAccessibilityAudit() throws {
        let app = launchApp()
        XCTAssertTrue(staticText(in: app, matching: homeTitles).waitForExistence(timeout: defaultTimeout))

        if #available(iOS 17.0, *) {
            try app.performAccessibilityAudit { issue in
                // Exclude only system status bar chrome outside the app's view hierarchy.
                issue.element?.elementType == .statusBar
            }
        }
    }

    // MARK: - Helpers

    private func launchApp() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        return app
    }

    private func openSettings(in app: XCUIApplication) {
        let settingsButton = button(in: app, matching: homeSettingsLabels)
        XCTAssertTrue(settingsButton.waitForExistence(timeout: defaultTimeout))
        settingsButton.tap()
        XCTAssertTrue(staticText(in: app, matching: settingsTitles).waitForExistence(timeout: defaultTimeout))
    }

    private func button(in app: XCUIApplication, matching labels: [String]) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label IN %@", labels)).firstMatch
    }

    private func staticText(in app: XCUIApplication, matching labels: [String]) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label IN %@", labels)).firstMatch
    }

    private func topmostButton(in app: XCUIApplication, matching labels: [String]) -> XCUIElement? {
        let query = app.buttons.matching(NSPredicate(format: "label IN %@", labels))
        _ = query.firstMatch.waitForExistence(timeout: defaultTimeout)
        let matches = query.allElementsBoundByIndex.filter(\.exists)
        return matches.min(by: { $0.frame.minY < $1.frame.minY })
    }

    private func assertPaletteHidden(in app: XCUIApplication, matching labels: [String]) {
        XCTAssertFalse(
            button(in: app, matching: labels).exists,
            "Palette \(labels.joined(separator: "/")) should be hidden"
        )
    }

    private func containsPredicate(for fragments: [String]) -> NSPredicate {
        let subpredicates = fragments.map { NSPredicate(format: "label CONTAINS[c] %@", $0) }
        return NSCompoundPredicate(orPredicateWithSubpredicates: subpredicates)
    }

    @discardableResult
    private func scrollToElement(
        _ element: XCUIElement,
        in app: XCUIApplication,
        maxSwipes: Int = 6
    ) -> XCUIElement {
        let scrollContainer = app.scrollViews.firstMatch
        for _ in 0..<maxSwipes {
            if element.exists && element.isHittable {
                return element
            }
            if scrollContainer.exists {
                scrollContainer.swipeUp()
            } else {
                app.swipeUp()
            }
        }
        _ = element.waitForExistence(timeout: 2)
        return element
    }
}
