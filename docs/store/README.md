# Материалы для магазинов и каталогов — Arca 1.0.0

Единый каталог готовых скриншотов, анимированных демонстраций и сопроводительных текстов для публикации **Arca** (`org.arca.viewer`, версия `1.0.0`, `versionCode 1000000`, `ABI 10`) в F-Droid, Google Play, RuStore, Apple App Store и на форуме 4PDA.

Связанные документы:
- [Тексты для магазинов и шапка 4PDA (BBCode)](../outreach/store-copy-ru.md)
- [Руководство по каналам распространения](../DISTRIBUTION.md)
- [Политика конфиденциальности (Android, iOS, 152-ФЗ)](../PRIVACY.md)
- [Интеграция с PharosSuite](../PHAROS_SUITE_INTEGRATION.md)
- [Шаблон рецепта F-Droid](../fdroid/org.arca.viewer.yml)
- [README (русский)](../../README.md) · [README (English)](../../README.en.md)

## Паспорт материалов выпуска

| Параметр | Значение |
| --- | --- |
| Пакет / Bundle ID | `org.arca.viewer` (расширение iOS: `org.arca.viewer.ShareExtension`) |
| Версия | `1.0.0` (`versionCode 1000000`) |
| Протокол хоста и песочницы | `ABI 10` |
| Песочница | Одноразовый модуль WebAssembly на `wasmi 2.0.6` без импортов |
| Разрешения Android | 0 разрешений ОС (разрешение `INTERNET` отсутствует) |
| Палитра витринных кадров | Светлая тема Arca, основной акцент `#0B6B63` |
| Профиль кадров магазинов | Android, PNG `1080×1920` (9:16), 6 локализованных слайдов `ru-RU` и `en-US` |
| Лицензия | `AGPL-3.0-only` с условиями указания авторства по разделу 7(b) |
| Отпечаток сертификата Android (SHA-256) | `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e` |

## Витринные скриншоты (`ru-RU`, 1080×1920, PNG)

Готовая серия для RuStore, Google Play, F-Droid и вложений 4PDA.

| № | Файл | Заголовок на кадре | Что показано | Размер |
| --- | --- | --- | --- | --- |
| 1 | [1.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/1.png) | Проверка без интернета | Главный экран, кнопка «Открыть документ», уведомление об отсутствии сетевых разрешений и локальная «Статистика» (без дат, имён и истории). | 275,4 КиБ |
| 2 | [2.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/2.png) | Рентген опасных файлов | Вердикт «Активное содержимое найдено и заблокировано» для `romashka-finance-2026-macro-demo.docm`, кнопки безопасного просмотра и создания стерильной копии, разбор находок. | 361,5 КиБ |
| 3 | [3.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/3.png) | Защита вложений в MMS | Вердикт «Найдены скрытые трекеры» для `mms-slide-demo.smil`, пояснение рисков внешнего содержимого и перехода по ссылкам. | 371,9 КиБ |
| 4 | [4.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/4.png) | Личные данные на виду | Инспекция `mms-photo-exif-demo.jpg`: отсутствие опасного кода, но предупреждение «Фото хранит место съёмки» (GPS и данные камеры) с предложением создать стерильную копию. | 322,8 КиБ |
| 5 | [5.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/5.png) | Живой просмотр слайдов | Отрисовка 4-слайдовой презентации (таблица и диаграмма, `ООО «Ромашка» — Финансовый отчёт за 2026 год`) внутри песочницы с масштабом и переключением режимов. | 204,3 КиБ |
| 6 | [6.png](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/6.png) | Самопроверка 8 из 8 | Экран «Диагностика»: результат «Все проверки пройдены · 8 из 8 · 238 мс», `ABI 10` и детали каждого шага изоляции и очистки памяти. | 301,6 КиБ |

Превью серии `ru-RU`:

| 1. Главная | 2. Рентген DOCM | 3. MMS / SMIL | 4. GPS / EXIF | 5. Слайды PPTX | 6. Самопроверка |
| :---: | :---: | :---: | :---: | :---: | :---: |
| ![Проверка без интернета](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/1.png) | ![Рентген опасных файлов](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/2.png) | ![Защита вложений в MMS](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/3.png) | ![Личные данные на виду](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/4.png) | ![Живой просмотр слайдов](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/5.png) | ![Самопроверка 8 из 8](../../fastlane/metadata/android/ru-RU/images/phoneScreenshots/6.png) |

## Витринные скриншоты (`en-US`, 1080×1920, PNG)

Англоязычный комплект для Google Play (`en-US`), F-Droid и международных каталогов.

| № | Файл | Заголовок на кадре | Что показано | Размер |
| --- | --- | --- | --- | --- |
| 1 | [1.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/1.png) | Inspect files offline | Home screen, Open a document button, zero network permission notice, and device-only Statistics card. | 252,6 КиБ |
| 2 | [2.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/2.png) | Threat X-Ray for macros | Active content found and blocked for `romashka-finance-2026-macro-demo.docm` with Safe preview and Create a sterile copy actions. | 329,6 КиБ |
| 3 | [3.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/3.png) | MMS attachment safety | Hidden trackers found for `mms-slide-demo.smil` explaining remote content and tracking risks. | 366,5 КиБ |
| 4 | [4.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/4.png) | Spot hidden photo metadata | Inspection of `mms-photo-exif-demo.jpg` highlighting GPS coordinates (`Photo records where it was taken`) before sharing. | 341,8 КиБ |
| 5 | [5.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/5.png) | Sandboxed slide preview | Safe 4-slide presentation preview with table and chart rendered inside the sandbox. | 204,2 КиБ |
| 6 | [6.png](../../fastlane/metadata/android/en-US/images/phoneScreenshots/6.png) | 8-step built-in self-test | Diagnostics screen showing `8 / 8 passed · 233 ms`, `ABI 10`, and per-step isolation verification. | 291,8 КиБ |

## Анимированные демонстрации (GIF, 360×792)

Короткие записи прохождения интерфейса для README, шапки или спойлера 4PDA, анонсов и публикаций. В слоты статичных скриншотов Google Play, RuStore и App Store не загружаются.

| Язык | Файл | Размер кадра | Вес | Рекомендуемое место |
| --- | --- | --- | --- | --- |
| Русский | [arca-demo-ru.gif](../assets/arca-demo-ru.gif) | `360×792` | 1383,9 КиБ (~1,35 МиБ) | GitHub, 4PDA (шапка или спойлер), обзоры |
| English | [arca-demo-en.gif](../assets/arca-demo-en.gif) | `360×792` | 1330,0 КиБ (~1,30 МиБ) | [README.en.md](../../README.en.md), релизные заметки, каталоги |

Превью:

| Русская версия | English version |
| :---: | :---: |
| ![Демонстрация Arca (RU)](../assets/arca-demo-ru.gif) | ![Arca demo (EN)](../assets/arca-demo-en.gif) |

## Снимки интерфейса без рамки (`docs/assets/`, 540×1188, PNG)

Используются в [README.md](../../README.md), [README.en.md](../../README.en.md) и при необходимости показать чистый экран без витринной подписи (например, в обзорах или дополнительном спойлере на 4PDA).

| Файл | Язык | Тема | Экран | Размер |
| --- | --- | --- | --- | --- |
| [home-ru.png](../assets/home-ru.png) | RU | Светлая | Главная и локальный счётчик | 56,3 КиБ |
| [home-dark-ru.png](../assets/home-dark-ru.png) | RU | Тёмная | Главная в тёмной теме | 62,5 КиБ |
| [xray-ru.png](../assets/xray-ru.png) | RU | Светлая | Рентген угроз (DOCM с макросами) | 71,5 КиБ |
| [mms-exif-ru.png](../assets/mms-exif-ru.png) | RU | Светлая | Вложение MMS и метаданные EXIF | 66,4 КиБ |
| [preview-ru.png](../assets/preview-ru.png) | RU | Светлая | Предпросмотр слайдов PPTX | 130,7 КиБ |
| [diagnostics-ru.png](../assets/diagnostics-ru.png) | RU | Светлая | Самопроверка 8 из 8 | 64,8 КиБ |
| [home-en.png](../assets/home-en.png) | EN | Светлая | Home screen and local Passport counter | 139,0 КиБ |
| [xray-en.png](../assets/xray-en.png) | EN | Светлая | Threat X-Ray (DOCM with macros) | 63,8 КиБ |
| [preview-en.png](../assets/preview-en.png) | EN | Светлая | PPTX slide preview | 129,3 КиБ |
| [diagnostics-en.png](../assets/diagnostics-en.png) | EN | Светлая | 8-step diagnostics self-test | 65,5 КиБ |

## Соответствие по площадкам

| Площадка | Какие изображения брать | Текст описания | Примечание перед загрузкой |
| --- | --- | --- | --- |
| RuStore | `ru-RU/images/phoneScreenshots/1.png`–`6.png` (`1080×1920`, PNG) | [Раздел RuStore](../outreach/store-copy-ru.md#rustore) | Подходит напрямую (соотношение 9:16, без прозрачности). Указать публичную HTTPS-ссылку на [политику конфиденциальности](../PRIVACY.md) (152-ФЗ). |
| Google Play | `ru-RU/` и `en-US/` `phoneScreenshots/1.png`–`6.png` (уже в структуре `fastlane/`) | [Раздел Google Play](../outreach/store-copy-ru.md#google-play) и `fastlane/metadata/android/` | Загружается вместе с `.aab` (`tools/android/build-aab.sh`). В разделе Data Safety отметить отсутствие сбора и передачи данных. |
| F-Droid | `ru-RU/` и `en-US/` `phoneScreenshots/1.png`–`6.png` (или экраны без рамки из `docs/assets/`) | [Раздел F-Droid](../outreach/store-copy-ru.md#f-droid) и [рецепт](../fdroid/org.arca.viewer.yml) | F-Droid читает метаданные из `fastlane/metadata/android/`. Анти-функции отсутствуют. Перед подачей MR сверить `commit` и `CurrentVersionCode` в рецепте. |
| 4PDA | `ru-RU/images/phoneScreenshots/1.png`–`6.png` + `arca-demo-ru.gif` + по желанию `home-dark-ru.png` | [BBCode для шапки](../outreach/store-copy-ru.md#4pda-bbcode) | Вложения загружать напрямую на форум; GIF удобно разместить под спойлером или рядом с описанием интерфейса. |
| Apple App Store | Требуются отдельные снимки iOS-клиента (`app/`) с физического iPhone/iPad или симулятора Xcode | [Раздел App Store](../outreach/store-copy-ru.md#apple-app-store) | Текущие `phoneScreenshots` сняты с Android и не должны загружаться в App Store Connect как снимки iOS. См. `docs/IOS_TESTING.md`. |

## Проверка перед публикацией

1. Все кадры соответствуют интерфейсу и возможностям Arca `1.0.0` (47+ форматов, 8 шагов диагностики, локальный счётчик «Паспорт» без дат открытий и имён файлов).
2. В подписях нет обещаний «100 % защиты от всех атак» — вердикт «Чисто» всегда означает только то, что файл проверен полностью и известные детекторам угрозы не найдены.
3. При обновлении интерфейса переснять затронутые кадры одновременно для `ru-RU` и `en-US` и сверить хэши в `docs/assets/` с `fastlane/metadata/android/`.
4. В описаниях iOS-сборки не приписывать платформе iOS изоляцию отдельного процесса уровня Android `isolatedProcess`: на iOS интерпретатор `wasmi 2.0.6` работает внутри процесса приложения (по-прежнему без импортов и с обнулением памяти после разбора).
