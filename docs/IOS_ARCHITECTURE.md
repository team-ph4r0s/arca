<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# Архитектура iOS-клиента Arca

Документ описывает фактическое устройство клиента **Arca для iOS / iPadOS** в каталоге `app/` (версия пакета и приложения `1.0.0`, минимальная цель — iOS 16.0, Swift 5.9, Xcode 15.4+). Сборка и автоматические проверки выполняются на macOS через `tools/ios/` и рабочий процесс `.github/workflows/ios.yml` на раннере `macos-15`.

Инструкция по сборке и проверке: [`docs/IOS_TESTING.md`](IOS_TESTING.md).

---

## 1. Структура каталога `app/`

Проект разделён на тонкую оболочку приложения, Swift-пакет `ArcaKit` (с C-модулем `ArcaCore`), расширение Share Extension и тестовые наборы:

```text
app/
├── Package.swift                  # SwiftPM-пакет ArcaKit (iOS 16+, macOS 13+)
├── project.yml                    # Спецификация XcodeGen (генерирует app/Xcode/Arca.xcodeproj)
├── README.md
├── App/
│   ├── Sources/ArcaAppMain.swift  # Тонкая точка входа @main -> ArcaScene()
│   └── Resources/
│       ├── Assets.xcassets/
│       │   ├── AppIcon.appiconset/AppIcon-1024.png
│       │   └── AccentColor.colorset/Contents.json
│       ├── PrivacyInfo.xcprivacy  # Манифест конфиденциальности Apple
│       └── THIRD_PARTY_NOTICES.txt
├── Sources/
│   ├── ArcaCore/                  # Clang-модуль поверх libarca_ffi.a
│   │   ├── arca_core.c
│   │   └── include/
│   │       ├── arca.h             # C-заголовок ядра (ARCA_ABI_VERSION = 10)
│   │       └── module.modulemap
│   └── ArcaKit/                   # Основная библиотека клиента (Swift / SwiftUI)
│       ├── ArcaApp.swift          # ArcaScene, privacyVeil, onOpenURL, trimMemory
│       ├── ArcaConstants.swift
│       ├── ArcaEngine.swift       # actor ArcaEngine, DocumentSession, PreviewSession
│       ├── ArcaError.swift
│       ├── Stats.swift            # ArcaStats, ArcaReminderRules, SupportReminderSetting
│       ├── Core/
│       │   ├── BookmarksStore.swift
│       │   ├── DocOutline.swift
│       │   └── DocSearch.swift
│       ├── Localization/ArcaStrings.swift
│       ├── Models/                # Report, Preview, PageDrawing, Diagnostics, Patron и др.
│       ├── Resources/
│       │   ├── en.lproj/Localizable.strings
│       │   └── ru.lproj/Localizable.strings
│       ├── Security/
│       │   ├── PatronStore.swift  # 36-байтовая запись в device-only Keychain
│       │   └── SafeClipboard.swift
│       └── UI/
│           ├── DesignSystem/      # Theme.swift, Glyphs.swift, Haptics.swift
│           ├── State/AppState.swift
│           └── Views/             # RootView, DocumentViewer, PageCanvasRenderer, ImageViewer,
│                                  # DiagnosticsView, XRayReportView, SanitizeSheet, SettingsView и др.
├── ShareExtension/
│   ├── Info.plist                 # Ручные правила NSExtensionActivationRule
│   └── ShareViewController.swift  # Ограниченное потоковое копирование входящих файлов
├── Tests/ArcaKitTests/            # Модульные и интеграционные тесты XCTest
└── UITests/ArcaUITests.swift      # Сквозные тесты интерфейса и аудит доступности XCUITest
```

Файлы `.xcodeproj` в репозиторий не коммитятся: `tools/ios/build-app.sh` генерирует `app/Xcode/Arca.xcodeproj` из `app/project.yml` с форматом проекта `xcode15_3`. Приложение имеет bundle identifier `org.arca.viewer`, расширение — `org.arca.viewer.ShareExtension`, UI-тесты — `org.arca.viewer.UITests`.

В `app/project.yml` зарегистрированы типы документов `CFBundleDocumentTypes` со значением `LSHandlerRank: Alternate` (PDF, OOXML, OLE, OpenDocument, RTF/текст/CSV/TSV/Markdown, сообщения электронной почты, изображения, vCard/iCalendar, мультимедиа и резервный тип `public.data`), а также `LSSupportsOpeningDocumentsInPlace: true` и `ITSAppUsesNonExemptEncryption: false`. Определение формата всегда выполняет ядро по содержимому файла, а не по расширению.

---

## 2. Базовые инварианты и границы изоляции

1. **Отсутствие сетевых API и телеметрии.** В исходниках `app/Sources`, `app/App` и `app/ShareExtension` запрещены сетевые и трекинговые API (`URLSession`, `NWConnection`, `NWPathMonitor`, `NWEndpoint`, `CFNetwork`, `CFSocket`, `WKWebView`, `SFSafariViewController`, `ASWebAuthenticationSession`, `AdSupport`, `AppTrackingTransparency`, `ASIdentifierManager`, `Firebase`, `Crashlytics`, `Sentry`, `Amplitude`, `Mixpanel`, `import Network`, `import WebKit`, `import SafariServices`). Инвариант проверяется автоматически в `tools/ios/check-ios.sh`.
2. **Исполнение парсеров только в `wasmi`.** Все форматы документов и изображений разбираются внутри WebAssembly-модуля без JIT, что совместимо с политикой Apple W^X. Встроенный гостевой модуль проверяется по SHA-256 при предзагрузке (`arca_preload_guest`) и при каждом запуске.
3. **Защита от перенаправления путей.** `ArcaEngine.openDocument(at:)` работает в паре `startAccessingSecurityScopedResource()` / `defer { stopAccessingSecurityScopedResource() }`, читает через `NSFileCoordinator`, открывает файл с `O_RDONLY | O_NOFOLLOW | O_CLOEXEC`, проверяет `fstat` (`S_IFREG`) на уже открытом дескрипторе и передаёт владение дескриптором ядру через `arca_doc_read_fd`.
4. **Зануление нативных буферов.** Каждый буфер `ArcaBuffer`, возвращаемый из Rust, копируется в память Swift и немедленно освобождается через `arca_buffer_free`, который выполняет затирание памяти (`zeroize`) перед освобождением.
5. **Отказ от системного WebView.** Предпросмотр строится на нативных представлениях SwiftUI (`Text`, `Grid`, `Canvas`) и CoreGraphics (`CGImage`), без конвертации документов в HTML/DOM.
6. **Собственные векторные глифы.** Интерфейс использует глифы из `ArcaKit/UI/DesignSystem/Glyphs.swift` без сторонних иконочных шрифтов и библиотек.
7. **Защищённый буфер обмена (`SafeClipboard`).** На iOS копирование выполняется с параметрами `.localOnly: true` (без синхронизации через Universal Clipboard / iCloud) и автоматическим сроком жизни `.expirationDate` (по умолчанию 120 секунд).
8. **Скрытие содержимого в переключателе приложений.** В `ArcaScene` при `scenePhase != .active` и включённом `state.screenProtection` поверх дерева представлений показывается экран-завеса `privacyVeil`. По уведомлению `UIApplication.didReceiveMemoryWarningNotification` вызывается `state.trimMemory()`.

---

## 3. Мост `ArcaCore`, ABI 10 и `ArcaCore.xcframework`

C-интерфейс описан в `app/Sources/ArcaCore/include/arca.h` и экспортируется модулем `app/Sources/ArcaCore/include/module.modulemap`.

- **Версия ABI:** `#define ARCA_ABI_VERSION 10`. При инициализации `ArcaEngine.initialize(limits:)` вызывает `arca_abi_version()` и отказывается запускаться (`ArcaError.fault`), если библиотека собрана под другой ABI.
- **Основные структуры и вызовы:**
  - `typedef struct ArcaBuffer { uint8_t *data; size_t len; } ArcaBuffer;`
  - `arca_buffer_free(ArcaBuffer buf)` — освобождает и обнуляет память, выделенную в Rust.
  - `arca_init(max_input_mib, max_memory_mib, scan_secs, preview_secs)` — однократная инициализация ядра (значения по умолчанию в `EngineLimits`: 256 МиБ вход, 768 МиБ линейная память гостя, 120 с на сканирование, 300 с на предпросмотр).
  - `arca_doc_new(max_bytes)`, `arca_doc_append`, `arca_doc_read_fd(doc, fd)` — передача документа по непрозрачному положительному `int64_t` дескриптору; ошибки возвращаются отрицательным `-status`.
  - `ARCA_OP_SCAN (1)`, `ARCA_OP_SANITIZE (2)`, `ARCA_OP_PREVIEW (3)`, `ARCA_OP_RENDER (4)`, `ARCA_OP_IMAGE (5)`.
  - Коды состояния `ArcaStatus` от `ARCA_STATUS_OK (0)` до `ARCA_STATUS_DECRYPTED_COPY_REFUSED (15)` (включая `ARCA_STATUS_BAD_HANDLE (10)`, `ARCA_STATUS_ENCRYPTED (6)` и `ARCA_STATUS_WRONG_PASSWORD (14)`).
- **Сборка `ArcaCore.xcframework`.** Скрипт `tools/ios/build-xcframework.sh` собирает `libarca_ffi.a` в режиме `--release --locked` для `aarch64-apple-ios` (устройства) и объединяет через `lipo` срезы `aarch64-apple-ios-sim` и `x86_64-apple-ios` (симуляторы Apple Silicon и Intel). В заголовки фреймворка копируется только `include/arca.h` — без `module.modulemap`, чтобы Clang-модуль `ArcaCore` определялся ровно один раз пакетом SwiftPM. После сборки скрипт проверяет наличие точек входа `arca_init`, `arca_doc_new`, `arca_run`, `arca_buffer_free`, `arca_about` с помощью `llvm-nm` из тулчейна Rust. Готовый архив кладётся в `target/ArcaCore.xcframework` и копируется в `app/Frameworks/ArcaCore.xcframework`.

---

## 4. `ArcaKit`: состояние, темы, локальная статистика и просмотрщики

### 4.1. Жизненный цикл сессий и конкурентность

- `actor ArcaEngine` сериализует доступ к инициализации и запускам ядра. Выполнение задач и извлечение порций предпросмотра выносятся с `@MainActor` через `Task.detached`.
- `DocumentSession` и `PreviewSession` оборачивают нативные дескрипторы `int64_t` с потокобезопасной блокировкой `OSAllocatedUnfairLock` и освобождают ресурсы как при явном `close()`, так и в `deinit` (RAII).
- `AppState` (`@MainActor ObservableObject`) хранит текущий экран (`AppScreen`), выбранный режим и палитры темы, язык интерфейса (`AppLanguage`: `system`, `russian`, `english`), масштаб текста (`0.6...3.0`), настройки `autoImages`, `revealHidden`, `screenProtection`, `statsEnabled`, а также диагностические показатели последнего запуска (`lastRun`).

### 4.2. `ThemeMode` и четыре палитры

Вместо прежнего раздельного списка тем клиент использует модель, единую с Android-версией (`Theme.java`):

- `ThemeMode` (`AppState.swift`): `system` (следует системной теме через `preferredColorScheme == nil`), `light` и `dark`.
- `ArcaTheme` (`UI/DesignSystem/Theme.swift`): четыре палитры — две светлые и две тёмные:

| Палитра | Режим | Фон (`bg`) | Поверхность (`surface`) | Текст (`text`) | Акцент (`accent`) |
|---|---|---|---|---|---|
| `Light` | светлый | `#F7F8F9` | `#FFFFFF` | `#11181C` | `#0B6B63` |
| `Paper` | светлый | `#F5F0E6` | `#FBF8F1` | `#1F1D1A` | `#0B5D56` |
| `Dark` | тёмный | `#111518` | `#191F24` | `#EDF2F4` | `#4FD1C5` |
| `OLED` | тёмный | `#000000` | `#0E1215` | `#F1F5F7` | `#4FD1C5` |

Цвета вердиктов (`safeColor`, `warnColor`, `dangerColor`, `unknownColor`) адаптируются к светлости палитры. `AccentColor` в каталоге ресурсов `app/App/Resources/Assets.xcassets/AccentColor.colorset/Contents.json` задаёт `#0B6B63` для светлого оформления и `#4FD1C5` для тёмного.

### 4.3. `PatronStore` и `ArcaStats` (по умолчанию включены, device-only Keychain)

- Локальный счётчик «Паспорта» **включён по умолчанию** (`arca.stats.enabled` в `UserDefaults`, значение при отсутствии ключа — `true`). Пользователь может выключить его или сбросить в настройках; при выключении все накопленные данные немедленно удаляются.
- `actor PatronStore` хранит 36-байтовую бинарную запись (`arca_passport_update`), а `ArcaStats` — непрозрачный блок счётчиков размером не более 1024 байт (`arca_stats_record_scan`, `arca_stats_record_event`, `arca_stats_summary`, `arca_stats_passport`) без имён файлов и временных меток.
- Основное хранилище для стандартного профиля — **device-only Keychain**: `kSecClassGenericPassword`, `kSecAttrSynchronizable = false`, `kSecAttrAccessible = kSecAttrAccessibleWhenUnlockedThisDeviceOnly` (сервисы `org.arca.viewer.patron` и `org.arca.viewer.stats`). Данные не попадают в резервные копии и iCloud Keychain.
- Если Keychain недоступен, `PatronStore` использует резервный файл в `Application Support/Arca/patron_record.bin` с флагами `.atomic`, `.completeFileProtection` и `isExcludedFromBackup = true` (при следующем успешном чтении, когда Keychain доступен, запись переносится в Keychain, а файл удаляется). Вспомогательные правила еженедельных напоминаний (`ArcaReminderRules`, `SupportReminderSetting`) вызывают чистую логику из Rust.

### 4.4. Модульный просмотрщик документов (`DocumentViewer`)

`DocumentViewer` координирует чтение содержимого, фильтрацию, навигацию и переход к постраничному виду:

- Загрузка элементов выполняется порциями (`batchSize = 64`, автозагрузка до `maxAutoItemsPerSection = 10_000` элементов на секцию) через `PreviewSession.loadItems`.
- **`actor DocSearch`** (`Core/DocSearch.swift`): регистро- и диакритиконезависимый поиск по всем типам элементов (`paragraph`, `tableRow`, `gridRow`, `image`), поддерживает отмену задач, ограничивает запрос `maxQueryLength = 200`, сниппет `maxSnippetLength = 120` и число совпадений (`maxHits = 500` по умолчанию).
- **`actor DocOutline`** (`Core/DocOutline.swift`): извлекает оглавление по стилям `Title` и `Heading1`…`Heading6`, отбрасывает пустые заголовки, обрезает строку до `maxTitleLength = 120` и собирает не более `maxEntries = 2_000` записей.
- **`struct BookmarksStore`** (`Core/BookmarksStore.swift`): закладки внутри открытого документа хранятся **только в оперативной памяти** и никогда не записываются на диск (ограничение длины подписи — `maxLabelLength = 80`).

### 4.5. Отрисовка страниц (`PageCanvasRenderer`)

`PageCanvasRenderer` (`UI/Views/PageCanvasRenderer.swift`) рисует примитивы `PageDrawing` в SwiftUI `GraphicsContext` с предварительной санитизацией всех значений из гостевой песочницы:

- `normalizedDash` отбрасывает нефинитные и отрицательные значения, возвращает пустой массив при сумме `<= 0` или длине `< 2` и удваивает массивы нечётной длины.
- `toneColor` применяет инверсию тонов для тёмных палитр (`DocumentColors.invertTone`), сохраняя альфа-канал.
- `safeGradientStops` зажимает смещения стопов в `0...1` и обеспечивает неубывающий порядок.
- `hitTestImage` выполняет обратное аффинное преобразование матрицы `[a, b, c, d, e, f]`, отсекает вырожденные матрицы (`abs(det) <= 1e-12`) и идентификаторы изображений вне `0..<Int32.max`.
- Глубина стека графического состояния ограничена `maxSaveDepth = 512`.

### 4.6. Просмотрщик изображений (`ImageViewer`)

`ImageViewer` (`UI/Views/ImageViewer.swift`) открывает растр, предварительно декодированный песочницей в premultiplied RGBA, через `CGImage` без обращения к системным декодерам форматов ImageIO:

- фиксированная тёмная поверхность (`#0E1215` / `#171D22`);
- жесты масштабирования (`1.0x…8.0x`), панорамирования и двойного нажатия (`2.5x`) с учётом `accessibilityReduceMotion`;
- шахматная подложка для изображений с альфа-каналом;
- панель сведений о формате, размерах, обработке и скрытых частях/EXIF-метаданных (копируется через `SafeClipboard`).

### 4.7. Диагностика (`DiagnosticsView`)

`DiagnosticsView` (`UI/Views/DiagnosticsView.swift`) отображает сведения о движке (`EngineFacts`: версия приложения, версия движка и песочницы, ABI, платформа, SHA-256 гостевого модуля, режим изоляции, сетевые разрешения, лимиты входа и памяти), позволяет скопировать текстовый отчёт через `SafeClipboard` и запускает встроенную **8-шаговую самопроверку**:

1. `guest_integrity` — целостность модуля песочницы;
2. `ooxml_tracker_scan` — поиск скрытых трекеров (OOXML);
3. `pdf_active_neutralize` — блокировка активного содержимого (PDF);
4. `disguised_exec_reject` — отклонение замаскированного исполняемого файла;
5. `mms_media_inspect` — проверка MMS и метаданных медиа;
6. `preview_extract` — безопасное извлечение текста;
7. `sanitize_verify` — сборка и повторная проверка стерильной копии;
8. `isolation_cleanup` — изоляция и очистка песочницы.

---

## 5. Ресурсы приложения (`app/App/Resources/`)

- `Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png` — иконка приложения 1024×1024.
- `Assets.xcassets/AccentColor.colorset/Contents.json` — системный акцент `#0B6B63` (светлый) / `#4FD1C5` (тёмный).
- `PrivacyInfo.xcprivacy`:
  - `NSPrivacyTracking = false`;
  - `NSPrivacyTrackingDomains = []`;
  - `NSPrivacyCollectedDataTypes = []`;
  - `NSPrivacyAccessedAPITypes`: `NSPrivacyAccessedAPICategoryUserDefaults` (причина `CA92.1`) и `NSPrivacyAccessedAPICategoryFileTimestamp` (причина `C617.1`).
- `THIRD_PARTY_NOTICES.txt` — уведомления о лицензиях сторонних компонентов.

Присутствие всех обязательных файлов проверяется как до сборки (`tools/ios/check-ios.sh`), так и внутри готового `.ipa` в CI (`.github/workflows/ios.yml`).

---

## 6. Расширение `app/ShareExtension/`

`ArcaShareExtension` (тип `app-extension`, `APPLICATION_EXTENSION_API_ONLY = YES`) принимает один файл, изображение или видео из системного меню «Поделиться»:

- `app/ShareExtension/Info.plist` задаётся вручную (без секции `info:` в `project.yml`, чтобы XcodeGen не перезаписал правила): включены `NSExtensionActivationSupportsFileWithMaxCount = 1`, `NSExtensionActivationSupportsImageWithMaxCount = 1`, `NSExtensionActivationSupportsMovieWithMaxCount = 1`; явно запрещены текст (`false`) и веб-ссылки (`0`).
- `ShareViewController.swift` запрашивает вложение через `NSItemProvider.loadFileRepresentation(forTypeIdentifier:)`, отклоняет веб-URL, очищает имя файла (`sanitizeFileName`, не более 120 символов, без управляющих символов и разделителей пути).
- `ShareFileHelper.copyBounded` проверяет, что источник — обычный файл (`FileAttributeType.typeRegular`), копирует его **потоково** блоками по `64 КиБ` с жёстким лимитом **`256 МиБ`** (`ShareLimits.maxInputBytes`), отвергает пустые файлы, задаёт права `0o600` и на iOS выставляет `FileProtectionType.complete`. При ошибке или отмене временный файл удаляется.
- Расширение не использует сетевые API (каталог `app/ShareExtension` включён в автоматическую проверку `check-ios.sh`).
- **Текущее ограничение передачи в основное приложение.** Код предусматривает опциональную передачу через App Group `group.org.arca.viewer` и URL `arca://open?id=...&file=...`. В неподписанных сборках CI и стандартном `app/project.yml` entitlement App Group не задан (чтобы `CODE_SIGNING_ALLOWED=NO` проходил без профиля подписи), поэтому `containerURL(forSecurityApplicationGroupIdentifier:)` возвращает `nil`, и расширение показывает инструкцию сохранить файл в «Файлы» и выбрать «Открыть в Arca». В основном приложении `ArcaScene.onOpenURL` сейчас напрямую передаёт полученный URL в `state.openDocument(from:)` — для автоматической передачи через App Group потребуется добавить entitlement в подписанную сборку и обработчик схемы `arca://`.

---

## 7. Честное сравнение с Android-клиентом

| Аспект | iOS (`app/`) | Android (`android/`) |
|---|---|---|
| Изоляция песочницы | `wasmi` выполняется **в процессе приложения** (Wall 0 на уровне ОС недоступен сторонним приложениям iOS). Граница — Wasm с нулевыми импортами, лимитами памяти/топлива и проверками указателей в C-ABI. | Интерпретатор `wasmi` дополнительно вынесен в отдельный процесс с `isolatedProcess` (Wall 0: ограничение прав и изоляция адресного пространства средствами Android). |
| Мост к Rust | Статическая библиотека `libarca_ffi.a` в `ArcaCore.xcframework`, C-ABI (`ARCA_ABI_VERSION = 10`). | JNI-мост (`arca-jni`). |
| Динамический акцент обоев | Недоступен: в iOS нет публичного API, аналогичного Material You / Monet. Используются фиксированные палитры (`#0B6B63` / `#4FD1C5`). | Поддерживается системный динамический акцент там, где доступно платформой. |
| Защита от скриншотов | Аналога `FLAG_SECURE` в iOS нет. Реализован `privacyVeil` — скрывает содержимое только в переключателе приложений (`scenePhase != .active`). | Используется `FLAG_SECURE` (блокирует скриншоты и запись экрана). |
| Локальное хранилище «Паспорта» | Device-only Keychain (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, без синхронизации), с резервным файлом `.completeFileProtection` и исключением из бэкапа. | Приватное хранилище приложения с защитой платформы Android. |
| Приём файлов из других приложений | `CFBundleDocumentTypes` (`onOpenURL`), drag-and-drop и `ShareExtension` (полная автопередача через App Group требует подписи с entitlement). | `ACTION_VIEW` / `ACTION_SEND` и `ContentResolver` (дескриптор). |
| Зависимости и сборка | Чистый Swift/SwiftUI без CocoaPods/Carthage и сторонних SPM-пакетов. | Чистая Java (`-source 8 -target 8`), без AndroidX и Gradle. |
