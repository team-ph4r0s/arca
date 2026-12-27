[English](README.en.md)

# Arca

Автономный просмотрщик и инспектор документов и вложений MMS для Android и iOS (версия 1.0.0). Разбор файлов выполняется в одноразовой песочнице WebAssembly (`wasmi`) на Safe Rust без доступа к сети, телеметрии и сторонних SDK.

[![CI](https://github.com/team-ph4r0s/arca/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/ci.yml)
[![Android](https://github.com/team-ph4r0s/arca/actions/workflows/android.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/android.yml)
[![iOS](https://github.com/team-ph4r0s/arca/actions/workflows/ios.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/ios.yml)
[![ABI v10](https://img.shields.io/badge/ABI-v10-0B6B63?style=flat-square)](docs/ARCHITECTURE.md)

| Главная и локальный счётчик | Рентген угроз, DOCM | Предпросмотр слайдов PPTX | Самопроверка 8 из 8 |
| :---: | :---: | :---: | :---: |
| ![Главная и локальный счётчик](docs/assets/home-ru.png) | ![Рентген угроз, DOCM](docs/assets/xray-ru.png) | ![Предпросмотр слайдов PPTX](docs/assets/preview-ru.png) | ![Самопроверка 8 из 8](docs/assets/diagnostics-ru.png) |

<p align="center">
  <img src="docs/assets/arca-demo-ru.gif" alt="Краткий обзор экранов Arca на Android" width="280">
</p>

[Скачать релиз](https://github.com/team-ph4r0s/arca/releases) · [Архитектура](docs/ARCHITECTURE.md) · [Модель угроз](docs/SECURITY_THREAT_MODEL.md) · [Приватность](docs/PRIVACY.md) · [Распространение](docs/DISTRIBUTION.md) · [PharosSuite](docs/PHAROS_SUITE_INTEGRATION.md) · [Сборка](#сборка-и-тестирование)

---

## Что это и зачем

Документ Office, PDF или вложение из MMS может содержать автоисполняемые макросы, сценарии, внешние ссылки для утечки адреса или сетевых учётных данных, скрытые метаданные или повреждённые бинарные структуры, рассчитанные на ошибки системных парсеров.

Arca открывает любой входящий файл как потенциально опасный:

- **Парсеры и ядро на Safe Rust** с запретом `unsafe` (`#![forbid(unsafe_code)]`) и без внешних библиотек C/C++.
- **Одноразовая песочница `wasmi` без импортов.** У гостевого модуля нет доступа к сети, файловой системе, системным часам, генератору случайных чисел и межпроцессному взаимодействию. После разбора память обнуляется через `zeroize`, экземпляр уничтожается.
- **Строгие квоты и протокол хоста и песочницы (ABI v10).** Ограничены глубина вложенности, коэффициент сжатия, объём памяти, вычислительный бюджет (fuel) и время разбора. Хост независимо проверяет каждый ответ песочницы.
- **Нулевая сеть и нулевая телеметрия.** Приложение не запрашивает разрешение `INTERNET`, не отправляет статистику и распространяется бесплатно с открытым исходным кодом.

---

## Поддерживаемые форматы

Arca распознаёт более 40 форматов исключительно по байтовым сигнатурам и структуре контейнера, игнорируя расширение файла.

| Категория | Форматы | Особенности проверки и просмотра |
| --- | --- | --- |
| Офисные документы | `DOCX`, `DOCM`, `XLSX`, `XLSM`, `PPTX`, `PPTM`, `ODT`, `ODS`, `ODP`, `DOC`, `XLS`, `PPT`, `RTF` | Текст, таблицы, стили, колонтитулы, слайды с символьными шрифтами, вертикальным текстом и диаграммами PPTX по кэшированным данным. Анализ макросов VBA, Excel 4.0 (XLM), DDE, OLE, ActiveX, формул Equation Editor. |
| PDF, схемы и базы данных | `PDF`, `VSDX`, `VSD`, `MDB`, `ACCDB` | Постраничный просмотр PDF и векторных схем Visio (включая темы и встроенные растровые изображения). Просмотр таблиц, полей, индексов и схемы связей Access. Поиск JavaScript, Launch-действий и вложенных файлов в PDF. |
| Изображения | `PNG`, `JPEG`, `GIF`, `BMP`, `WebP`, `TIFF`, `SVG` | Декодирование в песочнице собственным безопасным кодом без системных библиотек. Поиск координат GPS, сведений о камере, миниатюр, скрытых кадров, метаданных XMP/ICC и полиглотных хвостов (подробнее — [`docs/IMAGES.md`](docs/IMAGES.md)). |
| Почта и вложения MMS | `EML`, `MSG`, `SMIL`, `vCard`, `iCalendar`, `MP4`, `3GP`, `3G2`, `M4A`, `M4V`, `QT`, `HEIC`, `HEIF`, `AVIF`, `AMR`, `AMR-WB`, `WAV`, `OGG`, `MP3`, `MKV`, `WebM`, WAP MMS PDU | Разбор контейнеров без декодирования аудио- и видеопотоков. Проверка ссылок, скриптов, вложений base64/`data:` URI, символов bidi, GPS-боксов и маскированных исполняемых файлов (включая DEX и APK внутри ZIP). |

### Поведение при открытии

- **Макросы и скрипты никогда не выполняются.** Инспектор классифицирует найденный код (безобидный, подозрительный, вредоносный) и объясняет его действия: запуск процессов, загрузка файлов, обращение к реестру, обфускация, сбор сведений об окружении.
- **Стерильная копия.** Для OOXML, ODF, Visio и PDF удаляются макросы, внешние ссылки, история правок, комментарии и персональные метаданные. Растровые изображения перерисовываются в новый PNG из сырых пикселей без EXIF, GPS и скрытых хвостов. Каждую готовую копию хост проверяет сам и повторно сканирует в отдельной песочнице.
- **Документы под паролем.** Зашифрованные файлы Office (ECMA-376) и PDF (RC4, AES-128, AES-256) расшифровываются внутри песочницы; пароль и ключ её не покидают. Незашифрованная стерильная копия выдаётся только с явного согласия пользователя (ABI 10). Встроенный пароль Excel по умолчанию проверяется автоматически с пометкой в отчёте.
- **Пять итоговых вердиктов:** *Чисто* (угрозы, известные детекторам, не найдены и весь файл разобран однозначно), *Скрытые трекеры*, *Активное содержимое заблокировано*, *Не удалось проверить полностью* и *Опасный или искажённый файл*.

---

## Интерфейс

В Android и iOS доступны четыре общие цветовые темы: *Светлая*, *Бумага*, *Тёмная* и *OLED-чёрная*.

| Тёмная тема главного экрана | Вложения MMS и метаданные EXIF |
| :---: | :---: |
| ![Тёмная тема главного экрана](docs/assets/home-dark-ru.png) | ![Вложения MMS и метаданные EXIF](docs/assets/mms-exif-ru.png) |

Оформленные скриншоты для каталогов приложений: [`docs/store/README.md`](docs/store/README.md).

---

## Интеграция с PharosSuite

Arca работает как автономный инспектор вложений для экосистемы PharosSuite (`PharosMessages`, `PharosFiles`, `PharosNotes`). Спецификация протокола и проверок MMS/SMS описана в [`docs/PHAROS_SUITE_INTEGRATION.md`](docs/PHAROS_SUITE_INTEGRATION.md).

- Передача файлов выполняется явным `ACTION_SEND` (без `createChooser`) только через `content://` URI с временным правом чтения; схемы `file://` и категория `BROWSABLE` не принимаются.
- Перед открытием вложения и перед установкой обновления проверяется единственный подписант `org.arca.viewer` по закреплённому отпечатку SHA-256 сертификата (сравнение в постоянное время), контрольная сумма пакета и защита от отката версии.
- Проверка каталога PharosSuite работает по принципу fail-closed: пакет, запрашивающий разрешение `INTERNET`, отклоняется.
- Расширение публикации на iOS (`app/ShareExtension`) принимает один локальный файл с жёстким лимитом 256 МиБ, сохраняет его с защитой `completeFileProtection` и отклоняет веб-ссылки.

---

## Установка и платформы

Подробное руководство по шести каналам распространения, воспроизводимым сборкам и проверке пакетов находится в [`docs/DISTRIBUTION.md`](docs/DISTRIBUTION.md).

| Платформа | Каналы и артефакты | Особенности |
| --- | --- | --- |
| Android 8–16 (`minSdk 26`, `targetSdk 36`) | [GitHub Releases](https://github.com/team-ph4r0s/arca/releases) (основной), PharosSuite (`pharos-suite://app/arca`), RuStore, шаблон рецепта F-Droid ([`docs/fdroid/org.arca.viewer.yml`](docs/fdroid/org.arca.viewer.yml)) | Чистая Java (`-source 8 -target 8`), без Gradle, AndroidX и сторонних Java-зависимостей. Подробности: [`docs/ANDROID.md`](docs/ANDROID.md). |
| iOS 16+ | Проект Xcode (`app/project.yml`), расширение `ShareExtension`, библиотека `ArcaCore.xcframework` | Нативный Swift и SwiftUI поверх C ABI (`crates/arca-ffi`). Сборка и тесты на macOS описаны в [`app/README.md`](app/README.md), [`docs/IOS_ARCHITECTURE.md`](docs/IOS_ARCHITECTURE.md) и [`docs/IOS_TESTING.md`](docs/IOS_TESTING.md). |

### Проверка официальной подписи Android

Официальные APK из GitHub Releases подписаны постоянным ключом команды (SHA-256 сертификата, совпадает с `arca-*.verify.txt` и экраном «О проекте»):

```text
3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e
```

```sh
sha256sum -c arca-1.0.0.apk.sha256
apksigner verify --verbose --print-certs --min-sdk-version 26 arca-1.0.0.apk
```

Пакет с другим сертификатом не является официальной сборкой команды. Обновления устанавливаются только поверх пакета с тем же ключом подписи.

---

## Безопасность и приватность

- **Ноль разрешений ОС на Android.** В `AndroidManifest.xml` отсутствуют все теги `<uses-permission>`, включая `INTERNET` и доступ к общему хранилищу. Это проверяется при каждой сборке и в CI.
- **Изоляция процессов.** На Android каждый документ разбирается в отдельном неэкспортируемом процессе (`isolatedProcess="true"`, `useAppZygote="true"`) поверх интерпретатора `wasmi`. В манифесте отключены резервное копирование (`allowBackup="false"`, `fullBackupContent="false"`) и незашифрованный трафик (`usesCleartextTraffic="false"`).
- **Защита экрана (`FLAG_SECURE`).** Запрет снимков и записи экрана включён по умолчанию; отключить его можно в настройках.
- **Локальный счётчик «Паспорт».** Включён по умолчанию и хранит на устройстве только общие суммарные числа проверок и календарный день первого запуска. Имена файлов, пути, содержимое, хэши и история открытий не записываются. При выключении или сбросе в настройках все числа удаляются немедленно.
- **Встроенная самопроверка (8 из 8).** Экран диагностики проверяет движок, хэш Wasm-модуля, пределы ресурсов, изоляцию процесса, отсутствие сетевых разрешений и базовые защитные свойства песочницы.
- **Декларация iOS (`PrivacyInfo.xcprivacy`).** Отслеживание отключено, список собираемых данных пуст.
- **Полигон атак.** В [`tests/malware-test/`](tests/malware-test/README.md) собраны 50 процедурно генерируемых обезвреженных образцов (эксплойты парсеров, zip- и XML-бомбы, циклы OLE2, утечки окружения и фингерпринтинг). Боевые бинарные эксплойты в репозитории отсутствуют.

Подробные документы:

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — устройство слоёв, протокола и модели памяти;
- [`docs/SECURITY_THREAT_MODEL.md`](docs/SECURITY_THREAT_MODEL.md) — модель угроз, границы доверия и тесты;
- [`docs/PRIVACY.md`](docs/PRIVACY.md) — политика конфиденциальности (Android, iOS, 152-ФЗ, каталоги);
- [`SECURITY.md`](SECURITY.md) — правила ответственного раскрытия уязвимостей.

---

## Сборка и тестирование

Для сборки ядра требуется Rust `1.97.0` (edition 2024, зафиксирован в `rust-toolchain.toml`).

### 1. Ядро Rust и Wasm-гость

```sh
# Модульные и интеграционные тесты ядра
cargo test --workspace

# Компиляция Wasm-модуля песочницы
bash tools/build-guest.sh

# Сквозные тесты с реальным Wasm-модулем
ARCA_GUEST_WASM=$PWD/target/wasm32-unknown-unknown/guest/arca_guest_xray.wasm \
ARCA_CORPUS_DIR=$PWD/tests/fixtures \
  cargo test --release -p arca-guest-xray --test e2e_sandbox -- --include-ignored

# Проверка полигона malware-test в реальной песочнице
bash tools/check-malware-lab.sh

# Проверка текстов и ссылок в документации и ресурсах
cargo run -p arca-devtools -- lint-copy . --strict
```

Файлы `tests/malware-test/` описывают известные эксплойты, поэтому антивирус может удалять их из рабочей копии. Не перезаписывайте эталоны: восстановите каталог (`git checkout -- tests/malware-test`) либо запускайте проверки на чистой выгрузке (`git archive HEAD | tar -x -C /tmp/arca-copy`).

### 2. Android (без Gradle)

Требуются JDK 17+, Android SDK (`platforms;android-36`, `build-tools;36.0.0`) и NDK `27.3.13750724` (только компоновщик):

```sh
bash tools/build-guest.sh
bash tools/android/check-android.sh

ARCA_GUEST_WASM=$PWD/target/wasm32-unknown-unknown/guest/arca_guest_xray.wasm \
ARCA_CORPUS_DIR=$PWD/tests/fixtures bash android/host-test/run.sh

# Локальный APK с одноразовым ключом
ARCA_THROWAWAY_KEY=1 bash tools/android/build-apk.sh
```

Подробности по ключам, проверке воспроизводимости и релизной сборке — в [`docs/ANDROID.md`](docs/ANDROID.md) и [`docs/RELEASING.md`](docs/RELEASING.md).

### 3. iOS

Выполняется на macOS (Xcode 15+, Swift 5.9+):

```sh
bash tools/ios/check-ios.sh
```

---

## Структура репозитория

```text
arca/
├── crates/
│   ├── arca-digest         # SHA-256 и CRC-32 без внешних зависимостей
│   ├── arca-container      # Безопасные парсеры ZIP, OLE2, XML и Jet/ACE с квотами
│   ├── arca-abi            # Контракт обмена хоста и Wasm-песочницы
│   ├── arca-xray           # Анализатор угроз, классификатор макросов и стерилизатор
│   ├── arca-image          # Декодеры изображений и генерация стерильного PNG
│   ├── arca-preview        # Нейтральная модель разметки и отрисовка страниц
│   ├── arca-guest-xray     # Wasm-модуль гостя
│   ├── arca-sandbox        # Хост песочницы wasmi и контроль квот
│   ├── arca-engine         # Потокобезопасный фасад сессий и постраничного JSON
│   ├── arca-jni            # Мост JNI для Android (libarca_jni.so)
│   ├── arca-ffi            # Интерфейс C ABI для iOS (libarca_ffi.a)
│   ├── arca-attribution    # Сведения об авторах и экран «О проекте»
│   └── arca-devtools       # Аудит ресурсов, тем, ELF-бинарников и текстов
├── android/                # Нативный клиент Android (чистая Java, без Gradle)
├── app/                    # Нативный клиент iOS (Swift, SwiftUI, ShareExtension)
├── tests/                  # Корпус тестовых документов и полигон malware-test
└── tools/                  # Скрипты сборки, проверок безопасности и упаковки релизов
```

---

## Лицензия и поддержка

Проект распространяется под лицензией **GNU Affero General Public License v3 (`AGPL-3.0-only`)** ([`LICENSE`](LICENSE)) с дополнительными условиями по разделу 7 ([`LICENSE_ADDITIONAL_TERMS.md`](LICENSE_ADDITIONAL_TERMS.md)): модифицированные версии и форки обязаны сохранять указание оригинальных авторов ([`AUTHORS`](AUTHORS)) и ссылку на поддержку на экране «О проекте». Сторонние уведомления перечислены в [`NOTICE.md`](NOTICE.md).

Arca бесплатна и не содержит рекламы, подписок или платных функций. Поддержать команду разработчиков можно на [Lava.top](https://app.lava.top/pharosteam).
