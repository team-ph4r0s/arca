# Интеграция Arca с Pharos Suite

Документ описывает архитектуру передачи вложений и документов из приложений экосистемы Pharos Suite в изолированный офлайн-просмотрщик Arca (`org.arca.viewer`), модель защиты MMS/SMS-медиаконтейнеров, контракт каталога и обновлений `PharosSuite`, а также особенности реализации на iOS.

## 1. Архитектура передачи файлов (Android)

Приложения `PharosMessages`, `PharosFiles` и `PharosNotes` открывают потенциально недоверенные вложения и файлы через единый мост `ArcaSafeOpener` (`team.pharos.interop.ArcaSafeOpener`):

```text
PharosMessages (cacheDir/mms_handoff/<uuid>.<ext>) ─┐
PharosFiles (content://)                            ├─> ArcaSafeOpener.openInArca(...)
PharosNotes (content://)                            ┘           │
                                                                ├─ 1. Проверка подписи org.arca.viewer
                                                                │     (ровно 1 сертификат == ARCA_OFFICIAL_CERT_SHA256)
                                                                ├─ 2. Явный Intent ACTION_SEND (без createChooser)
                                                                │     package = "org.arca.viewer"
                                                                │     type = sanitized MIME (или "*/*")
                                                                │     EXTRA_STREAM = content:// URI
                                                                │     ClipData.newRawUri(safeLabel, contentUri)
                                                                │     flags = FLAG_GRANT_READ_URI_PERMISSION | FLAG_ACTIVITY_NEW_TASK
                                                                ▼
                                                    org.arca.viewer.MainActivity.handleIntent(...)
```

Ключевые детали реализации:

- **Подготовка MMS/SMS-вложений (`PharosMessages`).** В `SmsRepository.stageMmsAttachmentForHandoff` (`app-messages/.../data/SmsRepository.kt`) часть MMS читается из `content://mms/part/<partId>` и сохраняется во временный каталог `cacheDir/mms_handoff/` под случайным именем `<UUID>.<safeExt>`. Перед записью проверяются канонический путь (строго внутри `mms_handoff/`), отсутствие символических ссылок и ограничение размера `MAX_MMS_HANDOFF_BYTES` (32 МиБ). Устаревшие файлы очищаются методом `sweepMmsHandoffCache` (`DEFAULT_HANDOFF_MAX_AGE_MS = 300_000` мс — 5 минут).
- **Передача из `PharosFiles` и `PharosNotes`.** Оба приложения передают существующий `content://` URI и очищенное отображаемое имя в `ArcaSafeOpener.openInArca` (`app-files/.../ui/PharosFilesNav.kt`, `app-notes/.../ui/NoteEditorScreen.kt`).
- **Очистка полей Intent.** `ArcaSafeOpener.buildArcaSendIntent` отвергает любой URI со схемой, отличной от `content`, или пустым `authority`, нормализует MIME-тип по шаблону `type/subtype` (до 128 символов, без управляющих и bidi-символов; иначе `*/*`), обрезает `displayName` до 256 символов и никогда не вызывает `Intent.createChooser`.
- **Устойчивый приём в Arca.** `MainActivity.handleIntent` (`android/app/src/main/java/org/arca/viewer/MainActivity.java:677-732`) принимает `ACTION_VIEW` и `ACTION_SEND`. Для `ACTION_SEND` URI извлекается через типобезопасный `Compat.parcelableExtra(intent, Intent.EXTRA_STREAM, Uri.class)` (отказ от десериализации произвольных объектов на API 33+), а при отсутствии `EXTRA_STREAM` используется резервное чтение из `intent.getClipData().getItemAt(0).getUri()`.

## 2. Границы изоляции и отказ от лишних поверхностей атаки

| Механизм | Реализация в коде | Зачем это нужно |
| --- | --- | --- |
| Отказ от `file://` | `AndroidManifest.xml:78,144,209` (`<data android:scheme="content" />`) и `MainActivity.java:725-728` | `MainActivity` экспортируется для приёма файлов от других приложений. Прямой путь `file://` допускает подмену файла между проверкой и открытием (TOCTOU) и обращение к внутреннему хранилищу Arca. |
| Отсутствие `BROWSABLE` | `AndroidManifest.xml:75-276` | Веб-страницы не могут напрямую запускать просмотрщик по ссылкам и инициировать разбор документа без участия пользователя. |
| Ноль разрешений ОС (`uses-permission=0`) | `AndroidManifest.xml:5-10` (отсутствуют все теги `<uses-permission>`, включая `INTERNET`) | У вредоносного документа нет сетевого канала для эксфильтрации данных или загрузки внешнего содержимого. Присутствие любых разрешений блокируется при сборке (`build-apk.sh` и `arca-devtools check-resources`). |
| `isolatedProcess` (Wall 0) | `AndroidManifest.xml:285-289` (`.SandboxService`, `android:isolatedProcess="true"`, `android:useAppZygote="true"`, `android:exported="false"`) | Каждый документ разбирается в отдельном неэкспортируемом процессе с одноразовым UID в домене SELinux `isolated_app`, системным seccomp-фильтром и без доступа к хранилищу приложения и сети. |
| Интерпретатор Wasm без импортов | `crates/arca-sandbox/src/lib.rs:7-25,746-747` (`wasmi`) | Гостевые модули выполняются интерпретатором `wasmi` в одноразовом `wasmi::Store`. Любой модуль с объявленными импортами отклоняется до инстанцирования (`SandboxError::ForbiddenImport`), а линейная память ограничена `ResourceLimiter`. |

Дополнительная защита в манифесте: `allowBackup="false"`, `fullBackupContent="false"`, `usesCleartextTraffic="false"`, `extractNativeLibs="false"`, `allowNativeHeapPointerTagging="true"`, `memtagMode="sync"`.

## 3. Защита MMS/SMS-медиафайлов и вложений (v1.0.0)

Все форматы определяются строго по содержимому (магическим байтам и структуре), имя файла и расширение при классификации не используются (`crates/arca-xray/src/format.rs:306-392`, `crates/arca-xray/src/lib.rs:412-444`).

| Категория | Форматы и реализация | Проверки безопасности и ограничения |
| --- | --- | --- |
| Растровые изображения | PNG, JPEG, GIF, BMP, WebP, TIFF (`crates/arca-image/src/lib.rs:56-72`, `crates/arca-xray/src/image.rs:20-197`) | Чтение заголовков и метаданных без полного декодирования в `arca-xray`; выявление GPS-координат (`ImageGpsLocation`), данных камеры/автора/серийного номера (`ImageCameraIdentity`), встроенных миниатюр (`ImageEmbeddedThumbnail`), XMP/ICC/комментариев/скрытых кадров анимации (`ImageHiddenMetadata`, `ImageHiddenFrames`), неучтённых байтов (`TrailingData`). Проверка хвоста после конца изображения на полиглоты: ZIP, PDF, MZ/ELF, `dex\n`/`dey\n`, RAR/7z, OLE2, RTF, скрипты (`PolyglotFile`). |
| SMIL-презентации | XML с корневым элементом `smil` (`crates/arca-xray/src/mms_text.rs:64-320`, `crates/arca-xray/src/xmlwalk.rs:259-260`) | Внутренние ссылки `cid:` и якоря `#` разрешены. Внешние и опасные URI (`http://`, `https://`, `file://`, UNC, скриптовые схемы `javascript:`/`vbscript:`/`livescript:`/`mocha:`) фиксируются как внешние/опасные. Элементы `<script>`, `<foreignobject>`, `<iframe>`, `<object>`, `<embed>`, `<applet>`, обработчики `on*` и анимации `attributeName`, нацеленные на `href`/`src`/`action`/`formaction`/`on*`, отмечаются как `HtmlActiveContent`. `DOCTYPE` и неопределённые сущности блокируются с `XmlEntityAttack`. Bidi-символы помечаются как `BidiOverride`. Активные `data:` URI блокируются; base64 `data:` URI декодируются с лимитами (до 4 МиБ на вложение, до 64 вложений) и сканируются рекурсивно. |
| vCard и iCalendar | `BEGIN:VCARD` (RFC 6350/2426), `BEGIN:VCALENDAR` (RFC 5545) (`crates/arca-xray/src/mms_dir.rs:27-437`, `crates/arca-xray/src/url.rs:11,149`) | Разворачивание перенесённых строк (folding) в жёстких лимитах (`MAX_UNFOLDED_LINES = 16_384`, `MAX_LINE_BYTES = 6 МиБ`, `MAX_TOTAL_UNFOLDED_BYTES = 32 МиБ`). Проверка URI-полей и параметров (`ALTREP`, `DIR`, `LINK`, `PHOTO`, `LOGO`, `IMAGE`, `SOUND`, `KEY`, `ATTACH`, `URL`, `X-*`): `cid:`, `mailto:`, `tel:`, `sms:`, `geo:` игнорируются; `file:` и скриптовые схемы помечаются как `DangerousProtocolUri`; `ms-msdt:` и другие опасные/сетевые схемы классифицируются через `url::classify` и записываются как внешние ссылки. Свойства расширений Outlook (`X-MS-OLK-*`) помечаются как `HtmlActiveContent`. Поля `PHOTO`/`LOGO`/`SOUND`/`KEY`/`ATTACH`/`IMAGE` с base64 (и `data:` URI) декодируются через `decode_base64_bounded` (общий бюджет распаковки, лимит 4 МиБ на полезную нагрузку, до 64 вложений) и передаются во вложенное сканирование (включая обнаружение вложенных `dex\n`/`dey\n`). `NOTE`/`DESCRIPTION`/`X-ALT-DESC` проверяются на разметку; bidi-символы (в том числе после `QUOTED-PRINTABLE`) помечаются как `BidiOverride`. |
| Бинарные медиаконтейнеры и WAP MMS PDU | ISOBMFF (MP4, 3GP, 3G2, M4A, M4V, QT, HEIC/HEIF, AVIF), AMR/AMR-WB, WAV, OGG, MP3 (ID3v2), Matroska/WebM, WAP MMS PDU (`crates/arca-xray/src/mms_media.rs:23-515`) | Инспекция структуры без декодирования аудио/видеопотоков (`MAX_BOXES = 8_192`, `MAX_DEPTH = 16`, `MAX_META_SCAN = 64 KiB`). ISOBMFF: GPS-боксы `©xyz`/`loci` (`ImageGpsLocation`), `XMP_`/`Exif`/XMP UUID/`meta`/`udta` (`ImageHiddenMetadata`) с поиском `<script`, `javascript:`, `http://`, `https://`, `smb://`, защита от усечённых/переполненных боксов и полиглотов в хвосте. AMR/AMR-WB: распознаются заголовки `#!AMR\n`, `#!AMR\r\n`, `#!AMR_MC1.0*`, `#!AMR-WB*`; в `format.rs:379` добавлено исключение `!mms_media::is_amr_header(data)`, устраняющее ложное срабатывание детектора скриптов `#!`; разбор кадров ограничен `MAX_AMR_FRAMES = 200_000`. WAV: проверка длины RIFF и чанков `LIST/INFO`, `id3 `, `ID3 `, `bext`, `iXML`, `_PMX`. OGG: проверка версии 0, таблицы сегментов и маркеров. MP3: проверка synchsafe-размера ID3v2 и сканирование маркеров тега. Matroska/WebM (EBML): проверка `Tags` (`0x1254C367`) и пометка непроверенных `Attachments` (`0x1941A469`) как `ScanLimitReached`. WAP MMS PDU (`0x8C`, второй байт `0x80..=0x84`): сканирование первых 64 KiB на активные и внешние маркеры. |
| Маскировка APK и DEX | Сырой DEX/DEY и ZIP с членами APK (`crates/arca-xray/src/format.rs:376-378`, `crates/arca-xray/src/lib.rs:491-500,564-579`, `crates/arca-xray/src/mms_text.rs:338-363`) | Файлы с сигнатурой `dex\n` или `dey\n` классифицируются как `Android Dalvik executable (DEX)` и отклоняются на верхнем уровне с `DisguisedExecutable` (внутри base64 — `EmbeddedExecutable`). Любой ZIP-архив (не OPC/ODF), содержащий `AndroidManifest.xml` или `classes.dex`/`classes<N>.dex`, отклоняется на верхнем уровне как `DisguisedExecutable` (во вложенных контейнерах — `EmbeddedExecutable`). |

## 4. Контракт хаба и обновлятора `PharosSuite`

Каталог `SuiteCatalog.ARCA` (`app-suite/.../catalog/SuiteCatalog.kt:120-144`) определяет Arca как офлайн-приложение (`supportsOfflineEdition = true`, `supportsStandardEdition = false`):

- **Deep link и резервная ссылка.** `ArcaSafeOpener.openInstallArcaInSuite` открывает `pharos-suite://app/arca` напрямую в пакете `team.pharos.suite`; если хаб не установлен, выполняется переход на `https://github.com/team-ph4r0s/arca/releases`.
- **Имя файла релиза.** Для Arca допускаются только APK-ассеты, соответствующие шаблону `^arca-[0-9]+\.[0-9]+\.[0-9]+\.apk$` (`SuiteCatalog.kt:24,63-65`).
- **Закреплённый отпечаток сертификата.** В `ArcaSafeOpener.ARCA_OFFICIAL_CERT_SHA256` и `SuiteCatalog.ARCA_OFFICIAL_CERT_SHA256` зафиксирован SHA-256 сертификата подписи:
  - hex: `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`
  - formatted: `3B:3B:81:9D:EA:6A:02:FF:DE:A0:5A:C7:CE:53:DF:9B:2B:DF:00:4D:AC:30:82:C0:48:55:73:83:CF:AF:73:7E`
- **Проверка контрольной суммы (`SHA256SUMS.txt` / `.apk.sha256`).** `SuiteAppEntry.resolveChecksumsAsset` (`SuiteCatalog.kt:72-87`) ищет общий `SHA256SUMS.txt`, а при его отсутствии — sidecar-файл `<apkName>.sha256`. `ApkIntegrityVerifier.verifyApk` (`app-suite/.../security/ApkIntegrityVerifier.kt:118-132`) сверяет SHA-256 скачанного APK с ожидаемым значением в постоянное время (`Sha256SumsParser.matchesConstantTime`).
- **Политика fail-closed при установке и запуске.**
  - Проверка имени пакета: строго `org.arca.viewer` (`PACKAGE_MISMATCH`).
  - Единственный подписант: отсутствие подписи (`SIGNATURE_MISMATCH`) или более одного сертификата (`MULTI_SIGNER_REJECTED`, а в `ArcaSafeOpener` — `hasMultipleSigners()` и `signerDigestsSha256.size != 1`) ведут к отказу.
  - Сверка отпечатка сертификата в постоянное время (`MessageDigest.isEqual`).
  - Защита от отката версии (`DOWNGRADE_REJECTED`).
  - Обязательное отсутствие `android.permission.INTERNET` для офлайн-редакции (`OFFLINE_HAS_INTERNET`, `ApkIntegrityVerifier.kt:84-88`).

## 5. Замечание по платформе iOS

Расширение публикации на iOS (`app/ShareExtension/ShareViewController.swift`, `app/ShareExtension/Info.plist`) повторяет те же принципы изоляции:

- Принимает только один локальный файл, изображение или видео (`NSExtensionActivationSupportsFileWithMaxCount = 1`, `NSExtensionActivationSupportsImageWithMaxCount = 1`, `NSExtensionActivationSupportsMovieWithMaxCount = 1`, `NSExtensionActivationSupportsText = false`, `NSExtensionActivationSupportsWebURLWithMaxCount = 0`). Веб-ссылки явно отклоняются (`unsupportedWebLink`).
- Загружает переданный объект через `provider.loadFileRepresentation(forTypeIdentifier:)` (`ShareViewController.swift:209`).
- Копирует поток блоками по 64 KiB с жёстким лимитом `ShareLimits.maxInputBytes = 256 MiB` (`ShareViewController.swift:8,69-101`), проверяя, что источник является обычным непустым файлом (`FileAttributeType.typeRegular`).
- Создаёт временный файл с правами `0o600` и классом защиты `FileProtectionType.complete` (`ShareViewController.swift:75-78`), после чего передаёт его в контейнер App Group (`group.org.arca.viewer`) через схему `arca://open?id=<uuid>&file=<sanitized>` или удаляет при отмене/ошибке.
- Сетевые API (`URLSession`, `NSURLConnection`, `CFNetwork`, `NWConnection`) в расширении отсутствуют.
