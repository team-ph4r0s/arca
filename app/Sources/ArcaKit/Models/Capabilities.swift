// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// What the engine can do with each document format, mirroring Android's `Capabilities.java`
/// (`crates/arca-preview/src/detect.rs` and `crates/arca-xray/src/sanitize/mod.rs`).
///
/// The UI uses these sets to enable actions only where the operation exists; the engine still
/// answers `UNSUPPORTED` cleanly if a list and the engine ever disagree.
public enum Capabilities: Sendable {
    /// Raster picture formats decoded in the sandbox (PNG, JPEG, GIF, BMP, WebP, TIFF).
    public static let pictureFormats: Set<String> = [
        "Png", "Jpeg", "Gif", "Bmp", "Webp", "Tiff"
    ]

    /// Visio drawing formats (drawn flat; 3-D effects are not rendered).
    public static let visioFormats: Set<String> = [
        "Vsdx", "Vsdm", "VisioTemplateOrStencil", "Vsd"
    ]

    /// Slide presentation formats.
    public static let presentationFormats: Set<String> = [
        "Pptx", "Pptm", "Ppsx", "Ppsm", "Potx", "Potm", "Odp", "Ppt"
    ]

    /// Formats for which the engine can build a safe preview.
    public static let previewFormats: Set<String> = [
        // OOXML
        "Docx", "Docm", "Dotx", "Dotm",
        "Xlsx", "Xlsm", "Xltx", "Xltm", "Xlam",
        "Pptx", "Pptm", "Ppsx", "Ppsm", "Potx", "Potm",
        // Visio: shape text, data, links and connections (page view draws geometry)
        "Vsdx", "Vsdm", "VisioTemplateOrStencil",
        // OpenDocument
        "Odt", "Ods", "Odp",
        // Legacy binary Office, PDF and Outlook messages
        "Doc", "Xls", "Ppt", "Pdf", "Msg",
        // Binary Visio: shape text per page
        "Vsd",
        // Access: tables, schema, indexes and relationships (page view draws the diagram)
        "AccessJet3", "AccessJet4", "AccessAce",
        // Raster pictures: decoded in the sandbox, reduced, metadata stripped
        "Png", "Jpeg", "Gif", "Bmp", "Webp", "Tiff",
        // Vector graphics and raw RFC 5322 / MIME email messages
        "Svg", "Eml",
        // MMS / messaging text payloads (MediaContainer is scan-only)
        "Smil", "Vcard", "Icalendar",
        // Plain and structured text
        "Rtf", "PlainText", "Csv", "Tsv", "Markdown"
    ]

    /// Formats that can be drawn page by page (PDF, SVG, slides, sheets, Visio, Access
    /// relationship diagrams, and laid-out text documents).
    public static let renderFormats: Set<String> = [
        "Pdf", "Svg",
        "Docx", "Docm", "Dotx", "Dotm", "Odt", "Rtf", "Doc",
        "Pptx", "Pptm", "Ppsx", "Ppsm", "Potx", "Potm", "Odp", "Ppt",
        "Xlsx", "Xlsm", "Xltx", "Xltm", "Ods", "Xls",
        "Vsdx", "Vsdm", "VisioTemplateOrStencil", "Vsd",
        "AccessJet3", "AccessJet4", "AccessAce"
    ]

    /// Formats whose primary view is the page or canvas layout rather than extracted text or a
    /// grid view: PDF, presentations, Visio drawings, OpenDocument graphics, Access relationship
    /// diagrams, and SVG.
    public static let preferPagesFormats: Set<String> = [
        "Pdf",
        "Pptx", "Pptm", "Ppsx", "Ppsm", "Potx", "Potm", "Odp", "Ppt",
        "Vsdx", "Vsdm", "VisioTemplateOrStencil", "Vsd",
        "Odg",
        "AccessJet3", "AccessJet4", "AccessAce",
        "Svg"
    ]

    /// Formats the engine can rebuild as a sterile copy.
    ///
    /// `Eml`, like `Msg`, is preview-only until the Rust core implements sanitization.
    public static let sanitizeFormats: Set<String> = [
        "Docx", "Docm", "Dotx", "Dotm",
        "Xlsx", "Xlsm", "Xltx", "Xltm", "Xlam",
        "Pptx", "Pptm", "Ppsx", "Ppsm", "Potx", "Potm",
        "Vsdx", "Vsdm", "VisioTemplateOrStencil",
        "Odt", "Ods", "Odp", "Odg", "OdfOther",
        // PDF is rebuilt from its pages; SVG is rebuilt as sterile vector markup
        "Pdf", "Svg",
        // Binary Office formats and RTF are written out as .docx / .xlsx / .pptx
        "Doc", "Xls", "Ppt", "Rtf",
        // Raster pictures are written out as a new PNG from decoded pixels
        "Png", "Jpeg", "Gif", "Bmp", "Webp", "Tiff"
    ]

    /// Whether the engine can build a safe preview of `format`.
    public static func canPreview(_ format: String) -> Bool {
        previewFormats.contains(format)
    }

    /// Whether the engine can draw `format` page by page.
    public static func canRender(_ format: String) -> Bool {
        renderFormats.contains(format)
    }

    /// Whether the engine can rebuild `format` as a sterile copy.
    public static func canSanitize(_ format: String) -> Bool {
        sanitizeFormats.contains(format)
    }

    /// Whether `format` is a slide presentation.
    public static func isPresentation(_ format: String) -> Bool {
        presentationFormats.contains(format)
    }

    /// Whether `format` is a Visio drawing (whose page view notes that 3-D effects are omitted).
    public static func isVisio(_ format: String) -> Bool {
        visioFormats.contains(format)
    }

    /// Whether `format` is a raster picture file (PNG, JPEG, GIF, BMP, WebP, TIFF).
    public static func isPictureFormat(_ format: String) -> Bool {
        pictureFormats.contains(format)
    }

    /// Whether `format` should open in the page/canvas view by default instead of the text or
    /// grid view. Returns `false` for text, spreadsheets, email messages, raster pictures, and
    /// unknown formats.
    public static func preferPages(_ format: String) -> Bool {
        preferPagesFormats.contains(format)
    }
}
