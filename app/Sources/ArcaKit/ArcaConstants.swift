// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import ArcaCore

/// The constants of `arca.h` in the types the functions use.
///
/// Swift imports a C `enum` that has no fixed underlying type as a struct whose `rawValue` is
/// unsigned, while every `arca_*` function returns its status as `int32_t`; and it imports a
/// `#define` as `Int32`. Converting here, in one place, keeps the rest of the code free of
/// `Int32`/`UInt32` mismatches and does not depend on how the importer chose the type.
enum ArcaStatusCode {
    static let ok = Int32(ARCA_STATUS_OK.rawValue)
    static let cancelled = Int32(ARCA_STATUS_CANCELLED.rawValue)
    static let timeout = Int32(ARCA_STATUS_TIMEOUT.rawValue)
    static let tooLarge = Int32(ARCA_STATUS_TOO_LARGE.rawValue)
    static let rejected = Int32(ARCA_STATUS_REJECTED.rawValue)
    static let unsupported = Int32(ARCA_STATUS_UNSUPPORTED.rawValue)
    static let encrypted = Int32(ARCA_STATUS_ENCRYPTED.rawValue)
    static let failed = Int32(ARCA_STATUS_FAILED.rawValue)
    static let resourceLimit = Int32(ARCA_STATUS_RESOURCE_LIMIT.rawValue)
    static let fault = Int32(ARCA_STATUS_FAULT.rawValue)
    static let badHandle = Int32(ARCA_STATUS_BAD_HANDLE.rawValue)
    static let io = Int32(ARCA_STATUS_IO.rawValue)
    static let badArgument = Int32(ARCA_STATUS_BAD_ARGUMENT.rawValue)
    static let notReady = Int32(ARCA_STATUS_NOT_READY.rawValue)
    static let wrongPassword = Int32(ARCA_STATUS_WRONG_PASSWORD.rawValue)
    static let decryptedCopyRefused = Int32(ARCA_STATUS_DECRYPTED_COPY_REFUSED.rawValue)
}

/// Operation codes of `arca_run` (`ARCA_OP_*`) as `Int32`.
///
/// Extends the C `ArcaOp` type from `ArcaCore` without shadowing it, so callers can use
/// `ArcaOp.scan` etc. directly as `Int32` values matching `arca_run`'s signature.
public extension ArcaOp {
    /// Threat scan; output is a JSON report (`ARCA_OP_SCAN`).
    static let scan = Int32(ARCA_OP_SCAN.rawValue)
    /// Produce a clean document copy (`ARCA_OP_SANITIZE`).
    static let sanitize = Int32(ARCA_OP_SANITIZE.rawValue)
    /// Extract structured read-only preview (`ARCA_OP_PREVIEW`).
    static let preview = Int32(ARCA_OP_PREVIEW.rawValue)
    /// Render vector primitives of a specific page (`ARCA_OP_RENDER`).
    static let render = Int32(ARCA_OP_RENDER.rawValue)
    /// Decode an embedded picture into premultiplied RGBA (`ARCA_OP_IMAGE`).
    static let image = Int32(ARCA_OP_IMAGE.rawValue)
}

/// Flags of `arca_run` (`ARCA_FLAG_*`).
///
/// Each value is built from the single-literal macros: a macro that ORs several others is not
/// always imported into Swift, so `ARCA_FLAG_SANITIZE_ALL` itself is not used.
public enum ArcaFlag {
    /// Sanitize: accept tracked revisions.
    public static let acceptRevisions = Int32(ARCA_FLAG_ACCEPT_REVISIONS)
    /// Sanitize: remove comments.
    public static let removeComments = Int32(ARCA_FLAG_REMOVE_COMMENTS)
    /// Sanitize: strip document properties and personal metadata.
    public static let stripMetadata = Int32(ARCA_FLAG_STRIP_METADATA)
    /// Sanitize: remove custom XML parts.
    public static let removeCustomXML = Int32(ARCA_FLAG_REMOVE_CUSTOM_XML)
    /// Sanitize: retain up to 16 megapixels for pictures instead of 4 megapixels
    /// (`ARCA_FLAG_FULL_SIZE`); not part of `sanitizeAll`.
    public static let fullSize = Int32(ARCA_FLAG_FULL_SIZE)
    /// Sanitize: the user agreed that the copy of a document opened with a password is not encrypted
    /// (`ARCA_FLAG_ALLOW_DECRYPTED_COPY`); not part of `sanitizeAll`.
    public static let allowDecryptedCopy = Int32(ARCA_FLAG_ALLOW_DECRYPTED_COPY)
    /// Sanitize: all standard cleaning rules (`ARCA_FLAG_SANITIZE_ALL`).
    public static let sanitizeAll = acceptRevisions | removeComments | stripMetadata | removeCustomXML
    /// Preview: also extract text/sheets/slides marked as hidden (`ARCA_FLAG_REVEAL_HIDDEN`).
    public static let revealHidden = Int32(ARCA_FLAG_REVEAL_HIDDEN)
    /// Preview: all preview flags combined (`ARCA_FLAG_PREVIEW_ALL`, currently equal to `revealHidden`).
    public static let previewAll = revealHidden
    /// Render: the low 24 bits of the flags carry the page number.
    public static let pageMask = UInt32(ARCA_FLAG_PAGE_MASK)
}
