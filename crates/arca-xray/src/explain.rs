// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Static behaviour and consequence analysis: the text behind the "More" button.
//!
//! For a macro, [`explain_macro`] reads the source **without running it**: it folds string
//! concatenation (`"ht" & "tp"`) and `Chr(..)` calls so that the real text shows, looks for the
//! calls that start programs, download, write files or redirect, collects the addresses, and
//! says in plain words (Russian and English) what the macro does and what it can lead to.
//! A macro that only counts the document's own tables, rows or pages is called harmless.
//!
//! For every other finding, [`explain_kind`] says what the object is and what it can lead to.

use crate::report::{Category, MacroIntent, MacroModule, ThreatKind};

/// A sentence in both languages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// Russian.
    pub ru: String,
    /// English.
    pub en: String,
}

impl Text {
    fn new(ru: impl Into<String>, en: impl Into<String>) -> Self {
        Self { ru: ru.into(), en: en.into() }
    }
}

/// How dangerous a macro looks after reading its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Works on the document's own content only.
    Harmless,
    /// Reads its surroundings, starts by itself or hides its text, but nothing proves harm.
    Suspicious,
    /// Starts programs, downloads, writes files or redirects.
    Hostile,
}

/// What an extracted indicator is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IocKind {
    /// A web address.
    Url,
    /// A network path (`\\host\share`): opening it leaks the user's credentials hash.
    Unc,
    /// An API, object or command the macro calls.
    Call,
    /// Anything else the analysis already collected (addresses, program names).
    Other,
}

/// An address, path or call found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ioc {
    /// Kind.
    pub kind: IocKind,
    /// The value, display-safe and shortened.
    pub value: String,
}

/// The four parts of the "More" screen, except the source text itself (the macro carries it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    /// Verdict.
    pub verdict: Verdict,
    /// What the object is, in a few words.
    pub title: Text,
    /// What it can lead to.
    pub summary: Text,
    /// The static trace, step by step (nothing was executed).
    pub steps: Vec<Text>,
    /// Addresses, paths and calls.
    pub iocs: Vec<Ioc>,
}

const MAX_STEPS: usize = 24;
const MAX_IOCS: usize = 40;
const LINE_CHARS: usize = 120;

/// Reads the source of `module` and explains it.
#[must_use]
pub fn explain_macro(module: &MacroModule) -> Explanation {
    let (clean, folds) = deobfuscate(&module.source);
    let lower = clean.to_lowercase();
    let hits: Vec<&Call> = CALLS.iter().filter(|c| contains_call(&lower, c.needle)).collect();
    let urls = find_urls(&clean);
    let uncs = find_uncs(&clean);

    let hostile_hit = hits.iter().any(|c| c.hostile);
    let redirect = !urls.is_empty() && hits.iter().any(|c| c.redirect);
    // Sending the reader to an address of the macro's choosing is hostile in itself.
    let verdict = if hostile_hit || redirect || module.intent == MacroIntent::Malicious {
        Verdict::Hostile
    } else if module.intent == MacroIntent::Benign
        && hits.is_empty()
        && urls.is_empty()
        && uncs.is_empty()
    {
        Verdict::Harmless
    } else {
        Verdict::Suspicious
    };

    let mut steps = Vec::new();
    if !module.auto_exec.is_empty() {
        let names = module.auto_exec.join(", ");
        steps.push(Text::new(
            format!("Запускается сам, без вашего нажатия: {names}."),
            format!("Starts by itself, without a click: {names}."),
        ));
    }
    if folds > 0 {
        steps.push(Text::new(
            format!(
                "Текст собран из кусков (склеек строк и вызовов Chr: {folds}). После сборки виден настоящий код."
            ),
            format!(
                "The text is assembled from pieces ({folds} joins and Chr calls). Put together, the real code shows."
            ),
        ));
    }
    for call in hits.iter().take(8) {
        let line = first_line_with(&clean, call.needle);
        steps.push(Text::new(
            format!("{}{}", call.ru, quoted(&line)),
            format!("{}{}", call.en, quoted(&line)),
        ));
    }
    for url in urls.iter().take(6) {
        steps.push(Text::new(
            format!("Обращается к адресу: {url}"),
            format!("Reaches the address: {url}"),
        ));
    }
    for unc in uncs.iter().take(3) {
        steps.push(Text::new(
            format!(
                "Открывает сетевой путь {unc}: система при этом отдаёт хэш пароля пользователя."
            ),
            format!("Opens the network path {unc}: Windows hands over the user's password hash doing so."),
        ));
    }
    if verdict == Verdict::Harmless {
        let counted = counted_things(&lower);
        steps.push(Text::new(
            format!("Только считает: {}. К программам, файлам и сети не обращается.", counted.ru),
            format!(
                "It only counts: {}. It never touches programs, files or the network.",
                counted.en
            ),
        ));
    }
    steps.push(conclusion(verdict));
    steps.truncate(MAX_STEPS);

    let mut iocs: Vec<Ioc> = Vec::new();
    for url in &urls {
        push_ioc(&mut iocs, IocKind::Url, url);
    }
    for unc in &uncs {
        push_ioc(&mut iocs, IocKind::Unc, unc);
    }
    for call in &hits {
        push_ioc(&mut iocs, IocKind::Call, call.shown);
    }
    for other in &module.iocs {
        push_ioc(&mut iocs, IocKind::Other, other);
    }
    iocs.truncate(MAX_IOCS);

    let first_url = urls.first().cloned().unwrap_or_default();
    let (title, summary) = match verdict {
        Verdict::Harmless => (
            Text::new("Безобидный вычислительный макрос", "Harmless calculation macro"),
            Text::new(
                "Безобидный вычислительный макрос: считает элементы документа, не обращается к ОС или сети.",
                "Harmless calculation macro: counts the document's own elements and never touches the OS or the network.",
            ),
        ),
        Verdict::Suspicious => (
            Text::new("Подозрительный макрос", "Suspicious macro"),
            Text::new(
                "Вреда не доказано, но макрос запускается сам, читает окружение или прячет свой текст. Не включайте макросы, если не ждёте их от отправителя.",
                "No harm is proven, but the macro starts by itself, reads its surroundings or hides its text. Do not enable macros you did not expect from the sender.",
            ),
        ),
        Verdict::Hostile if redirect => (
            Text::new("Макрос перенаправления на сайт", "Redirecting macro"),
            Text::new(
                format!(
                    "Способен скрытно перенаправить вас на вредоносный сайт {first_url}, скачать нагрузку или выполнить команду в системе."
                ),
                format!(
                    "Can silently redirect you to a malicious site {first_url}, download a payload or run a command on your system."
                ),
            ),
        ),
        Verdict::Hostile => (
            Text::new("Боевой макрос", "Hostile macro"),
            Text::new(
                "Способен запускать программы, скачивать и записывать файлы или менять систему от вашего имени.",
                "Can start programs, download and write files or change the system in your name.",
            ),
        ),
    };
    Explanation { verdict, title, summary, steps, iocs }
}

/// Says what a finding of this kind is and what it can lead to (for findings without source).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn explain_kind(kind: ThreatKind, detail: &str) -> Explanation {
    let (title, summary): (Text, Text) = match kind {
        // ---- Active content -------------------------------------------------------------------
        ThreatKind::VbaMacros => (
            Text::new("Макросы VBA в документе", "VBA macros in the document"),
            Text::new(
                "Документ содержит встроенные сценарии VBA. Они могут читать файлы, выходить в сеть и запускать программы, если разрешить их выполнение.",
                "The document contains embedded VBA scripts. They can read files, access the network and start programs if allowed to run.",
            ),
        ),
        ThreatKind::MacroAutoExec => (
            Text::new("Автозапуск макроса", "Macro auto-start"),
            Text::new(
                "Код запускается сам при открытии документа (AutoOpen, Document_Open), как только вы разрешите макросы.",
                "The code runs automatically when the document opens (AutoOpen, Document_Open) as soon as macros are enabled.",
            ),
        ),
        ThreatKind::XlmMacroSheet => (
            Text::new("Лист макросов Excel 4.0", "Excel 4.0 macro sheet"),
            Text::new(
                "Таблица содержит устаревший лист макросов, формулы на котором выполняются как команды системы.",
                "The workbook contains a legacy macro sheet whose formulas execute as system commands.",
            ),
        ),
        ThreatKind::XlmAutoOpenName => (
            Text::new("Автозапуск макроса Excel 4.0", "Excel 4.0 macro auto-start"),
            Text::new(
                "Именованный диапазон Auto_Open или аналогичный запускает макрос сразу при открытии файла.",
                "A defined name such as Auto_Open starts a macro immediately when the file is opened.",
            ),
        ),
        ThreatKind::StarBasicMacros => (
            Text::new("Макросы LibreOffice / StarBasic", "LibreOffice / StarBasic macros"),
            Text::new(
                "Документ содержит сценарии StarBasic. При разрешении запуска они получают права текущего пользователя.",
                "The document contains StarBasic scripts. If allowed to run, they inherit the current user's permissions.",
            ),
        ),
        ThreatKind::EmbeddedScript => (
            Text::new("Встроенный скрипт", "Embedded script"),
            Text::new(
                "Внутри файла найден код сценария (например, VBScript, JavaScript, Python или PowerShell), который может выполнять команды.",
                "The file contains script code (such as VBScript, JavaScript, Python or PowerShell) capable of running commands.",
            ),
        ),
        ThreatKind::DdeField | ThreatKind::DdeFormula => (
            Text::new("Внедрение команды через DDE", "Command injection through DDE"),
            Text::new(
                "Поле или формула DDE способна запустить программу (например cmd.exe или PowerShell) сразу после согласия на обновление связей.",
                "A DDE field or formula can start a program (such as cmd.exe or PowerShell) as soon as you agree to update links.",
            ),
        ),
        ThreatKind::DangerousFormula => (
            Text::new("Опасная формула таблицы", "Dangerous spreadsheet formula"),
            Text::new(
                "Формула может обращаться к внешним адресам, вызывать команды или передавать данные из ячеек наружу.",
                "A formula can contact external addresses, invoke commands or send cell data outside the file.",
            ),
        ),
        ThreatKind::OleObject => (
            Text::new("Встроенный объект OLE", "Embedded OLE object"),
            Text::new(
                "Внутри документа лежит внешний объект другого приложения. Он может содержать скрытые файлы или запускать обработчик при открытии.",
                "The document embeds an object belonging to another application. It can hold hidden files or invoke a handler when opened.",
            ),
        ),
        ThreatKind::OlePackage => (
            Text::new("Встроенный пакет файла (OLE)", "Embedded file package (OLE)"),
            Text::new(
                "Внутри документа упакован отдельный файл. Двойной щелчок по значку может извлечь и запустить его.",
                "A separate file is packaged inside the document. Double-clicking its icon can extract and run it.",
            ),
        ),
        ThreatKind::ExploitableOleClass => (
            Text::new("Уязвимый встроенный объект", "Exploitable embedded object"),
            Text::new(
                "Объект относится к классу с известными уязвимостями (например редактор формул старых версий) и может запустить код при просмотре.",
                "The object uses a component class with known vulnerabilities (such as legacy equation editors) and can run code when viewed.",
            ),
        ),
        ThreatKind::ActiveXControl => (
            Text::new("Элемент управления ActiveX", "ActiveX control"),
            Text::new(
                "В документ встроен интерактивный элемент ActiveX, способный выполнять код и реагировать на события без нажатия кнопки.",
                "The document embeds an ActiveX control capable of executing code and reacting to events without a click.",
            ),
        ),
        ThreatKind::RibbonCallbacks => (
            Text::new("Обработчики ленты документа", "Custom ribbon callbacks"),
            Text::new(
                "Документ подменяет элементы интерфейса и привязывает к ним вызовы макросов, которые срабатывают при открытии.",
                "The document customises the interface ribbon and binds macro callbacks that can trigger on opening.",
            ),
        ),
        ThreatKind::ProgramAction => (
            Text::new("Действие запуска программы", "Program launch action"),
            Text::new(
                "Элемент документа (например в презентации) настроен на запуск внешней программы при наведении или щелчке.",
                "An element in the document (for example in a slide) is set to launch an external program on hover or click.",
            ),
        ),
        ThreatKind::MacroButtonField => (
            Text::new("Поле кнопки запуска макроса", "Macro button field"),
            Text::new(
                "Документ содержит поле, которое запускает указанный макрос при нажатии на текст.",
                "The document contains a field that runs a named macro when the text is clicked.",
            ),
        ),
        ThreatKind::PdfJavaScript => (
            Text::new("Скрипт JavaScript в PDF", "JavaScript inside PDF"),
            Text::new(
                "PDF несёт встроенный сценарий. Просмотрщик может выполнить его при открытии документа или работе с формой.",
                "The PDF carries an embedded script that a viewer may execute when opening the file or interacting with a form.",
            ),
        ),
        ThreatKind::PdfLaunchAction => (
            Text::new("Запуск программы из PDF", "PDF launch action"),
            Text::new(
                "PDF содержит команду запуска внешнего файла или приложения, опасную при подтверждении пользователем.",
                "The PDF contains a command to launch an external file or application if confirmed by the user.",
            ),
        ),
        ThreatKind::PdfAutoAction => (
            Text::new("Автоматическое действие PDF", "PDF automatic action"),
            Text::new(
                "В PDF настроено действие, которое срабатывает само при открытии документа или переходе на страницу.",
                "The PDF defines an action that fires automatically when opening the document or entering a page.",
            ),
        ),
        ThreatKind::PdfEmbeddedFile => (
            Text::new("Вложенный файл в PDF", "File embedded in PDF"),
            Text::new(
                "К PDF прикреплён отдельный файл; внутри может оказаться программа или другой опасный документ.",
                "A separate file is attached inside the PDF; it may be a program or another risky document.",
            ),
        ),
        ThreatKind::PdfRichMedia => (
            Text::new("Интерактивное содержимое в PDF", "Rich media inside PDF"),
            Text::new(
                "PDF содержит мультимедийный или Flash-объект, способный нести встроенный код.",
                "The PDF contains embedded rich media or Flash content that can carry executable code.",
            ),
        ),
        ThreatKind::RtfEmbeddedObject => (
            Text::new("Встроенный объект в RTF", "Embedded object in RTF"),
            Text::new(
                "RTF-файл содержит встроенный объект, который может скрывать программу или вызывать уязвимый обработчик.",
                "The RTF file embeds an object that may conceal a program or invoke a vulnerable handler.",
            ),
        ),
        ThreatKind::RtfAutoUpdateObject => (
            Text::new("Автообновляемый объект в RTF", "Auto-updating object in RTF"),
            Text::new(
                "RTF-файл ссылается на объект с автоматическим обновлением при открытии, что может привести к загрузке вредоносного файла.",
                "The RTF file references an object set to update automatically on open, which can fetch harmful content.",
            ),
        ),
        ThreatKind::EmbeddedExecutable => (
            Text::new("Вложенная программа", "Embedded executable"),
            Text::new(
                "Внутри документа найден исполняемый файл или скрипт. При открытии или двойном щелчке он способен запуститься на устройстве.",
                "An executable file or script was found inside the document. Opening or double-clicking it can run code on the device.",
            ),
        ),
        ThreatKind::EmbeddedDocument => (
            Text::new("Вложенный документ", "Embedded document"),
            Text::new(
                "Внутри файла лежит другой документ; его содержимое проверяется отдельно, но может нести собственные риски.",
                "Another document is stored inside this file; it is scanned separately but may carry its own risks.",
            ),
        ),
        ThreatKind::OdfEventScript => (
            Text::new("Событийный скрипт в документе ODF", "Event-bound script in ODF"),
            Text::new(
                "К событию документа OpenDocument (например открытию) привязан запуск сценария.",
                "A script is bound to an OpenDocument event such as opening the file.",
            ),
        ),
        ThreatKind::SignedMacroProject => (
            Text::new("Подписанный проект макросов", "Signed macro project"),
            Text::new(
                "Документ содержит цифровую подпись проекта макросов. Подпись сама по себе не гарантирует безопасность кода.",
                "The document carries a digital signature for a macro project. A signature alone does not guarantee the code is safe.",
            ),
        ),
        ThreatKind::HtmlActiveContent => (
            Text::new("Активная разметка HTML/SVG", "Active HTML/SVG markup"),
            Text::new(
                "Текст или векторная графика содержат теги сценариев, обработчики событий или ссылки javascript:, которые выполнит браузер.",
                "The markup or vector image contains script tags, event handlers or javascript: URLs that a browser would execute.",
            ),
        ),
        ThreatKind::CsvFormulaInjection => (
            Text::new("Формула в текстовой таблице", "Formula in delimited text"),
            Text::new(
                "Ячейка CSV/TSV начинается с символа формулы. Табличный редактор может воспринять её как команду запуска программы.",
                "A CSV/TSV cell starts with a formula character. A spreadsheet program may treat it as a command to launch.",
            ),
        ),
        ThreatKind::AltChunkImport => (
            Text::new("Импорт сторонней разметки (altChunk)", "External markup import (altChunk)"),
            Text::new(
                "Документ вставляет содержимое из отдельного фрагмента HTML/RTF/MHT, которое может содержать скрытый код или ссылки.",
                "The document imports content from a separate HTML/RTF/MHT chunk that may hide active code or external links.",
            ),
        ),
        // ---- Remote content -------------------------------------------------------------------
        ThreatKind::RemoteTemplate => (
            Text::new(
                "Скрытый удалённый шаблон (утечка NTLM)",
                "Hidden remote template (NTLM leak)",
            ),
            Text::new(
                "При открытии документ загружает шаблон с чужого сервера: владелец сервера получает ваш IP и хэш пароля Windows и может подменить содержимое.",
                "On opening, the document loads a template from someone else's server: its owner learns your IP and Windows password hash and can swap the content.",
            ),
        ),
        ThreatKind::ExternalImage => (
            Text::new("Внешняя картинка-«маячок»", "External tracking picture"),
            Text::new(
                "Картинка берётся с чужого сервера: по запросу видно, что вы открыли документ, когда и с какого адреса.",
                "The picture is fetched from someone else's server: the request shows that you opened the document, when and from which address.",
            ),
        ),
        ThreatKind::ExternalFrame => (
            Text::new("Внешний фрейм или объект", "External frame"),
            Text::new(
                "Документ подгружает содержимое с внешнего адреса внутрь страницы, раскрывая факт открытия файла.",
                "The document embeds content fetched from an external address, revealing that the file was opened.",
            ),
        ),
        ThreatKind::ExternalObjectLink => (
            Text::new("Ссылка на внешний объект OLE", "External OLE object link"),
            Text::new(
                "Встроенный объект обращается к внешнему ресурсу или серверу, что позволяет загрузить чужой код или раскрыть учётные данные.",
                "An embedded object links to an external resource or server, which can fetch foreign code or leak credentials.",
            ),
        ),
        ThreatKind::ExternalWorkbookLink => (
            Text::new("Ссылка на внешнюю книгу", "External workbook link"),
            Text::new(
                "Таблица ссылается на данные в другом файле или на удалённом сервере и может запросить их при открытии.",
                "The spreadsheet links to data in another file or remote server and may attempt to fetch it on open.",
            ),
        ),
        ThreatKind::ExternalDataConnection => (
            Text::new("Внешнее подключение данных", "External data connection"),
            Text::new(
                "Файл настроен на загрузку данных из внешнего источника (базы данных, веб-запроса или сети).",
                "The file is configured to pull data from an external source such as a database, web query or network feed.",
            ),
        ),
        ThreatKind::RemoteFieldInclude => (
            Text::new("Подключение удалённого файла полем", "Remote file include field"),
            Text::new(
                "Поле документа (например INCLUDETEXT или INCLUDEPICTURE) запрашивает содержимое с внешнего адреса.",
                "A document field (such as INCLUDETEXT or INCLUDEPICTURE) fetches content from an external address.",
            ),
        ),
        ThreatKind::UncPathReference => (
            Text::new("Сетевой путь UNC", "UNC network path"),
            Text::new(
                "Обращение к \\\\сервер\\ресурс отдаёт серверу хэш пароля Windows без вашего ведома.",
                "Reaching \\\\server\\share hands the server your Windows password hash without your knowledge.",
            ),
        ),
        ThreatKind::DangerousProtocolUri => (
            Text::new("Опасный протокол в ссылке", "Dangerous URI protocol"),
            Text::new(
                "Ссылка использует схему вроде ms-msdt:, search-ms: или javascript:, способную запустить системную утилиту или сценарий.",
                "A link uses a scheme such as ms-msdt:, search-ms: or javascript: that can invoke a system tool or script.",
            ),
        ),
        ThreatKind::ExternalHyperlink => (
            Text::new("Обычная внешняя гиперссылка", "External hyperlink"),
            Text::new(
                "Обычная ссылка на сайт или адрес почты. Сама по себе она не запускает код и не загружается до щелчка пользователя.",
                "An ordinary link to a website or email address. It does not run code or load anything until clicked.",
            ),
        ),
        ThreatKind::XmlStylesheetReference => (
            Text::new("Ссылка на внешний стиль XML", "External XML stylesheet reference"),
            Text::new(
                "Документ ссылается на внешний файл XSLT/CSS, который программа может запросить по сети при обработке.",
                "The document references an external XSLT or CSS file that a viewer may fetch over the network when rendering.",
            ),
        ),
        ThreatKind::MailMergeDataSource => (
            Text::new("Источник данных слияния", "Mail-merge data source"),
            Text::new(
                "Документ настроен на подгрузку внешнего списка адресатов при открытии, что может обращаться к чужому серверу.",
                "The document is wired to load an external mail-merge data source on opening, which can reach a remote server.",
            ),
        ),
        ThreatKind::PdfRemoteAction => (
            Text::new("Сетевое действие в PDF", "PDF remote action"),
            Text::new(
                "PDF содержит действие открытия удалённого документа или отправки данных формы по внешнему адресу.",
                "The PDF defines an action to open a remote file or submit form data to an external address.",
            ),
        ),
        ThreatKind::ExternalResource => (
            Text::new("Ссылка на внешний ресурс", "External resource reference"),
            Text::new(
                "Документ ссылается на файл за пределами архива (шрифт, звук, изображение или видео), который может загрузиться по сети.",
                "The document references a resource outside the archive (such as a font, audio or video file) that may be fetched remotely.",
            ),
        ),
        ThreatKind::HyperlinkBase => (
            Text::new("Базовый адрес для ссылок", "Hyperlink base URL"),
            Text::new(
                "В свойствах файла задан базовый префикс, подменяющий цель относительных ссылок в документе.",
                "Document properties set a base prefix that redirects relative hyperlinks inside the file.",
            ),
        ),
        // ---- Concealment ----------------------------------------------------------------------
        ThreatKind::HiddenSheet => (
            Text::new("Скрытый лист таблицы", "Hidden worksheet"),
            Text::new(
                "Часть листов скрыта от обычного просмотра, но их данные и формулы остаются внутри файла.",
                "One or more sheets are hidden from normal view while their data and formulas remain inside the file.",
            ),
        ),
        ThreatKind::VeryHiddenSheet => (
            Text::new("Глубоко скрытый лист (xlSheetVeryHidden)", "Very hidden worksheet"),
            Text::new(
                "Лист скрыт так, что его нельзя показать через обычное меню программы. Так часто прячут макросы Excel 4.0.",
                "A sheet is hidden so it cannot be unhidden through the normal UI. Attackers often use this to conceal Excel 4.0 macros.",
            ),
        ),
        ThreatKind::HiddenRowsOrColumns => (
            Text::new("Скрытые строки или столбцы", "Hidden rows or columns"),
            Text::new(
                "В таблице есть строки или столбцы, скрытые от читателя, но доступные в исходном файле.",
                "Some spreadsheet rows or columns are hidden from view while still stored in the file.",
            ),
        ),
        ThreatKind::HiddenText => (
            Text::new("Скрытый текст", "Hidden text"),
            Text::new(
                "Фрагменты текста помечены как скрытые: читатель их не видит, но они остаются в документе.",
                "Text runs are marked hidden: they are not displayed by default yet remain stored inside the document.",
            ),
        ),
        ThreatKind::InvisibleText => (
            Text::new("Невидимый текст (сливается с фоном)", "Invisible text"),
            Text::new(
                "Текст оформлен белым цветом или нулевым размером, из-за чего не виден человеку, но может попасть к автоматическому обработчику.",
                "Text is styled to blend with the background or with zero size so readers miss it while automated tools still read it.",
            ),
        ),
        ThreatKind::HiddenSlide => (
            Text::new("Скрытый слайд", "Hidden slide"),
            Text::new(
                "В презентации есть слайды, пропущенные при показе, но сохранённые внутри файла.",
                "The presentation includes slides skipped during slideshow playback while still kept in the file.",
            ),
        ),
        ThreatKind::OrphanedOleEntries => (
            Text::new("Несвязанные записи в контейнере OLE", "Orphaned OLE directory entries"),
            Text::new(
                "Внутри файла присутствуют потоки данных, на которые не ссылается основная структура документа; проверка может быть неполной.",
                "The container holds data streams not linked from the main document structure; inspection may be incomplete.",
            ),
        ),
        ThreatKind::UnreferencedArchiveData => (
            Text::new("Неучтённые данные внутри архива", "Unreferenced archive data"),
            Text::new(
                "Между частями ZIP-контейнера есть лишние байты, не описанные в оглавлении. В них может скрываться дополнительное содержимое.",
                "Extra bytes lie between archive entries outside the central directory and could conceal additional content.",
            ),
        ),
        ThreatKind::PolyglotFile => (
            Text::new("Совмещённый файл (полиглот)", "Polyglot file"),
            Text::new(
                "Одни и те же байты распознаются как два разных формата файла. Разные программы откроют разное содержимое.",
                "The same bytes match two different file formats, so different programs may interpret completely different content.",
            ),
        ),
        ThreatKind::TrailingData => (
            Text::new("Лишние данные в конце файла", "Trailing data after EOF"),
            Text::new(
                "После официального конца файла дописаны дополнительные байты. Они могли остаться случайно или скрывать вложение.",
                "Additional bytes appear after the logical end of the file; they may be harmless padding or concealed data.",
            ),
        ),
        ThreatKind::DocumentVariables => (
            Text::new("Скрытые переменные документа", "Hidden document variables"),
            Text::new(
                "Внутри файла хранятся служебные пары ключ-значение, невидимые читателю. Макросы часто используют их для хранения нагрузки.",
                "The file stores hidden key-value variables not shown to readers. Macros often use them to hold encoded payloads.",
            ),
        ),
        ThreatKind::CustomXmlData => (
            Text::new("Дополнительные блоки XML", "Custom XML data"),
            Text::new(
                "В документе есть пользовательские XML-части, которые не отображаются в основном тексте, но могут содержать служебные данные.",
                "The document includes custom XML parts not shown in the main text that may hold auxiliary data.",
            ),
        ),
        ThreatKind::StaleThumbnail => (
            Text::new("Устаревшая миниатюра предпросмотра", "Stale preview thumbnail"),
            Text::new(
                "Сохранённая картинка предпросмотра может отличаться от текущего содержимого документа или показывать прежний текст.",
                "The embedded preview thumbnail may show older content that no longer matches the document body.",
            ),
        ),
        ThreatKind::BidiOverride => (
            Text::new("Скрытое изменение направления текста", "Bidirectional override characters"),
            Text::new(
                "В тексте есть невидимые символы разворота строки: имя файла или ссылка могут выглядеть иначе, чем они записаны на самом деле.",
                "The text contains invisible bidirectional override characters that can make a file name or link look different from what it really is.",
            ),
        ),
        ThreatKind::ObfuscatedName => (
            Text::new("Замаскированное имя части файла", "Obfuscated part or entity name"),
            Text::new(
                "Имя внутренней части или сущности записано с обходными символами, из-за чего программы могут прочитать документ по-разному.",
                "An internal name or XML entity is disguised with unusual encoding, risking different interpretations across readers.",
            ),
        ),
        ThreatKind::ImageHiddenFrames => (
            Text::new("Скрытые кадры в изображении", "Hidden frames in image"),
            Text::new(
                "Изображение содержит дополнительные кадры или слои, не показываемые при обычном открытии.",
                "The image contains extra frames or layers that are not shown during normal viewing.",
            ),
        ),
        // ---- Privacy --------------------------------------------------------------------------
        ThreatKind::AuthorMetadata => (
            Text::new("Сведения об авторе документа", "Author metadata"),
            Text::new(
                "В свойствах файла остались имя автора, организация или даты редактирования.",
                "The file properties still contain author names, organisation details or editing timestamps.",
            ),
        ),
        ThreatKind::LocalPathLeak => (
            Text::new("Путь к локальной папке", "Local file path leak"),
            Text::new(
                "Внутри документа сохранился путь на диске (например C:\\Users\\имя\\...), раскрывающий имя учётной записи и структуру папок.",
                "A local disk path (such as C:\\Users\\name\\...) remains inside the file, exposing account and folder names.",
            ),
        ),
        ThreatKind::PrinterMetadata => (
            Text::new("Сведения о принтере", "Printer metadata"),
            Text::new(
                "Документ сохранил имя принтера или сетевой очереди печати.",
                "The document stores the name of a printer or network print queue.",
            ),
        ),
        ThreatKind::TrackedChanges => (
            Text::new("История исправлений", "Tracked changes"),
            Text::new(
                "В файле остались удалённые и правленые фрагменты текста вместе с именами авторов правок.",
                "Deleted or revised text along with reviewer names remains stored inside the document.",
            ),
        ),
        ThreatKind::Comments => (
            Text::new("Примечания и комментарии", "Document comments"),
            Text::new(
                "Внутри документа сохранились замечания рецензентов, которые могут раскрывать внутреннюю переписку.",
                "Reviewer comments remain inside the file and may expose internal discussion.",
            ),
        ),
        ThreatKind::PersonalIdentifier => (
            Text::new("Личный идентификатор", "Personal identifier"),
            Text::new(
                "В свойствах файла сохранились адрес почты, телефон или другой личный идентификатор.",
                "An email address, phone number or other personal identifier remains inside the file metadata.",
            ),
        ),
        ThreatKind::EditingSessionIds => (
            Text::new("Идентификаторы сеансов правки", "Editing session identifiers"),
            Text::new(
                "В документе записаны служебные метки версий и сессий редактирования, позволяющие связать разные копии файла.",
                "Revision and session identifiers remain in the document, allowing different copies to be correlated.",
            ),
        ),
        ThreatKind::CustomProperties => (
            Text::new("Пользовательские свойства файла", "Custom document properties"),
            Text::new(
                "В документе хранятся дополнительные именованные поля свойств с возможными внутренними пометками.",
                "The document stores additional named property fields that may carry internal notes.",
            ),
        ),
        ThreatKind::ImageGpsLocation => (
            Text::new("Координаты GPS в изображении", "GPS location in image"),
            Text::new(
                "Изображение содержит точные географические координаты места съёмки. Перед отправкой файла их стоит удалить.",
                "The image contains exact GPS coordinates showing where the photo was taken. Consider removing them before sharing.",
            ),
        ),
        ThreatKind::ImageCameraIdentity => (
            Text::new("Сведения о камере и устройстве", "Camera identity metadata"),
            Text::new(
                "В метаданных изображения сохранились модель камеры, серийный номер или дата съёмки.",
                "The image metadata retains the camera model, serial number or capture timestamp.",
            ),
        ),
        ThreatKind::ImageEmbeddedThumbnail => (
            Text::new("Встроенная миниатюра изображения", "Embedded image thumbnail"),
            Text::new(
                "Внутри файла изображения хранится уменьшенная копия; после кадрирования на ней может остаться удалённая часть снимка.",
                "The image stores an embedded thumbnail that may still show areas cropped out of the main photo.",
            ),
        ),
        ThreatKind::ImageHiddenMetadata => (
            Text::new("Скрытые метаданные изображения", "Hidden image metadata"),
            Text::new(
                "В изображении присутствуют дополнительные блоки сведений (EXIF, XMP или комментарии).",
                "The image carries extra metadata blocks such as EXIF, XMP or embedded comments.",
            ),
        ),
        // ---- Structural -----------------------------------------------------------------------
        ThreatKind::MalformedContainer => (
            Text::new("Повреждённая структура файла", "Malformed file structure"),
            Text::new(
                "Контейнер не соответствует стандарту, поэтому часть данных не удалось прочитать и проверить полностью.",
                "The container violates format rules, so part of its contents could not be parsed and fully inspected.",
            ),
        ),
        ThreatKind::UnusualCompression => (
            Text::new("Необычный метод сжатия", "Unusual compression method"),
            Text::new(
                "Часть архива сжата нестандартным способом и не могла быть надёжно распакована для проверки.",
                "An archive member uses an unusual compression method and could not be reliably unpacked for inspection.",
            ),
        ),
        ThreatKind::MacroEnabledContentType => (
            Text::new("Тип содержимого с поддержкой макросов", "Macro-enabled content type"),
            Text::new(
                "Внутренний заголовок документа объявляет поддержку макросов, даже если само расширение файла выглядит обычным.",
                "The document's internal manifest declares macro support even if the file name uses an ordinary extension.",
            ),
        ),
        ThreatKind::ContentTypeMismatch => (
            Text::new("Несоответствие типа и содержимого", "Content type mismatch"),
            Text::new(
                "Заявленный тип части файла расходится с её настоящим форматом; это затрудняет однозначную проверку.",
                "A part's declared type disagrees with its actual format, making consistent inspection harder.",
            ),
        ),
        ThreatKind::DisguisedExecutable => (
            Text::new("Исполняемый файл под видом документа", "Executable disguised as document"),
            Text::new(
                "Файл имеет содержимое программы или системного ярлыка вместо документа. Открывать его небезопасно.",
                "The file contains an executable program or system shortcut instead of a document. It is unsafe to open.",
            ),
        ),
        ThreatKind::UnsupportedFormat => (
            Text::new("Неподдерживаемый формат файла", "Unsupported file format"),
            Text::new(
                "Этот формат не распознаётся проверкой, поэтому его внутреннее содержимое не анализировалось.",
                "This format is not supported by the scanner, so its internal contents were not analysed.",
            ),
        ),
        ThreatKind::ScanLimitReached => (
            Text::new("Достигнут предел проверки", "Scan limit reached"),
            Text::new(
                "Файл слишком велик или сложен для полной проверки в отведённых пределах; часть данных осталась не просмотренной.",
                "The file exceeded a safety limit during inspection, so part of its contents could not be verified.",
            ),
        ),
        ThreatKind::EmbeddedFont => (
            Text::new("Встроенный шрифт", "Embedded font"),
            Text::new(
                "Внутри документа сохранены файлы шрифтов для одинакового отображения на разных устройствах.",
                "Font files are embedded inside the document to preserve visual layout across devices.",
            ),
        ),
        ThreatKind::CompressionBomb => (
            Text::new("Бомба сжатия (аномальный объём распаковки)", "Compression bomb"),
            Text::new(
                "Небольшой файл распаковывается в чрезмерно большой объём данных, способный переполнить память или диск.",
                "A small archive expands to an extreme size designed to exhaust memory or disk space.",
            ),
        ),
        ThreatKind::PathTraversal => (
            Text::new("Выход за пределы папки архива", "Archive path traversal"),
            Text::new(
                "Имя файла внутри архива содержит переход вверх по каталогам (../), что при распаковке может перезаписать чужие файлы.",
                "An archive entry path traverses parent directories (../), which could overwrite files outside the target folder.",
            ),
        ),
        ThreatKind::ParserDifferential => (
            Text::new("Неоднозначная структура файла", "Ambiguous file structure"),
            Text::new(
                "Файл составлен так, что разные программы могут прочитать из него разное содержимое (например, дубликаты имён).",
                "The file is structured so different readers can see different contents (such as duplicate entry names).",
            ),
        ),
        ThreatKind::XmlEntityAttack => (
            Text::new("Опасная конструкция XML", "Dangerous XML entity expansion"),
            Text::new(
                "В XML найдены внешние или многократно раскрывающиеся сущности, способные перегрузить память или обратиться к сторонним файлам.",
                "The XML contains external or recursive entity definitions that can exhaust memory or read outside files.",
            ),
        ),
        ThreatKind::OversizedImage => (
            Text::new("Чрезмерный размер изображения", "Oversized image dimensions"),
            Text::new(
                "Изображение заявляет аномально большие размеры, которые могут привести к нехватке памяти при открытии.",
                "An image declares excessive dimensions that can exhaust memory when decoded.",
            ),
        ),
        // ---- Encryption -----------------------------------------------------------------------
        ThreatKind::EncryptedDocument => (
            Text::new("Зашифрованный документ", "Encrypted document"),
            Text::new(
                "Содержимое защищено паролем и недоступно для проверки без него, поэтому результат неполный.",
                "The document is password-encrypted and cannot be inspected without the password, so the result is incomplete.",
            ),
        ),
        ThreatKind::EncryptedMember => (
            Text::new("Зашифрованная часть архива", "Encrypted archive member"),
            Text::new(
                "Одна или несколько частей внутри файла зашифрованы; проверить их содержимое без пароля невозможно.",
                "One or more entries inside the archive are encrypted and cannot be inspected without the password.",
            ),
        ),
        ThreatKind::DefaultPassword => (
            Text::new("Шифрование стандартным паролем офиса", "Default office password"),
            Text::new(
                "Файл зашифрован встроенным паролем, который офисные программы подставляют автоматически. Содержимое было расшифровано и проверено.",
                "The file was encrypted with a built-in password that office suites apply silently. It was decrypted and inspected here.",
            ),
        ),
    };
    let mut steps =
        vec![Text::new(format!("Обнаружено: {}.", title.ru), format!("Detected: {}.", title.en))];
    if !detail.is_empty() {
        let shown: String = detail.chars().take(LINE_CHARS).collect();
        steps.push(Text::new(format!("Деталь: {shown}"), format!("Detail: {shown}")));
    }
    steps.push(Text::new(
        "Ничего не запускалось и не загружалось: разбор статический.",
        "Nothing was run or fetched: the analysis is static.",
    ));
    let verdict = match kind {
        ThreatKind::ExternalHyperlink => Verdict::Harmless,
        ThreatKind::ImageGpsLocation
        | ThreatKind::SignedMacroProject
        | ThreatKind::HyperlinkBase => Verdict::Suspicious,
        _ => match kind.category() {
            Category::ActiveContent | Category::RemoteContent => Verdict::Hostile,
            Category::Concealment | Category::Structural | Category::Encryption => {
                Verdict::Suspicious
            }
            Category::PrivacyLeak => Verdict::Harmless,
        },
    };
    Explanation { verdict, title, summary, steps, iocs: Vec::new() }
}

// ---------------------------------------------------------------------------------------------
// The calls that matter
// ---------------------------------------------------------------------------------------------

struct Call {
    /// Lower-case text looked for in the unfolded source.
    needle: &'static str,
    /// How it is listed among the indicators.
    shown: &'static str,
    /// The step, up to the quoted line.
    ru: &'static str,
    en: &'static str,
    /// Starts programs, downloads, writes files or changes the system.
    hostile: bool,
    /// Can send the user to an address.
    redirect: bool,
}

const fn call(
    needle: &'static str,
    shown: &'static str,
    ru: &'static str,
    en: &'static str,
    hostile: bool,
    redirect: bool,
) -> Call {
    Call { needle, shown, ru, en, hostile, redirect }
}

const CALLS: &[Call] = &[
    call(
        "wscript.shell",
        "WScript.Shell",
        "Создаёт оболочку Windows (WScript.Shell), через которую запускаются команды: ",
        "Creates the Windows shell (WScript.Shell) that runs commands: ",
        true,
        true,
    ),
    call(
        "shell.application",
        "Shell.Application",
        "Использует Shell.Application для запуска файлов и адресов: ",
        "Uses Shell.Application to open files and addresses: ",
        true,
        true,
    ),
    call(
        "shell(",
        "Shell()",
        "Запускает программу или команду: ",
        "Starts a program or command: ",
        true,
        true,
    ),
    call(
        "powershell",
        "powershell",
        "Вызывает PowerShell, мощную оболочку, любимую вредоносным кодом: ",
        "Calls PowerShell, the powerful shell malware favours: ",
        true,
        false,
    ),
    call(
        "cmd.exe",
        "cmd.exe",
        "Вызывает командную строку cmd.exe: ",
        "Calls the cmd.exe command line: ",
        true,
        true,
    ),
    call(
        "cmd /c",
        "cmd /c",
        "Выполняет одну команду через cmd: ",
        "Runs one command through cmd: ",
        true,
        true,
    ),
    call(
        "mshta",
        "mshta",
        "Запускает mshta, исполнитель HTML-приложений: ",
        "Starts mshta, the HTML-application host: ",
        true,
        false,
    ),
    call(
        "certutil",
        "certutil",
        "Использует certutil, которым обычно скачивают файлы: ",
        "Uses certutil, which is often abused to download files: ",
        true,
        false,
    ),
    call(
        "bitsadmin",
        "bitsadmin",
        "Использует bitsadmin для фоновой загрузки: ",
        "Uses bitsadmin for background downloads: ",
        true,
        false,
    ),
    call(
        "regsvr32",
        "regsvr32",
        "Запускает код через regsvr32: ",
        "Runs code through regsvr32: ",
        true,
        false,
    ),
    call(
        "rundll32",
        "rundll32",
        "Запускает функцию библиотеки через rundll32: ",
        "Runs a library function through rundll32: ",
        true,
        false,
    ),
    call(
        "urldownloadtofile",
        "URLDownloadToFile",
        "Скачивает файл из сети на диск: ",
        "Downloads a file from the network to disk: ",
        true,
        false,
    ),
    call(
        "xmlhttp",
        "XMLHTTP",
        "Отправляет сетевой запрос (XMLHTTP): ",
        "Sends a network request (XMLHTTP): ",
        true,
        false,
    ),
    call(
        "winhttp",
        "WinHttp",
        "Отправляет сетевой запрос (WinHttp): ",
        "Sends a network request (WinHttp): ",
        true,
        false,
    ),
    call(
        "adodb.stream",
        "ADODB.Stream",
        "Записывает полученные данные в файл (ADODB.Stream): ",
        "Writes received data to a file (ADODB.Stream): ",
        true,
        false,
    ),
    call(
        "followhyperlink",
        "FollowHyperlink",
        "Открывает адрес в браузере (FollowHyperlink): ",
        "Opens an address in the browser (FollowHyperlink): ",
        false,
        true,
    ),
    call(
        "openredirecturl",
        "openRedirectURL",
        "Процедура перенаправления openRedirectURL: ",
        "The redirect procedure openRedirectURL: ",
        false,
        true,
    ),
    call(
        "regwrite",
        "RegWrite",
        "Пишет в реестр Windows: ",
        "Writes to the Windows registry: ",
        true,
        false,
    ),
    call(
        "environ(",
        "Environ()",
        "Читает переменные окружения: ",
        "Reads environment variables: ",
        false,
        false,
    ),
    call(
        "createobject",
        "CreateObject",
        "Создаёт внешний COM-объект: ",
        "Creates an external COM object: ",
        false,
        false,
    ),
    call(
        "virtualalloc",
        "VirtualAlloc",
        "Выделяет исполняемую память для внедрения кода (VirtualAlloc): ",
        "Allocates executable memory for code injection (VirtualAlloc): ",
        true,
        false,
    ),
    call(
        "createthread",
        "CreateThread",
        "Создаёт поток для запуска кода в памяти (CreateThread): ",
        "Creates a thread to execute code in memory (CreateThread): ",
        true,
        false,
    ),
    call(
        "vbproject",
        "VBProject",
        "Обращается к исходному коду макросов и может менять его (VBProject): ",
        "Accesses macro source code and can modify it (VBProject): ",
        true,
        false,
    ),
    call(
        "kill ",
        "Kill",
        "Удаляет файл с диска (Kill): ",
        "Deletes a file from disk (Kill): ",
        true,
        false,
    ),
    call(
        "macscript",
        "MacScript",
        "Выполняет системную команду на macOS (MacScript): ",
        "Runs a system command on macOS (MacScript): ",
        true,
        false,
    ),
    call(
        "util.printf",
        "util.printf",
        "Использует функцию util.printf, известную по атакам на просмотрщики PDF: ",
        "Calls util.printf, known from PDF viewer exploits: ",
        true,
        false,
    ),
    call(
        "exec(",
        "EXEC()",
        "Выполняет внешнюю программу или команду (EXEC): ",
        "Runs an external program or command (EXEC): ",
        true,
        false,
    ),
    call(
        "call(",
        "CALL()",
        "Вызывает функцию системной библиотеки из макроса (CALL): ",
        "Calls a native library function from a macro (CALL): ",
        true,
        false,
    ),
    call(
        "systemshellexecute",
        "SystemShellExecute",
        "Запускает программу или адрес через систему (SystemShellExecute): ",
        "Launches a program or address via the system shell (SystemShellExecute): ",
        true,
        true,
    ),
    call(
        "os.system",
        "os.system",
        "Выполняет команду оболочки (os.system): ",
        "Runs a shell command (os.system): ",
        true,
        false,
    ),
    call(
        "subprocess",
        "subprocess",
        "Запускает внешний процесс (subprocess): ",
        "Spawns an external process (subprocess): ",
        true,
        false,
    ),
    call(
        "schtasks",
        "schtasks",
        "Создаёт или меняет задачу планировщика Windows (schtasks): ",
        "Creates or modifies a Windows scheduled task (schtasks): ",
        true,
        false,
    ),
    call(
        "wmic",
        "wmic",
        "Выполняет системную команду через WMI (wmic): ",
        "Runs a system command via WMI (wmic): ",
        true,
        false,
    ),
    call(
        "win32_process",
        "Win32_Process",
        "Создаёт процесс через WMI (Win32_Process): ",
        "Creates a process through WMI (Win32_Process): ",
        true,
        false,
    ),
    call(
        "savetofile",
        "SaveToFile",
        "Сохраняет данные на диск (SaveToFile): ",
        "Writes data to disk (SaveToFile): ",
        true,
        false,
    ),
];

/// Checks whether `needle` matches inside `lower` respecting word boundaries.
fn contains_call(lower: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let nbytes = needle.as_bytes();
    let hbytes = lower.as_bytes();
    let check_lead = nbytes.first().is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let check_trail = nbytes.last().is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let block_dot = matches!(needle, "exec(" | "call(");
    let mut from = 0usize;
    while let Some(rel) = lower.get(from..).and_then(|s| s.find(needle)) {
        let start = from + rel;
        let end = start + needle.len();
        let lead_ok = if check_lead && start > 0 {
            hbytes.get(start - 1).is_none_or(|b| {
                !b.is_ascii_alphanumeric() && *b != b'_' && !(block_dot && *b == b'.')
            })
        } else {
            true
        };
        let trail_ok = !check_trail
            || hbytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if lead_ok && trail_ok {
            return true;
        }
        let step = lower.get(start..).and_then(|s| s.chars().next()).map_or(1, char::len_utf8);
        from = start + step;
    }
    false
}

/// What a harmless macro is seen counting, in both Russian and English.
fn counted_things(lower: &str) -> Text {
    let names = [
        ("tables.count", "таблицы", "tables"),
        ("rows.count", "строки", "rows"),
        ("columns.count", "столбцы", "columns"),
        ("pages", "страницы", "pages"),
        ("paragraphs.count", "абзацы", "paragraphs"),
        ("words.count", "слова", "words"),
        ("sheets.count", "листы", "sheets"),
    ];
    let mut ru = Vec::new();
    let mut en = Vec::new();
    for (key, r, e) in names {
        if lower.contains(key) {
            ru.push(r);
            en.push(e);
        }
    }
    if ru.is_empty() {
        Text::new("элементы самого документа", "elements of the document itself")
    } else {
        Text::new(ru.join(", "), en.join(", "))
    }
}

fn conclusion(verdict: Verdict) -> Text {
    match verdict {
        Verdict::Harmless => Text::new(
            "Вывод: безобидно. Макрос не выходит за пределы документа.",
            "Conclusion: harmless. The macro stays inside the document.",
        ),
        Verdict::Suspicious => Text::new(
            "Вывод: подозрительно. Прямого вреда не видно, но доверять такому макросу нельзя.",
            "Conclusion: suspicious. No direct harm is visible, but such a macro should not be trusted.",
        ),
        Verdict::Hostile => Text::new(
            "Вывод: опасно. Макрос способен выполнить действия вне документа. Arca его не запускает.",
            "Conclusion: dangerous. The macro can act outside the document. Arca never runs it.",
        ),
    }
}

fn quoted(line: &str) -> String {
    if line.is_empty() { String::new() } else { format!("«{line}»") }
}

fn push_ioc(list: &mut Vec<Ioc>, kind: IocKind, value: &str) {
    let shown: String = value.chars().take(LINE_CHARS).collect();
    if shown.is_empty() || list.iter().any(|i| i.value == shown) {
        return;
    }
    list.push(Ioc { kind, value: shown });
}

fn first_line_with(source: &str, needle_lower: &str) -> String {
    source
        .lines()
        .find(|l| contains_call(&l.to_lowercase(), needle_lower))
        .map(|l| l.trim().chars().take(LINE_CHARS).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// Unfolding string tricks (text only; nothing is evaluated)
// ---------------------------------------------------------------------------------------------

/// Folds `Chr(104)` calls and `"a" & "b"` joins; returns the text and how many folds happened.
pub(crate) fn deobfuscate(source: &str) -> (String, usize) {
    let (step1, chr_count) = fold_chr(source);
    let (step2, join_count) = fold_joins(&step1);
    (step2, chr_count + join_count)
}

fn matches_ci(chars: &[char], at: usize, word: &str) -> bool {
    word.chars()
        .enumerate()
        .all(|(k, w)| chars.get(at + k).is_some_and(|c| c.to_ascii_lowercase() == w))
}

fn preceded_by_word(chars: &[char], at: usize) -> bool {
    at > 0 && chars.get(at - 1).is_some_and(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
}

/// Tries to read `Chr(n)` / `ChrW(n)` / `Chr$(n)` at `at`; returns the character and the index
/// after the closing parenthesis.
fn chr_call_at(chars: &[char], at: usize) -> Option<(char, usize)> {
    if !matches_ci(chars, at, "chr") || preceded_by_word(chars, at) {
        return None;
    }
    let mut j = at + 3;
    if chars.get(j).is_some_and(|c| c.eq_ignore_ascii_case(&'w') || c.eq_ignore_ascii_case(&'b')) {
        j += 1;
    }
    if chars.get(j) == Some(&'$') {
        j += 1;
    }
    if chars.get(j) != Some(&'(') {
        return None;
    }
    let mut k = j + 1;
    while chars.get(k) == Some(&' ') {
        k += 1;
    }
    let start = k;
    let mut code: u32 = 0;
    while let Some(d) = chars.get(k).and_then(|c| c.to_digit(10)) {
        code = code.saturating_mul(10).saturating_add(d);
        k += 1;
    }
    while chars.get(k) == Some(&' ') {
        k += 1;
    }
    if k == start || chars.get(k) != Some(&')') {
        return None;
    }
    // Only plain printable characters are folded; a quote or a control code stays a call.
    let ch = char::from_u32(code).filter(|c| (' '..='~').contains(c) && *c != '"')?;
    Some((ch, k + 1))
}

fn fold_chr(source: &str) -> (String, usize) {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut folds = 0;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if let Some((ch, next)) = chr_call_at(&chars, i) {
            out.push('"');
            out.push(ch);
            out.push('"');
            folds += 1;
            i = next;
        } else {
            out.push(c);
            i += 1;
        }
    }
    (out, folds)
}

fn fold_joins(source: &str) -> (String, usize) {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut folds = 0;
    let mut in_string = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c == '"' {
            if in_string && chars.get(i + 1) == Some(&'"') {
                out.push_str("\"\"");
                i += 2;
                continue;
            }
            if in_string {
                // A closing quote: is it followed by `& "` or `+ "`?
                let mut j = i + 1;
                while matches!(chars.get(j), Some(' ' | '\t')) {
                    j += 1;
                }
                if matches!(chars.get(j), Some('&' | '+')) {
                    let mut k = j + 1;
                    while matches!(chars.get(k), Some(' ' | '\t')) {
                        k += 1;
                    }
                    if chars.get(k) == Some(&'"') {
                        folds += 1;
                        i = k + 1;
                        continue;
                    }
                }
            }
            in_string = !in_string;
        }
        out.push(c);
        i += 1;
    }
    (out, folds)
}

// ---------------------------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------------------------

fn find_urls(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found: Vec<String> = Vec::new();
    for scheme in ["http://", "https://", "ftp://"] {
        let mut from = 0;
        while let Some(pos) = lower.get(from..).and_then(|rest| rest.find(scheme)) {
            let start = from + pos;
            let url: String = text
                .get(start..)
                .unwrap_or_default()
                .chars()
                .take_while(|c| {
                    !c.is_whitespace() && !matches!(c, '"' | '\'' | ')' | '<' | '>' | ',')
                })
                .collect();
            let url = url.trim_end_matches(['.', ';']).to_owned();
            if url.len() > scheme.len() && !found.contains(&url) {
                found.push(url);
            }
            from = start + scheme.len();
        }
    }
    found
}

fn find_uncs(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut from = 0;
    while let Some(pos) = text.get(from..).and_then(|rest| rest.find("\\\\")) {
        let start = from + pos;
        let path: String = text
            .get(start..)
            .unwrap_or_default()
            .chars()
            .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ')'))
            .collect();
        let host_ok = path.chars().nth(2).is_some_and(char::is_alphanumeric);
        if host_ok && !found.contains(&path) {
            found.push(path);
        }
        from = start + 2;
    }
    found
}

#[cfg(test)]
mod tests;
