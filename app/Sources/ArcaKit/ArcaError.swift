// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation
import ArcaCore

/// Strongly-typed error states emitted by the Arca security engine.
///
/// Mirrors the core `ArcaStatus` / `arca_engine::Status` enum.
public enum ArcaError: Int32, Error, Equatable, Sendable, LocalizedError {
    /// Operation succeeded (not an error).
    case ok = 0
    /// The user explicitly cancelled the ongoing operation.
    case cancelled = 1
    /// Wall-clock timeout exceeded.
    case timeout = 2
    /// Input document exceeds the device or configured limit.
    case tooLarge = 3
    /// Document is hostile, malformed, or rejected by sandbox policy.
    case rejected = 4
    /// Requested operation is unsupported for this format.
    case unsupported = 5
    /// Document is encrypted and requires a password.
    case encrypted = 6
    /// Operation failed after acceptance (e.g. sanitization verification failed).
    case failed = 7
    /// Isolated parser exceeded its processing or memory limit.
    case resourceLimit = 8
    /// Internal viewer engine fault.
    case fault = 9
    /// Handle does not correspond to an active document, job, or outcome.
    case badHandle = 10
    /// I/O error reading from or writing to the filesystem or stream.
    case io = 11
    /// Invalid argument supplied to the engine.
    case badArgument = 12
    /// Engine has not been initialized.
    case notReady = 13
    /// Provided password failed to decrypt the document.
    case wrongPassword = 14
    /// The clean copy of a document opened with a password would not be encrypted; ask first.
    case decryptedCopyRefused = 15
    /// Unknown error status code.
    case unknown = -1

    /// Creates an `ArcaError` from a raw status integer.
    public init(code: Int32) {
        if let err = ArcaError(rawValue: abs(code)) {
            self = err
        } else {
            self = .unknown
        }
    }

    /// Creates an `ArcaError` from an `int64_t` handle or negative status return.
    public init(handleOrCode: Int64) {
        if handleOrCode < 0 {
            self.init(code: Int32(-handleOrCode))
        } else {
            self = .ok
        }
    }

    /// Human-readable localized description.
    public var errorDescription: String? {
        switch self {
        case .ok:
            return "Completed."
        case .cancelled:
            return "Cancelled."
        case .timeout:
            return "Opening took too long and was stopped."
        case .tooLarge:
            return "This file is too large to open."
        case .rejected:
            return "This file could not be opened because it looks unsafe or damaged."
        case .unsupported:
            return "This file format is not supported."
        case .encrypted:
            return "This document is locked with a password."
        case .failed:
            return "The document could not be processed."
        case .resourceLimit:
            return "This file requires too much memory to open safely."
        case .fault:
            return "Arca encountered an internal error."
        case .badHandle:
            return "This document is no longer open."
        case .io:
            return "The file could not be read or saved."
        case .badArgument:
            return "An invalid request was passed to the viewer."
        case .notReady:
            return "Arca is still getting ready. Try again in a moment."
        case .wrongPassword:
            return "That password did not open this document."
        case .decryptedCopyRefused:
            return "Confirm that the clean copy can be saved without a password."
        case .unknown:
            return "Arca could not finish this action."
        }
    }
}
