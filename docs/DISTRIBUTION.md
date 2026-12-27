# Распространение Arca v1.0.0

Практическое руководство по шести каналам распространения Arca (`org.arca.viewer`): GitHub Releases, PharosSuite, RuStore, F-Droid, Google Play и Apple App Store / TestFlight. В конце документа приведена краткая сводка на английском языке.

## Общие технические параметры v1.0.0

- Идентификатор пакета / Bundle ID: `org.arca.viewer` (расширение iOS: `org.arca.viewer.ShareExtension`).
- Версия: `1.0.0`.
  - `versionCode` согласован: `1000000` (`MAJOR * 1000000 + MINOR * 1000 + PATCH`) в `android/app/src/main/AndroidManifest.xml`, `app/project.yml`, `docs/fdroid/org.arca.viewer.yml`, `fastlane/` и `.github/workflows/android.yml`.
- Закреплённый стек сборки (Android):
  - Rust `1.97.0`, edition 2024 (`rust-toolchain.toml`, цели: `wasm32-unknown-unknown`, `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`).
  - Android SDK: `platforms;android-36`, `build-tools;36.0.0`, `minSdk 26` (Android 8.0), `targetSdk 36` (Android 16).
  - Android NDK: `27.3.13750724` (`r27d`, используется только как компоновщик; C/C++-код не компилируется).
  - ABI: `arm64-v8a`, `armeabi-v7a`, `x86_64`; сегменты `PT_LOAD` и хранимые `.so` выровнены по 16 КиБ (`arca-devtools elf-check`, `zipalign -f -P 16 4`).
  - Без Gradle, без AndroidX, без сторонних Java-зависимостей (`javac -source 8 -target 8`).
- Разрешения и данные:
  - Android: ноль разрешений в манифесте (`INTERNET` отсутствует), телеметрии нет.
  - Локальные счётчики «Паспорта» (Android и iOS): включены по умолчанию, хранят на устройстве только общие суммарные числа (и календарный день первого запуска, не связанный с документами) без дат открытий, имён файлов и истории; при выключении или сбросе в настройках удаляются немедленно.
  - Лицензия: `AGPL-3.0-only` с дополнительными условиями по разделу 7(b) об атрибуции оригинальных авторов и ссылке на поддержку (`LICENSE_ADDITIONAL_TERMS.md`).
- Официальный ключ подписи Android (SHA-256 сертификата):
  - `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`
  - `3B:3B:81:9D:EA:6A:02:FF:DE:A0:5A:C7:CE:53:DF:9B:2B:DF:00:4D:AC:30:82:C0:48:55:73:83:CF:AF:73:7E`

## Сводка каналов

| Канал | Артефакт | Подпись | Обновления | Декларация данных | Статус |
| --- | --- | --- | --- | --- | --- |
| GitHub Releases | `arca-1.0.0.apk`, `.apk.sha256`, `.unsigned.sha256` | Постоянный ключ команды (APK Signature Scheme v2/v3) | Ручная установка / PharosSuite | Нет сети и сбора данных | Основной канал |
| PharosSuite | Подписанный APK из GitHub Releases | Пиннинг SHA-256 сертификата команды | Каталог `pharos-suite://app/arca` | Fail-closed проверка отсутствия `INTERNET` | Активен |
| RuStore | Подписанный `.apk` (или `.aab`) | Ключ команды или подпись RuStore | Клиент RuStore | Политика 152-ФЗ (`docs/PRIVACY.md`) | Доступен сегодня |
| F-Droid | Сборка из исходников по `docs/fdroid/org.arca.viewer.yml` | Ключ F-Droid или воспроизводимый ключ команды | `AutoUpdateMode: Version`, теги `v*` | Анти-функций нет | Шаблон готов |
| Google Play | `.aab` (`tools/android/build-aab.sh`) | Play App Signing | Google Play | Data Safety: данные не собираются | Подготовка |
| App Store / TestFlight | Архив Xcode из `app/project.yml` | Apple Distribution | TestFlight / App Store | Data Not Collected (`PrivacyInfo.xcprivacy`) | Подготовка |

Примечание о совместимости обновлений: Android не позволяет обновлять приложение поверх пакета, подписанного другим сертификатом. Если каталог (F-Droid, RuStore, Google Play) переподписывает пакет своим ключом, он не будет совместим с установкой из GitHub Releases без отдельного `applicationId` либо режима воспроизводимой подписи / загрузки постоянного ключа (решение мейнтейнеров).

---

## 1. GitHub Releases

Основной прямой канал. Выпуск автоматизирован в `.github/workflows/android.yml` (задания `ci-passed`, `package-release`, `release`) и подробно описан в `docs/RELEASING.md`.

### Публикуемые файлы

- `arca-1.0.0.apk` — подписанный универсальный APK (`arm64-v8a`, `armeabi-v7a`, `x86_64`), схема подписи v2/v3 (без v1 JAR, поскольку `minSdk 26`).
- `arca-1.0.0.apk.sha256` — контрольная сумма подписанного APK.
- `arca-1.0.0.unsigned.sha256` — контрольная сумма выровненного неподписанного пакета (всё, кроме подписи) для независимой проверки воспроизводимости.
- `arca-1.0.0.verify.txt` — отчёт `apksigner`, `zipalign -c -P 16` и `aapt2 dump badging`.
- Для iOS после завершения macOS-workflow к релизу прикладываются неподписанный `Arca-unsigned.ipa` и сборка для симулятора.

### Проверка пользователем и мейнтейнерами

```sh
sha256sum -c arca-1.0.0.apk.sha256
apksigner verify --verbose --print-certs --min-sdk-version 26 arca-1.0.0.apk
```

Отпечаток SHA-256 сертификата должен точно совпадать с `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`.

### Воспроизводимая сборка

Скрипты фиксируют `SOURCE_DATE_EPOCH=1700000000`, `TZ=UTC`, `LC_ALL=C`, переназначение путей (`--remap-path-prefix`) и сортированный порядок записей архива (`tools/guest-env.sh`, `tools/android/build-native.sh`, `tools/android/build-apk.sh`). Проверка двойной сборкой из двух каталогов с разными именами:

```sh
bash tools/check-reproducible.sh
ARCA_BUILD_TOOLS=36.0.0 bash tools/android/check-reproducible-apk.sh
```

Скрипт `tools/android/check-reproducible-apk.sh` завершается с кодом 0 только при побайтовом совпадении Wasm-гостя, всех библиотек `libarca_jni.so` и неподписанного выровненного APK.

---

## 2. PharosSuite

Прямой верифицированный каталог экосистемы Pharos. Полная спецификация интеграции находится в `docs/PHAROS_SUITE_INTEGRATION.md`.

### Контракт каталога

- Прямая ссылка: `pharos-suite://app/arca` (резервная ссылка при отсутствии клиента: `https://github.com/team-ph4r0s/arca/releases`).
- Профиль приложения: офлайн-редакция (`supportsOfflineEdition = true`, `supportsStandardEdition = false`).
- Шаблон имени APK-артефакта: `^arca-[0-9]+\.[0-9]+\.[0-9]+\.apk$`.
- Закреплённый отпечаток сертификата (`ARCA_OFFICIAL_CERT_SHA256`):
  `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`.

### Проверки fail-closed перед установкой и передачей файла

1. Проверка имени пакета: строго `org.arca.viewer` (`PACKAGE_MISMATCH`).
2. Проверка подписи: ровно один сертификат подписанта, сравнение SHA-256 в постоянное время (`MessageDigest.isEqual`).
3. Проверка контрольной суммы скачанного файла по `SHA256SUMS.txt` или `<apk>.sha256` в постоянное время.
4. Защита от отката версии (`DOWNGRADE_REJECTED`).
5. Проверка отсутствия разрешения `android.permission.INTERNET` (`OFFLINE_HAS_INTERNET`).

Приложения `PharosMessages`, `PharosFiles` и `PharosNotes` открывают документы в Arca через `ArcaSafeOpener` явным `ACTION_SEND` без `createChooser`, передавая только `content://` URI с временным правом чтения.

---

## 3. RuStore

Канал прямой дистрибуции для пользователей в России и СНГ, доступный уже сейчас.

### Порядок публикации

1. **Загрузка артефакта:** в консоли RuStore загружается подписанный `.apk` (например, `arca-1.0.0.apk` из GitHub Releases) либо `.aab` после его сборки. При выборе подписи собственным ключом команды пакет остаётся совместимым по обновлениям с GitHub Releases и PharosSuite.
2. **Политика конфиденциальности (152-ФЗ):** карточка приложения в RuStore требует публичную ссылку на политику конфиденциальности и обработки персональных данных в соответствии с 152-ФЗ. В репозитории под неё зарезервирован документ `docs/PRIVACY.md` (убедитесь, что файл добавлен в ветку публикации и размещён по доступному HTTPS-адресу перед отправкой на модерацию). Содержание политики отражает факт полного отсутствия сети, телеметрии, серверов и передачи персональных данных.
3. **Разрешения и описание:** указать отсутствие разрешений, офлайн-работу, поддержку Android 8.0–16 (`minSdk 26`, `targetSdk 36`), а также не заявлять «100 % защиту от всех угроз».
4. **Проверка пакета:** до отправки сверить `arca-1.0.0.verify.txt` и пройти ручной список проверок из раздела «Проверка на устройствах».

---

## 4. F-Droid

Репозиторий содержит готовый шаблон рецепта: `docs/fdroid/org.arca.viewer.yml`.

### Особенности рецепта

- `License: AGPL-3.0-only`, `Categories: [Reading, Security]`, `AutoName: Arca`.
- `AntiFeatures` не указаны (пусто): нет сети, рекламы, трекинга и проприетарных зависимостей.
- Сборка без Gradle (`gradle: no` в шаблоне; если `fdroid lint` актуальной версии `fdroidserver` потребует убрать ключ при кастомных шагах `build:`, его можно опустить).
- Зависимости Rust подтягиваются заранее на шаге `prebuild` через `cargo fetch --locked`, сама сборка выполняется с `ARCA_CARGO_FLAGS="--offline"`.
- Закреплённые версии в рецепте: Rust `1.97.0`, цели `wasm32-unknown-unknown`, `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`, Android NDK `r27d` (`27.3.13750724`, только компоновщик), `build-tools;36.0.0`, `platforms;android-36`, JDK 17+.
- Шаги `build:` запускают реальные скрипты репозитория: `tools/build-guest.sh`, `tools/android/build-native.sh`, `tools/android/build-apk.sh`.

### Воспроизводимая верификация и заполнение перед подачей MR

Перед отправкой merge request в `fdroiddata`:

1. Заменить `commit: v1.0.0` на полный 40-символьный хэш коммита тега `v1.0.0`.
2. Сверить `versionCode` / `CurrentVersionCode` с фактически выпущенным APK (`1000000`).
3. Выбрать режим подписи:
   - по умолчанию (подпись F-Droid): оставить `ARCA_THROWAWAY_KEY=1` и закомментированные `Binaries` / `AllowedAPKSigningKeys`;
   - воспроизводимая подпись команды: раскомментировать `Binaries` и `AllowedAPKSigningKeys: 3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e` — F-Droid сравнит неподписанную выровненную сборку с релизом GitHub и раздаст APK с официальным сертификатом.
4. Упомянуть в описании дополнительные условия атрибуции по разделу 7(b) AGPLv3 (`LICENSE_ADDITIONAL_TERMS.md`).
5. Проверить синтаксис YAML (`python -c "import yaml; yaml.safe_load(open('docs/fdroid/org.arca.viewer.yml', encoding='utf-8'))"`) и выполнить `fdroid lint`.

---

## 5. Google Play

Публикация новых приложений в Google Play требует формат Android App Bundle (`.aab`).

### Подготовка артефакта и метаданных

- **Сборка AAB:** для формирования `.aab` без Gradle используется скрипт `tools/android/build-aab.sh` (на базе `bundletool` поверх тех же скомпилированных ресурсов, DEX и нативных библиотек; перед подачей убедитесь, что скрипт добавлен в репозиторий и проверен локальной установкой через `bundletool build-apks`).
- **Метаданные магазина (Fastlane):** описания, журналы изменений и скриншоты для автоматизированной загрузки размещаются в `fastlane/metadata/android/` (перед запуском публикации проверьте наличие каталога и актуальность локалей `ru-RU` и `en-US`).
- **Выравнивание 16 КиБ и targetSdk:** оба требования Google Play уже выполняются — `targetSdk 36`, нативные библиотеки выровнены по 16 КиБ (`-Wl,-z,max-page-size=16384`, `zipalign -f -P 16 4`, проверка `arca-devtools elf-check`).

### Data Safety и политики

- **Data Safety:** «Данные не собираются» и «Данные не передаются третьим лицам». Раздел шифрования при передаче не применим (нет разрешения `INTERNET` и сетевого кода). Локальные счётчики «Паспорта» включены по умолчанию, хранят только общие суммарные числа локально (без дат, имён файлов и истории) и немедленно удаляются при выключении или сбросе в настройках.
- **Доступ к файлам:** только системный выбор файла (SAF) и приём `content://` через «Открыть с помощью» / «Поделиться»; широких разрешений на хранилище нет.
- **Подпись (Play App Signing):** нужно решение мейнтейнеров — загрузить постоянный ключ команды (совместимость с GitHub Releases, но копия ключа хранится у Google) или использовать отдельный ключ/идентификатор пакета для Google Play.
- **Треки выпуска:** внутреннее тестирование -> закрытое тестирование (для новых личных аккаунтов разработчика — минимум 12 тестировщиков в течение 14 дней) -> продакшн.

---

## 6. Apple App Store / TestFlight

Клиент для iOS и iPadOS описан декларативно в `app/project.yml` (XcodeGen) и использует Rust-ядро через `ArcaCore.xcframework`.

### Ключевые файлы и метаданные в репозитории

- `app/project.yml`: цель приложения `Arca` (`org.arca.viewer`, iOS 16.0+, Swift 5.9, `MARKETING_VERSION: "1.0.0"`, `CURRENT_PROJECT_VERSION: "1000000"`, `ITSAppUsesNonExemptEncryption: false`).
- `app/App/Resources/Assets.xcassets/AppIcon.appiconset` — иконка приложения (`AppIcon`).
- `app/App/Resources/PrivacyInfo.xcprivacy` — манифест конфиденциальности Apple:
  - `NSPrivacyTracking`: `false`,
  - `NSPrivacyTrackingDomains`: пусто,
  - `NSPrivacyCollectedDataTypes`: пусто (**Data Not Collected** в App Store Connect),
  - `NSPrivacyAccessedAPITypes`: `NSPrivacyAccessedAPICategoryUserDefaults` (`CA92.1`), `NSPrivacyAccessedAPICategoryFileTimestamp` (`C617.1`).
- `app/ShareExtension/` (`org.arca.viewer.ShareExtension`) — расширение «Поделиться», принимающее один локальный файл без веб-ссылок и без сетевых API (`ShareViewController.swift`, `ShareExtension/Info.plist`).
- `app/App/Resources/THIRD_PARTY_NOTICES.txt` — уведомления о сторонних компонентах.

### Юридические и платформенные проверки до отправки

1. **Лицензия AGPL-3.0 и условия App Store:** требуется юридическое решение мейнтейнеров о двойном лицензировании или исключении для App Store, поскольку все авторы ядра относятся к одной команде.
2. **Экспортный контроль:** в `app/project.yml` задано `ITSAppUsesNonExemptEncryption: false`; поскольку ядро содержит реализацию криптопримитивов для расшифровки документов пользователя (AES, RC4, SHA, MD5), необходимо подтвердить корректность декларации и необходимость отчётности у юриста/мейнтейнеров.
3. **Изоляция на iOS:** на iOS нет отдельного процесса-песочницы уровня Android `isolatedProcess` (см. `docs/IOS_ARCHITECTURE.md`); об этом честно сообщается в описании для App Review и в самом приложении.
4. **Сборка и публикация:** генерация Xcode-проекта из `app/project.yml`, подпись сертификатом Apple Distribution, архивация и загрузка через Transporter / `xcrun altool`.
5. **TestFlight:** внутренние тестировщики -> внешняя группа (с прохождением Beta App Review) -> релиз в App Store.

---

## Проверка на устройствах перед публикацией

| Платформа | Профиль устройства | Что проверить |
| --- | --- | --- |
| Android 8 (API 26) | Эмулятор или физический телефон | Запуск `SandboxService`, открытие DOCX/PDF/XLSX, отсутствие ошибок на нижней границе API |
| Android 14–16 | Телефон, планшет, складное устройство | Лента страниц, «Поделиться», стерильная копия с паролем, тёмная и светлая темы |
| Android (клавиатура / DeX) | Планшет или оконный режим | Навигация `PageUp`/`PageDown`, масштаб `Ctrl` + `+`/`-`, изменение размера окна без потери документа |
| iPhone и iPad (iOS 16+) | Физические устройства | Открытие из «Файлов» и через `ShareExtension`, проверка ссылок, пароль, сохранение стерильной копии |

Рекомендуемый корпус проверки — безобидные документы из `tests/fixtures/` и реальные файлы без персональных данных.

---

## English Summary

Arca v1.0.0 (`org.arca.viewer`) targets six distribution channels with zero network permissions, zero telemetry, memory-safe Rust parsing inside a zero-import Wasm sandbox, and deterministic Android builds (Rust `1.97.0`, Android SDK `minSdk 26` / `targetSdk 36`, `build-tools 36.0.0`, NDK `27.3.13750724` / `r27d` linker only, no Gradle or AndroidX, 16 KiB page alignment):

1. **GitHub Releases** — primary channel with signed `.apk`, `.apk.sha256`, `.unsigned.sha256`, verification report, and reproducible checks (`tools/check-reproducible.sh`, `tools/android/check-reproducible-apk.sh`). Official cert SHA-256: `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`.
2. **PharosSuite** — direct verified catalog (`pharos-suite://app/arca`) with pinned cert SHA-256, constant-time checksum verification, downgrade protection, and fail-closed `INTERNET` permission rejection (`docs/PHAROS_SUITE_INTEGRATION.md`).
3. **RuStore** — available now for `.apk`/`.aab` upload with a 152-FZ privacy policy (`docs/PRIVACY.md` to be published and linked at submission).
4. **F-Droid** — recipe template in `docs/fdroid/org.arca.viewer.yml` (`AGPL-3.0-only`, no anti-features, no Gradle, offline locked Cargo build, reproducible verification option). Confirm the exact tag commit SHA before submitting to `fdroiddata`.
5. **Google Play** — `.aab` bundle (`tools/android/build-aab.sh`, planned/pending in this checkout), `fastlane/metadata/android/` (pending), Data Safety set to no data collected and no data shared, 16 KiB alignment and `targetSdk 36` already met, Play App Signing decision required.
6. **Apple App Store / TestFlight** — XcodeGen spec in `app/project.yml` with `AppIcon`, `ShareExtension`, and `PrivacyInfo.xcprivacy` declaring no tracking and no collected data (`Data Not Collected`), plus legal review of AGPLv3 compatibility and export compliance (`ITSAppUsesNonExemptEncryption: false`).
