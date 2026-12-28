<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# Сборка и тестирование iOS-клиента Arca

Документ описывает автоматические проверки (`ArcaKitTests`, `ArcaUITests`), скрипты сборки (`tools/ios/`), рабочий процесс GitHub Actions (`.github/workflows/ios.yml`) и ручную проверку на физическом iPhone или iPad.

Архитектура клиента: [`docs/IOS_ARCHITECTURE.md`](IOS_ARCHITECTURE.md).

---

## 1. Требования для локальной сборки

| Компонент | Назначение |
|---|---|
| Mac (Apple silicon или Intel) | сборка и запуск симулятора |
| Xcode 15.4 или новее с платформой iOS Simulator | компиляция Swift, тесты, подпись на устройство |
| [rustup](https://rustup.rs) | устанавливает тулчейн из `rust-toolchain.toml` и iOS-цели |
| XcodeGen (`brew install xcodegen`) | генерирует `app/Xcode/Arca.xcodeproj` из `app/project.yml` |
| iPhone / iPad с iOS 16.0+ и кабель | проверка на устройстве (с включённым «Режимом разработчика») |
| Apple ID | подпись сборки для личного устройства |

Путь к репозиторию не должен содержать пробелов: `tools/ios/check-ios.sh` передаёт его во флаг линковщика `-L$SIM_LIB`.

---

## 2. Быстрый запуск в Xcode

```bash
git clone https://github.com/team-ph4r0s/arca.git
cd arca
rustup show
brew install xcodegen
bash tools/build-guest.sh
bash tools/ios/build-app.sh project
open app/Xcode/Arca.xcodeproj
```

В Xcode для цели **Arca** выберите **Signing & Capabilities ▸ Team** (при необходимости измените Bundle Identifier, например на `org.arca.viewer.<имя>`), выберите устройство или симулятор и нажмите **Run** (⌘R). При первом запуске на iPhone подтвердите доверие разработчику: **Настройки ▸ Основные ▸ VPN и управление устройством**.

---

## 3. Скрипт `tools/ios/build-app.sh`

Скрипт генерирует `app/Xcode/Arca.xcodeproj` из `app/project.yml` (при отсутствии `app/Frameworks/ArcaCore.xcframework` предварительно вызывает `tools/ios/build-xcframework.sh`) и поддерживает три режима:

| Команда | Результат |
|---|---|
| `bash tools/ios/build-app.sh project` | только создаёт `app/Xcode/Arca.xcodeproj` для открытия в Xcode |
| `bash tools/ios/build-app.sh simulator` | Debug-сборка под `iphonesimulator`, упакованная в `target/ios-app/Arca-simulator.app.zip` |
| `bash tools/ios/build-app.sh device` | Release-сборка под `iphoneos` **без подписи** (`CODE_SIGNING_ALLOWED=NO`): создаёт `target/ios-app/arca-<MARKETING_VERSION>-ios.ipa`, совместимую копию `target/ios-app/Arca-unsigned.ipa` и файлы контрольных сумм `.sha256` для обоих архивов |

Установка готовой сборки симулятора:

```bash
unzip target/ios-app/Arca-simulator.app.zip
xcrun simctl boot "iPhone 15" || true
xcrun simctl install booted Arca.app
xcrun simctl launch booted org.arca.viewer
```

---

## 4. Комплексная проверка `tools/ios/check-ios.sh`

```bash
bash tools/ios/check-ios.sh
```

По умолчанию скрипт выполняет пять этапов, а при `ARCA_RUN_UI_TESTS=1` добавляет шестой:

1. **Инварианты Zero-Network / Zero-Telemetry и наличие ресурсов.** Проверяет все `.swift`-файлы в `app/Sources`, `app/App` и `app/ShareExtension` (после удаления однострочных комментариев) на отсутствие запрещённых сетевых, браузерных и аналитических API. Также убеждается в наличии `app/App/Resources/PrivacyInfo.xcprivacy`, `app/App/Resources/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png` и `app/App/Resources/THIRD_PARTY_NOTICES.txt`.
2. **Компиляция пакета `ArcaKit`** под `generic/platform=iOS Simulator` (без линковки Rust, чтобы синтаксические ошибки Swift проявлялись сразу).
3. **Сборка `ArcaCore.xcframework`** (`tools/ios/build-xcframework.sh` для `aarch64-apple-ios` и универсального симулятора `aarch64-apple-ios-sim` + `x86_64-apple-ios`).
4. **Запуск `ArcaKitTests` на iOS Simulator** с линковкой реальной статической библиотеки `target/ios-sim-universal/libarca_ffi.a`. Отчёт сохраняется в `target/ios-test.xcresult`.
5. **Сборка приложения** командами `build-app.sh simulator` и `build-app.sh device`.
6. **Опционально (`ARCA_RUN_UI_TESTS=1`): запуск `ArcaUITests` на iOS Simulator** (`-only-testing:ArcaUITests`). Отчёт сохраняется в `target/ios-ui-test.xcresult`.

```bash
ARCA_RUN_UI_TESTS=1 bash tools/ios/check-ios.sh
```

Полные логи каждого вызова `xcodebuild` записываются в `target/ios-logs/<шаг>.log`.

---

## 5. Автоматические тесты

### 5.1. `app/Tests/ArcaKitTests/` (XCTest)

Набор покрывает Swift-обёртки, модели, политику безопасности, движок с реальным Wasm-гостем и логику просмотрщика:

| Файл | Что проверяется |
|---|---|
| `ArcaEngineTests.swift` | запуск движка со встроенным гостем; прохождение встроенной самопроверки; порядок карточек на экране «О программе»; открытие офисных документов из `tests/fixtures`; предпросмотр и декодирование `PreviewItem` (включая rich runs, обрезку метрик, отказ на неизвестном типе и защиту `decodeImage` от невалидных ID); сценарии пароля и согласия на нешифрованную копию; верификация стерильной копии; обработка повреждённого файла; поведение закрытой сессии (`badHandle`) |
| `ArcaKitTests.swift` | отображение кодов `ArcaError`; декодирование вердиктов, `Report`, `PreviewItem`, `SanitizedInfo`, `PatronAbout`, `EngineFacts` (включая `sandboxVersion`); контрастность четырёх тем `Light`/`Paper`/`Dark`/`OLED`; разрешение `ThemeMode` относительно системной темы; `DocumentColors` (контраст, подсветка, инверсия тона); `Capabilities` (включая форматы сообщений и медиаконтейнеров); поведение `ArcaStats` и `PatronStore` (включены по умолчанию, выключение стирает счётчики) |
| `DocReaderTests.swift` | `DocSearch` (поиск без учёта регистра и диакритики по всем типам элементов, лимиты и фильтрация); `DocOutline` (уровни заголовков, пропуск пустых, лимит длины и сортировка секций); `BookmarksStore` (переключение, сортировка, удаление, сброс, нормализация); чистые функции `PageCanvasRenderer` (`normalizedDash`, `toneColor`, `safeGradientStops`, `hitTestImage`); полнота и различие ключевых строк EN/RU в `ArcaStrings` |
| `ExternalLinkTests.swift` | допуск только http/https-ссылок с хостом, отбраковка пустых и слишком длинных URL, обнаружение подозрительных хостов (punycode, гомоглифы, userinfo, обратные слэши, схемы) |
| `MacroExplainTests.swift` | декодирование статического объяснения макросов и совместимость отчёта без объяснения |
| `PageDrawingTests.swift` | парсинг всех видов примитивов, десятичных ID изображений (и отказ при `> Int32.max`), `clipPath` (`evenOdd`), `pathEx` (штриховка, скругления, градиенты, лимиты безопасности), ориентация изображений, контраст палитр, отказ на неизвестном примитиве, прямая сборка `RunDiagnostics`, заливки и вертикальное объединение ячеек |

### 5.2. `app/UITests/ArcaUITests.swift` (XCUITest)

Цель `ArcaUITests` тестирует живой интерфейс приложения `Arca` (запуск с аргументами `-AppleLanguages (en) -AppleLocale en_US` и поддержкой локализованных подписей EN/RU):

- `testHomeLoadsCleanly` — загрузка главного экрана и наличие основных кнопок (открытие файла, «О программе и поддержка», настройки).
- `testSettingsThemeModeAndLanguageToggle` — проверка `ThemeMode` (`System` скрывает палитры, `Light` показывает `Light`/`Paper`, `Dark` показывает `Dark`/`OLED`, возврат в `System` снова скрывает палитры) и переключение языка `Русский` ↔ `English`.
- `testDiagnosticsSelfTestPasses` — переход в «Диагностику», запуск самопроверки и ожидание успешного результата (таймаут 30 с с запасом под интерпретатор в симуляторе).
- `testAboutAndLicencesNavigation` — переход в «О программе и поддержка» → «Лицензии» и переключение вкладок `AGPLv3` / `Third-party notices`.
- `testHomeAccessibilityAudit` — вызов `app.performAccessibilityAudit` (на iOS 17+) на главном экране с исключением только системного статус-бара вне иерархии приложения.

---

## 6. CI: `.github/workflows/ios.yml`

Пайплайн запускается на **`macos-15`** (Apple silicon) при push в `main`/`release/**`, тегах `v*`, pull request по релевантным путям (`app/**`, `crates/**`, `include/**`, `tests/fixtures/**`, `tools/ios/**`, `tools/build-guest.sh`, `tools/check-unsafe.sh`, Cargo-манифесты, `rust-toolchain.toml`, сам workflow) и вручную (`workflow_dispatch`). Все сторонние GitHub Actions закреплены по полным SHA коммитов.

Шаги задания `ios-suite`:

1. `bash tools/check-unsafe.sh` — проверка политик репозитория.
2. Установка закреплённого тулчейна Rust и целей `wasm32-unknown-unknown`, `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `x86_64-apple-ios`.
3. Установка XcodeGen `2.46.0` со сверкой SHA-256.
4. `bash tools/build-guest.sh` — сборка Wasm-гостя.
5. `bash tools/ios/check-ios.sh` — этапы 1–5 из раздела 4. (Переменная `ARCA_RUN_UI_TESTS=1` в CI по умолчанию **не задаётся**, поэтому `ArcaUITests` сейчас запускаются локально по запросу.)
6. Проверка содержимого `target/ios-app/Arca-unsigned.ipa`: наличие `Payload/Arca.app/Info.plist`, `PrivacyInfo.xcprivacy`, `THIRD_PARTY_NOTICES.txt`, ресурса иконки (`Assets.car` или `AppIcon*.png`) и `PlugIns/*.appex/Info.plist` для `ShareExtension`.
7. Упаковка и загрузка артефактов:
   - `ArcaCore.xcframework.zip` — собранный XCFramework;
   - `arca-ios-app` — `Arca-simulator.app.zip` и `Arca-unsigned.ipa`;
   - `arca-ios-release` (только для тегов `v*`) — `arca-<ver>-ios.ipa`, `arca-<ver>-ios-simulator.app.zip`, `ArcaCore.xcframework.zip` и файлы `.sha256`;
   - `ios-logs` (выполняется всегда) — `target/ios-logs/` и `target/ios-test.xcresult`.

При пуше тега `v*` отдельное задание `release-ios` (`ubuntu-24.04`) скачивает `arca-ios-release`, дожидается публикации соответствующего релиза на GitHub и прикрепляет к нему файлы.

---

## 7. Ручная проверка на iPhone и iPad

Тестовые файлы находятся в `tests/fixtures/` (`tests/fixtures/README.md`). Передать их на устройство можно через AirDrop, «Файлы» или `xcrun devicectl device copy to`.

| № | Сценарий | Ожидаемое поведение |
|---|---|---|
| 1 | Запуск приложения | главный экран открывается без сбоев; отображается иконка на домашнем экране |
| 2 | Открытие `report.docx`, `.doc`, `.odt`, `.rtf`, `.pdf`, `.txt`, `sheet.xlsx`, `.xls`, `.ods`, `.csv`, `slides.pptx`, `.ppt`, `.odp`, `deck-rich.pptx`, `charts.pptx`, `drawing.vsdx`, `access-2016.accdb` | показывается отчёт с вердиктом и доступным безопасным просмотром |
| 3 | Открытие через «Файлы ▸ Поделиться ▸ Arca» и drag-and-drop (iPad) | файл проверяется без копирования через сеть; в неподписанной сборке Share Extension предлагает сохранить файл в «Файлы» (см. ограничение App Group в `IOS_ARCHITECTURE.md`) |
| 4 | Зашифрованные документы (`enc-agile.docx`, `enc-agile.xlsx`, `enc-standard.docx`, `enc-aes-256.pdf`) | запрос пароля; неверный пароль оставляет диалог, верный открывает файл |
| 5 | Стерильная копия (`report.docx`, `lo-rich.doc`) | создаётся и передаётся через системный лист «Поделиться»; копия зашифрованного документа запрашивает явное согласие |
| 6 | Постраничный вид (`PageCanvasRenderer`) и чтение (`DocumentViewer`) | корректная отрисовка страниц/слайдов, работа поиска, оглавления и закладок в памяти |
| 7 | Изображения (`deck-rich.pptx`) | полноэкранный `ImageViewer` с масштабированием `1x–8x`, двойным тапом и панелью метаданных |
| 8 | Темы и язык | режимы `System` / `Light` / `Dark`, палитры `Light` / `Paper` / `Dark` / `OLED`, переключение `Русский` / `English` |
| 9 | «Диагностика» | все 8 шагов самопроверки проходят; текстовый отчёт копируется через `SafeClipboard` |
| 10 | «Паспорт» и настройки | счётчик включён по умолчанию; выключение немедленно обнуляет его; экран «О программе и поддержка» открывается |
| 11 | Скрытие в переключателе приложений | при включённой настройке в списке недавних приложений документ закрыт завесой `privacyVeil` |
| 12 | Режим полёта и «Отчёт о конфиденциальности приложений» | отсутствуют сетевые обращения и запросы к датчикам |
| 13 | Крупный файл (`tools/fixtures/make_heavy_deck.py`) | отсутствие падения по памяти; после закрытия документа память освобождается |

---

## 8. Фиксация проблем и диагностика сборки

Для каждой обнаруженной ошибки на устройстве укажите:

1. модель iPhone/iPad, версию iOS (или симулятор);
2. коммит (`git rev-parse --short HEAD`) либо номер прогона CI;
3. имя, формат и размер тестового файла;
4. шаги воспроизведения, ожидаемый и фактический результат;
5. снимок экрана, логи консоли (`xcrun simctl spawn booted log stream --predicate 'process == "Arca"'` для симулятора или **Window ▸ Devices and Simulators ▸ Open Console** для устройства);
6. отчёт о падении `Arca-*.ips` (**Настройки ▸ Конфиденциальность и безопасность ▸ Аналитика и улучшения ▸ Данные аналитики**).

Частые проблемы сборки:

| Симптом | Причина и решение |
|---|---|
| `xcodegen: command not found` | установить XcodeGen: `brew install xcodegen` |
| `no iPhone simulator is installed` | скачать среду iOS Simulator в **Xcode ▸ Settings ▸ Platforms** |
| `Undefined symbols … _arca_…` | собрать фреймворк: `bash tools/ios/build-xcframework.sh` |
| `redefinition of module 'ArcaCore'` | в `ArcaCore.xcframework` попал `module.modulemap`; пересобрать скриптом `build-xcframework.sh` |
| `Signing for "Arca" requires a development team` | указать Team у цели `Arca` в Xcode |
| Приложение сразу закрывается на iPhone | проверить «Режим разработчика», доверие сертификату и `.ips`-отчёт |
| Путь содержит пробелы | перенести репозиторий в каталог без пробелов перед запуском `check-ios.sh` |
