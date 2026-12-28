# Политика конфиденциальности Arca / Arca Privacy Policy

Версия документа для **Arca 1.0.0** (`org.arca.viewer`, Android и iOS).
Репозиторий: [github.com/team-ph4r0s/arca](https://github.com/team-ph4r0s/arca)

Язык / Language: [Русский](#ru) | [English](#en)

---

<a id="ru"></a>
## Политика конфиденциальности (Русский)

**Содержание**

1. [Кратко о главном](#ru-summary)
2. [Отсутствие сети, телеметрии и сторонних SDK](#ru-no-network)
3. [Разрешения и системные декларации](#ru-permissions)
   - [Android](#ru-android)
   - [iOS (`PrivacyInfo.xcprivacy`)](#ru-ios)
4. [Какие данные остаются на устройстве](#ru-local-data)
   - [Настройки интерфейса и защиты](#ru-prefs)
   - [Локальный счётчик «Паспорт»](#ru-passport)
   - [Данные открытого документа](#ru-ephemeral)
5. [Как обрабатываются документы и пароли](#ru-documents)
6. [Ссылки внутри документов](#ru-links)
7. [Соответствие требованиям законов и каталогов](#ru-compliance)
   - [152-ФЗ (Российская Федерация)](#ru-152fz)
   - [RuStore](#ru-rustore)
   - [Google Play Data Safety](#ru-google-play)
   - [Apple App Store Privacy Nutrition Label](#ru-app-store)
   - [F-Droid](#ru-fdroid)
8. [Исходный код, лицензия и контакты](#ru-contact)

<a id="ru-summary"></a>
### 1. Кратко о главном

Arca — автономный просмотрщик документов с открытым исходным кодом. Приложение работает полностью локально на устройстве: оно не подключается к интернету, не собирает и не отправляет персональные или технические данные, не требует регистрации и не использует облачные сервисы, рекламу или трекеры.

<a id="ru-no-network"></a>
### 2. Отсутствие сети, телеметрии и сторонних SDK

В Arca 1.0.0 отсутствуют:

- сетевые подключения любого рода (у приложения нет серверов и бэкенда);
- аналитика, телеметрия, отчёты о сбоях и удалённое логирование;
- рекламные сети, идентификаторы отслеживания и межпрограммный трекинг;
- учётные записи, облачная синхронизация и резервное копирование на серверы разработчиков.

В Android-клиенте нет сторонних Java-зависимостей и внешних SDK. Все компоненты разбора документов работают внутри приложения на языке Rust без сетевых библиотек.

<a id="ru-permissions"></a>
### 3. Разрешения и системные декларации

<a id="ru-android"></a>
#### Android

Пакет `org.arca.viewer` запрашивает **0 разрешений ОС**: в файле `android/app/src/main/AndroidManifest.xml` нет ни одного тега `<uses-permission>`, включая `INTERNET` и доступ к общему хранилищу. Отсутствие разрешений автоматически проверяется при каждой сборке и в CI (`tools/android/build-apk.sh`, `arca-devtools check-resources`).

Дополнительно в манифесте отключены системное резервное копирование и перенос данных между устройствами:

- `android:allowBackup="false"`
- `android:fullBackupContent="false"`
- `android:usesCleartextTraffic="false"`
- `android/app/src/main/res/xml/data_extraction_rules.xml` исключает все домены (`root`, `file`, `database`, `sharedpref`, `external`) из облачного резервного копирования и переноса на другое устройство.

<a id="ru-ios"></a>
#### iOS (`PrivacyInfo.xcprivacy`)

Файл декларации конфиденциальности `app/App/Resources/PrivacyInfo.xcprivacy` фиксирует:

- `NSPrivacyTracking` = `false` (отслеживание отсутствует);
- `NSPrivacyTrackingDomains` — пустой массив;
- `NSPrivacyCollectedDataTypes` — пустой массив (данные не собираются);
- `NSPrivacyAccessedAPITypes` — указаны только две категории API с обоснованием причины:
  - `NSPrivacyAccessedAPICategoryUserDefaults`, причина `CA92.1` — чтение и запись собственных настроек приложения;
  - `NSPrivacyAccessedAPICategoryFileTimestamp`, причина `C617.1` — проверка метаданных и безопасности переданных пользователем файлов внутри контейнера приложения.

<a id="ru-local-data"></a>
### 4. Какие данные остаются на устройстве

Все данные Arca хранятся исключительно в защищённом локальном хранилище приложения на самом устройстве и не покидают его.

<a id="ru-prefs"></a>
#### Настройки интерфейса и защиты

В локальном хранилище (`SharedPreferences` на Android, `UserDefaults` на iOS) сохраняются только параметры работы приложения:

- режим темы (системная, светлая, тёмная) и выбранная палитра для светлого и тёмного режимов;
- системный акцент (Android 12+, по умолчанию выключен);
- язык интерфейса (системный, русский, английский);
- размер текста и масштаб просмотра;
- показ скрытого содержимого и автоматическая загрузка встроенных изображений (по умолчанию выключены);
- защита экрана от снимков и записи (по умолчанию включена);
- переключатель еженедельной карточки поддержки (и на Android — локальный индекс следующего сообщения и календарный день последнего показа).

<a id="ru-passport"></a>
#### Локальный счётчик «Паспорт»

Локальный счётчик «Паспорт» **включён по умолчанию** на новых установках и может быть выключен или сброшен в любой момент в разделе «Настройки».

Что хранит счётчик:

- только общие суммарные числа за всё время использования: сколько документов открыто, сколько признано чистыми, в скольких найдены трекеры или активное содержимое, сколько отклонено, сколько не удалось проверить полностью, сколько создано стерильных копий и сколько открыто изображений;
- одно целое число — локальный календарный день первого запуска приложения (используется для строки «дней с Arca» в «Паспорте» и на Android для первой спокойной недели карточки поддержки); оно не связано ни с одним документом.

Чего счётчик **не** хранит:

- дат и времени открытия отдельных документов;
- истории проверок и журнала действий;
- имён файлов, путей, содержимого документов и их контрольных сумм (хэшей).

На iOS запись счётчика помещается в локальную связку ключей устройства (Keychain) с атрибутами `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` и `kSecAttrSynchronizable = false` (без синхронизации в iCloud и без резервного копирования). Если Keychain недоступен, используется локальный файл с защитой `completeFileProtection`, исключённый из резервных копий.

На Android при запуске автоматически удаляются устаревшие ключи прежних версий приложения.

При выключении счётчика или нажатии кнопки сброса в «Настройках» все накопленные числа **немедленно удаляются** с устройства.

<a id="ru-ephemeral"></a>
#### Данные открытого документа

Закладки внутри открытого документа хранятся только в оперативной памяти и очищаются при закрытии документа. На диск они не записываются.

<a id="ru-documents"></a>
### 5. Как обрабатываются документы и пароли

Arca открывает файл **только по явному действию пользователя**:

- **Android:** выбор файла через системный проводник (`ACTION_OPEN_DOCUMENT`), открытие по «Открыть с помощью» (`ACTION_VIEW`, принимается только схема `content://`, фильтр без `BROWSABLE`) или «Поделиться» (`ACTION_SEND`, схема `content://`), в том числе при передаче вложений из приложений `PharosMessages`, `PharosFiles` и `PharosNotes`. Прямые пути `file://` отклоняются в манифесте и в коде приложения.
- **iOS:** выбор файла через системный выбор документов или расширение `ShareExtension`. Расширение принимает один локальный файл, изображение или видео (веб-ссылки отклоняются), копирует его во временный файл в контейнере App Group (`group.org.arca.viewer`) с правами доступа `0o600` и классом защиты `FileProtectionType.complete` (лимит размера — 256 МиБ) и удаляет файл при отмене или ошибке. Сетевые API в расширении отсутствуют.

Как проходит разбор:

- Все документы проверяются и разбираются внутри одноразовой WebAssembly-песочницы на базе интерпретатора `wasmi`. У гостевого модуля **нет ни одного импорта**: ему недоступны сеть, файловая система, системные часы, генератор случайных чисел и межпроцессное взаимодействие (IPC).
- На Android разбор дополнительно вынесен в отдельный неэкспортируемый сервис с параметром `android:isolatedProcess="true"` (`SandboxService`) — без доступа к хранилищу приложения и сети. На iOS отдельный процесс-песочница платформой не предоставляется, поэтому интерпретатор `wasmi` выполняется внутри процесса приложения.
- По завершении разбора линейная память песочницы обнуляется перед освобождением, а буферы возврата очищаются с помощью `zeroize`.
- **Пароли к зашифрованным документам** вводятся только пользователем, передаются в песочницу для расшифровки и никогда не сохраняются на диск, не логируются и не покидают песочницу.
- Стерильная копия документа сохраняется только по выбору пользователя и перед передачей заново проверяется в отдельной песочнице.

<a id="ru-links"></a>
### 6. Ссылки внутри документов

Arca не загружает внешние изображения, шаблоны, шрифты и трекинг-пиксели из документов. Нажатие на гиперссылку внутри документа не открывает её автоматически: приложение сначала показывает полный адрес, и пользователь сам решает, открывать ли его во внешнем браузере (или скопировать). После передачи адреса внешнему браузеру действуют политика конфиденциальности и настройки выбранного браузера.

<a id="ru-compliance"></a>
### 7. Соответствие требованиям законов и каталогов

<a id="ru-152fz"></a>
#### 152-ФЗ (Российская Федерация)

Arca не собирает, не хранит на серверах и не обрабатывает персональные данные пользователей от имени оператора. У разработчиков нет серверной инфраструктуры, баз данных пользователей или каналов передачи данных из приложения. Все открываемые документы обрабатываются исключительно локально на устройстве по инициативе пользователя.

<a id="ru-rustore"></a>
#### RuStore

Для карточки приложения в RuStore: сбор и передача персональных данных отсутствуют, сторонние рекламные и аналитические SDK не используются, сетевые разрешения не запрашиваются. Удаление локальных счётчиков доступно в «Настройках» или при удалении приложения.

<a id="ru-google-play"></a>
#### Google Play Data Safety

- **Сбор данных:** данные не собираются (`No data collected`).
- **Передача данных третьим лицам:** данные не передаются (`No data shared`).
- **Шифрование при передаче:** не применимо, так как приложение не имеет разрешения `INTERNET` и не передаёт данные по сети.
- **Удаление данных:** локальный счётчик «Паспорт» обнуляется и отключается в разделе «Настройки»; все локальные настройки удаляются при удалении приложения.

<a id="ru-app-store"></a>
#### Apple App Store Privacy Nutrition Label

- **Категория:** данные не собираются (`Data Not Collected`), отслеживание отключено (`NSPrivacyTracking = false`).
- **Соответствие декларации:** отражено в `app/App/Resources/PrivacyInfo.xcprivacy`.

<a id="ru-fdroid"></a>
#### F-Droid

У Arca **0 анти-функций (AntiFeatures)**: нет `Tracking`, `Ads`, `NonFreeNet`, `NonFreeDep` и иных нежелательных зависимостей. Исходный код открыт, сетевых обращений нет, разрешения ОС отсутствуют.

<a id="ru-contact"></a>
### 8. Исходный код, лицензия и контакты

- **Исходный код и трекер задач:** [https://github.com/team-ph4r0s/arca](https://github.com/team-ph4r0s/arca)
- **Лицензия:** `AGPL-3.0-only` с дополнительными условиями по разделу 7(b) GNU AGPLv3 (сохранение атрибуции оригинальных авторов и ссылки на добровольную поддержку), подробнее — в файле [`LICENSE_ADDITIONAL_TERMS.md`](../LICENSE_ADDITIONAL_TERMS.md) в корне репозитория.
- **Вопросы по конфиденциальности:** можно задать через Issues в репозитории [team-ph4r0s/arca](https://github.com/team-ph4r0s/arca/issues). Не прикладывайте к публичным обращениям личные документы, пароли или конфиденциальные данные.

При изменении порядка хранения данных в будущих версиях Arca этот документ будет обновлён вместе с соответствующим релизом.

---

<a id="en"></a>
## Privacy Policy (English)

**Contents**

1. [Summary](#en-summary)
2. [Zero Network, Telemetry, and Third-Party SDKs](#en-no-network)
3. [Permissions and Platform Declarations](#en-permissions)
   - [Android](#en-android)
   - [iOS (`PrivacyInfo.xcprivacy`)](#en-ios)
4. [What Stays on Your Device](#en-local-data)
   - [Interface and Protection Preferences](#en-prefs)
   - [Local Passport Counter](#en-passport)
   - [Open Document State](#en-ephemeral)
5. [Document and Password Handling](#en-documents)
6. [Links Inside Documents](#en-links)
7. [Legal and Store Compliance Notes](#en-compliance)
   - [Federal Law 152-FZ (Russian Federation)](#en-152fz)
   - [RuStore](#en-rustore)
   - [Google Play Data Safety](#en-google-play)
   - [Apple App Store Privacy Nutrition Label](#en-app-store)
   - [F-Droid](#en-fdroid)
8. [Source Code, License, and Contact](#en-contact)

<a id="en-summary"></a>
### 1. Summary

Arca is an open-source offline document viewer. It runs strictly on your device: it has no network access, collects and sends no personal or technical data, requires no account, and contains no cloud services, ads, or trackers.

<a id="en-no-network"></a>
### 2. Zero Network, Telemetry, and Third-Party SDKs

Arca 1.0.0 includes none of the following:

- network connections of any kind (there are no developer servers or backend);
- analytics, telemetry, crash reporting, or remote logging;
- advertising networks, tracking identifiers, or cross-app tracking;
- accounts, cloud sync, or backups to developer servers.

The Android app has zero third-party Java dependencies and zero external SDKs. Document parsing runs inside the app in Rust without networking libraries.

<a id="en-permissions"></a>
### 3. Permissions and Platform Declarations

<a id="en-android"></a>
#### Android

The package `org.arca.viewer` requests **0 OS permissions**: `android/app/src/main/AndroidManifest.xml` contains no `<uses-permission>` entries at all, including `INTERNET` and broad storage access. This empty permission list is enforced automatically during builds and CI (`tools/android/build-apk.sh`, `arca-devtools check-resources`).

System backups and device-to-device transfers are also disabled in the manifest:

- `android:allowBackup="false"`
- `android:fullBackupContent="false"`
- `android:usesCleartextTraffic="false"`
- `android/app/src/main/res/xml/data_extraction_rules.xml` excludes all domains (`root`, `file`, `database`, `sharedpref`, `external`) from cloud backup and device transfer.

<a id="en-ios"></a>
#### iOS (`PrivacyInfo.xcprivacy`)

The privacy manifest `app/App/Resources/PrivacyInfo.xcprivacy` declares:

- `NSPrivacyTracking` = `false` (no tracking);
- `NSPrivacyTrackingDomains` — empty array;
- `NSPrivacyCollectedDataTypes` — empty array (no data collected);
- `NSPrivacyAccessedAPITypes` — only two required-reason API categories:
  - `NSPrivacyAccessedAPICategoryUserDefaults`, reason `CA92.1` — reading and writing the app's own preferences;
  - `NSPrivacyAccessedAPICategoryFileTimestamp`, reason `C617.1` — safe file checks on documents provided by the user inside the app container.

<a id="en-local-data"></a>
### 4. What Stays on Your Device

All Arca state stays strictly inside the app's private storage on your device and never leaves it.

<a id="en-prefs"></a>
#### Interface and Protection Preferences

Local app storage (`SharedPreferences` on Android, `UserDefaults` on iOS) holds only app settings:

- theme mode (system, light, dark) and chosen light/dark palette;
- dynamic system accent color toggle (Android 12+, off by default);
- interface language (system, Russian, English);
- text size and viewer zoom level;
- toggles for revealing hidden content and auto-loading embedded images (off by default);
- screen capture protection toggle (on by default);
- weekly support card toggle (and on Android, the local message index and calendar day when it was last shown).

<a id="en-passport"></a>
#### Local Passport Counter

The local Passport counter is **ON by default** on fresh installs and can be switched off or reset at any time in Settings.

What it stores:

- flat all-time totals only: documents opened, clean documents, documents with trackers, documents with active content, rejected files, unverified documents, sterile copies made, and pictures opened;
- a single integer representing the local calendar day of first start (used for the "days with Arca" line in Passport and, on Android, for the quiet first week of the weekly support card); it is not tied to any document.

What it **does not** store:

- dates or timestamps of opened documents;
- scan history or activity logs;
- file names, paths, document contents, or hashes.

On iOS, the counter record is kept in the device-only Keychain (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, `kSecAttrSynchronizable = false`, never synced to iCloud or backed up). If Keychain is unavailable, it falls back to a local file protected with `completeFileProtection` and excluded from backups.

On Android, legacy keys written by older versions of the app are automatically purged on startup.

Switching the counter off or tapping Reset in Settings **immediately wipes** all stored totals from the device.

<a id="en-ephemeral"></a>
#### Open Document State

Bookmarks placed inside an open document live in memory only and are dropped when the document is closed. They are never written to disk.

<a id="en-documents"></a>
### 5. Document and Password Handling

Arca opens a file **only on explicit user action**:

- **Android:** system file picker (`ACTION_OPEN_DOCUMENT`), "Open with" (`ACTION_VIEW`, accepting `content://` only, without `BROWSABLE`), or "Share" (`ACTION_SEND`, `content://`), including handoffs from `PharosMessages`, `PharosFiles`, and `PharosNotes`. Direct `file://` URIs are rejected in both the manifest and application code.
- **iOS:** system document picker or `ShareExtension`. The Share Extension accepts a single local file, image, or video (web links are rejected), copies it to a temporary file inside the App Group container (`group.org.arca.viewer`) with permissions `0o600` and `FileProtectionType.complete` (256 MiB limit), and deletes it on cancellation or error. The extension contains no networking APIs.

How parsing works:

- Every document is inspected and parsed inside an ephemeral WebAssembly sandbox (`wasmi` interpreter). The guest module has **zero imports**: it cannot access the network, file system, clock, random number generator, or IPC.
- On Android, parsing runs inside a separate non-exported `SandboxService` declared with `android:isolatedProcess="true"` with no app storage and no network. On iOS, the platform does not provide a separate sandbox process, so the `wasmi` interpreter runs in-process.
- When parsing finishes, the sandbox linear memory is zeroed before release and returned buffers are cleared with `zeroize`.
- **Passwords for encrypted documents** are supplied by the user, passed into the sandbox strictly to decrypt the document, and never leave the sandbox, never touch disk, and are never logged.
- A sterile copy is created only when requested by the user and is re-checked in a separate sandbox before being handed back.

<a id="en-links"></a>
### 6. Links Inside Documents

Arca does not fetch remote images, templates, fonts, or tracking pixels from documents. Tapping a hyperlink inside a document does not open it automatically: the app displays the full URL first so you can decide whether to open it in an external browser or copy it. Once opened externally, that browser's privacy policy applies.

<a id="en-compliance"></a>
### 7. Legal and Store Compliance Notes

<a id="en-152fz"></a>
#### Federal Law 152-FZ (Russian Federation)

Arca does not process, collect, or transmit personal data to any operator server. There is no server-side infrastructure, user database, or outbound data channel in the app. All documents are processed strictly on the user's device upon explicit user action.

<a id="en-rustore"></a>
#### RuStore

For RuStore declarations: no personal data is collected or shared, no third-party ad or analytics SDKs are embedded, and no network permissions are requested. Local counters can be wiped in Settings or by uninstalling the app.

<a id="en-google-play"></a>
#### Google Play Data Safety

- **Data collected:** No data collected.
- **Data shared:** No data shared.
- **Encryption in transit:** Not applicable (the app has no `INTERNET` permission and sends no data over the network).
- **Data deletion:** The local Passport counter can be reset or switched off in Settings; uninstalling the app removes all local preferences.

<a id="en-app-store"></a>
#### Apple App Store Privacy Nutrition Label

- **Label:** Data Not Collected; tracking disabled (`NSPrivacyTracking = false`).
- **Declaration:** Reflected in `app/App/Resources/PrivacyInfo.xcprivacy`.

<a id="en-fdroid"></a>
#### F-Droid

Arca has **zero AntiFeatures**: no `Tracking`, `Ads`, `NonFreeNet`, `NonFreeDep`, or similar entries apply. Source code is open, there is no network traffic, and zero OS permissions are requested.

<a id="en-contact"></a>
### 8. Source Code, License, and Contact

- **Source code and issue tracker:** [https://github.com/team-ph4r0s/arca](https://github.com/team-ph4r0s/arca)
- **License:** `AGPL-3.0-only` with additional terms under AGPLv3 Section 7(b) (requiring preservation of upstream author attribution and support link); see [`LICENSE_ADDITIONAL_TERMS.md`](../LICENSE_ADDITIONAL_TERMS.md) in the repository root.
- **Privacy questions:** Open an issue at [team-ph4r0s/arca](https://github.com/team-ph4r0s/arca/issues). Do not attach personal documents, passwords, or confidential files to public issues.

If local storage behavior changes in future versions of Arca, this policy will be updated alongside that release.
