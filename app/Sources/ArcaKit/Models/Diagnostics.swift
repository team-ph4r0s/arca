// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation

/// Technical diagnostics and resource utilization metrics for an executed run.
public struct RunDiagnostics: Decodable, Sendable, Equatable {
    public let status: Int
    public let statusName: String
    public let message: String
    public let fuel: Int64
    public let fuelLimit: Int64
    public let peakMemory: Int64
    public let slices: Int64
    public let wallMs: Int64
    /// 0=not encrypted, 1=unlocked with password, 2=unlocked without password.
    public let unlock: Int

    private enum CodingKeys: String, CodingKey {
        case status, statusName, message, unlock, stats
    }

    private struct Stats: Codable {
        let fuel: Int64?
        let fuelLimit: Int64?
        let peakMemory: Int64?
        let slices: Int64?
        let wallMs: Int64?
    }

    /// Memberwise initializer (a struct with a custom `init(from:)` gets none synthesized).
    public init(
        status: Int = 0,
        statusName: String = "",
        message: String = "",
        fuel: Int64 = 0,
        fuelLimit: Int64 = 0,
        peakMemory: Int64 = 0,
        slices: Int64 = 0,
        wallMs: Int64 = 0,
        unlock: Int = 0
    ) {
        self.status = status
        self.statusName = statusName
        self.message = message
        self.fuel = fuel
        self.fuelLimit = fuelLimit
        self.peakMemory = peakMemory
        self.slices = slices
        self.wallMs = wallMs
        self.unlock = unlock
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        status = try c.decodeIfPresent(Int.self, forKey: .status) ?? 0
        statusName = try c.decodeIfPresent(String.self, forKey: .statusName) ?? ""
        message = try c.decodeIfPresent(String.self, forKey: .message) ?? ""
        unlock = try c.decodeIfPresent(Int.self, forKey: .unlock) ?? 0

        let st = try c.decodeIfPresent(Stats.self, forKey: .stats)
        fuel = st?.fuel ?? 0
        fuelLimit = st?.fuelLimit ?? 0
        peakMemory = st?.peakMemory ?? 0
        slices = st?.slices ?? 0
        wallMs = st?.wallMs ?? 0
    }
}

/// One step in the engine self-test suite.
public struct SelfTestStep: Codable, Sendable, Equatable, Identifiable {
    public var id: String { name }

    public let name: String
    public let isOk: Bool
    public let durationMs: Int64
    public let detail: String

    enum CodingKeys: String, CodingKey {
        case name
        case isOk = "ok"
        case durationMs = "ms"
        case detail
    }
}

/// Complete diagnostic report of the built-in self-test run.
public struct SelfTestReport: Codable, Sendable, Equatable {
    public let isOk: Bool
    public let guestSha256: String
    public let steps: [SelfTestStep]

    enum CodingKeys: String, CodingKey {
        case isOk = "ok"
        case guestSha256
        case steps
    }
}

/// Static facts about the engine build and host platform.
public struct EngineFacts: Codable, Sendable, Equatable {
    public let engine: String
    public let sandboxVersion: String
    public let abi: Int
    public let guestSha256: String
    public let arch: String
    public let os: String
    public let appName: String
    public let maxInputBytes: Int64
    public let maxMemoryBytes: Int64

    enum CodingKeys: String, CodingKey {
        case engine, sandboxVersion, abi, guestSha256, arch, os, appName, maxInputBytes, maxMemoryBytes
    }

    public init(
        engine: String,
        sandboxVersion: String = "",
        abi: Int,
        guestSha256: String,
        arch: String,
        os: String,
        appName: String,
        maxInputBytes: Int64,
        maxMemoryBytes: Int64
    ) {
        self.engine = engine
        self.sandboxVersion = sandboxVersion
        self.abi = abi
        self.guestSha256 = guestSha256
        self.arch = arch
        self.os = os
        self.appName = appName
        self.maxInputBytes = maxInputBytes
        self.maxMemoryBytes = maxMemoryBytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        engine = try c.decodeIfPresent(String.self, forKey: .engine) ?? ""
        sandboxVersion = try c.decodeIfPresent(String.self, forKey: .sandboxVersion) ?? ""
        abi = try c.decodeIfPresent(Int.self, forKey: .abi) ?? 0
        guestSha256 = try c.decodeIfPresent(String.self, forKey: .guestSha256) ?? ""
        arch = try c.decodeIfPresent(String.self, forKey: .arch) ?? ""
        os = try c.decodeIfPresent(String.self, forKey: .os) ?? ""
        appName = try c.decodeIfPresent(String.self, forKey: .appName) ?? ""
        maxInputBytes = try c.decodeIfPresent(Int64.self, forKey: .maxInputBytes) ?? 0
        maxMemoryBytes = try c.decodeIfPresent(Int64.self, forKey: .maxMemoryBytes) ?? 0
    }
}

/// Camera EXIF metadata extracted safely by the parser (never passed to iOS CoreImage).
public struct ExifFacts: Codable, Sendable, Equatable {
    public let make: String
    public let model: String
    public let software: String
    public let datetime: String
    public let artist: String
    public let copyright: String
    public let owner: String
    public let orientation: Int
    public let hasSerial: Bool
    public let hasMakerNote: Bool
    public let hasThumbnail: Bool
    public let hasGps: Bool
    public let position: String?
    /// Whether a free-text field (description, user comment, or Windows metadata) is present.
    public let hasFreeText: Bool

    enum CodingKeys: String, CodingKey {
        case make, model, software, datetime, artist, copyright, owner, orientation
        case hasSerial = "serial"
        case hasMakerNote = "makerNote"
        case hasThumbnail = "thumbnail"
        case hasGps = "gps"
        case position
        case hasFreeText = "freeText"
    }

    public init(
        make: String = "",
        model: String = "",
        software: String = "",
        datetime: String = "",
        artist: String = "",
        copyright: String = "",
        owner: String = "",
        orientation: Int = 1,
        hasSerial: Bool = false,
        hasMakerNote: Bool = false,
        hasThumbnail: Bool = false,
        hasGps: Bool = false,
        position: String? = nil,
        hasFreeText: Bool = false
    ) {
        self.make = make
        self.model = model
        self.software = software
        self.datetime = datetime
        self.artist = artist
        self.copyright = copyright
        self.owner = owner
        self.orientation = orientation
        self.hasSerial = hasSerial
        self.hasMakerNote = hasMakerNote
        self.hasThumbnail = hasThumbnail
        self.hasGps = hasGps
        self.position = position
        self.hasFreeText = hasFreeText
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        make = try c.decodeIfPresent(String.self, forKey: .make) ?? ""
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? ""
        software = try c.decodeIfPresent(String.self, forKey: .software) ?? ""
        datetime = try c.decodeIfPresent(String.self, forKey: .datetime) ?? ""
        artist = try c.decodeIfPresent(String.self, forKey: .artist) ?? ""
        copyright = try c.decodeIfPresent(String.self, forKey: .copyright) ?? ""
        owner = try c.decodeIfPresent(String.self, forKey: .owner) ?? ""
        let rawOrientation = try c.decodeIfPresent(Int.self, forKey: .orientation) ?? 1
        orientation = max(1, min(8, rawOrientation))
        hasSerial = try c.decodeIfPresent(Bool.self, forKey: .hasSerial) ?? false
        hasMakerNote = try c.decodeIfPresent(Bool.self, forKey: .hasMakerNote) ?? false
        hasThumbnail = try c.decodeIfPresent(Bool.self, forKey: .hasThumbnail) ?? false
        hasGps = try c.decodeIfPresent(Bool.self, forKey: .hasGps) ?? false
        position = try c.decodeIfPresent(String.self, forKey: .position)
        hasFreeText = try c.decodeIfPresent(Bool.self, forKey: .hasFreeText) ?? false
    }
}

/// Metadata describing an image rasterized by the sandbox.
public struct ImageFacts: Codable, Sendable, Equatable {
    /// Raster picture format: `"Png"`, `"Jpeg"`, `"Gif"`, `"Bmp"`, `"Webp"`, or `"Tiff"`.
    public let format: String
    public let width: Int
    public let height: Int
    public let srcWidth: Int
    public let srcHeight: Int
    public let bits: Int
    public let flags: Int
    public let frames: Int
    public let trailingBytes: Int64
    public let metadataBytes: Int64
    /// Bytes that no decoder could explain (private chunks, gaps, or non-zero padding).
    public let unaccountedBytes: Int64
    public let exif: ExifFacts?

    enum CodingKeys: String, CodingKey {
        case format, width, height, srcWidth, srcHeight, bits, flags, frames
        case trailingBytes = "trailing"
        case metadataBytes
        case unaccountedBytes = "unaccounted"
        case exif
    }

    public init(
        format: String = "",
        width: Int = 0,
        height: Int = 0,
        srcWidth: Int = 0,
        srcHeight: Int = 0,
        bits: Int = 0,
        flags: Int = 0,
        frames: Int = 1,
        trailingBytes: Int64 = 0,
        metadataBytes: Int64 = 0,
        unaccountedBytes: Int64 = 0,
        exif: ExifFacts? = nil
    ) {
        self.format = format
        self.width = width
        self.height = height
        self.srcWidth = srcWidth
        self.srcHeight = srcHeight
        self.bits = bits
        self.flags = flags
        self.frames = max(1, frames)
        self.trailingBytes = trailingBytes
        self.metadataBytes = metadataBytes
        self.unaccountedBytes = unaccountedBytes
        self.exif = exif
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        format = try c.decodeIfPresent(String.self, forKey: .format) ?? ""
        width = try c.decodeIfPresent(Int.self, forKey: .width) ?? 0
        height = try c.decodeIfPresent(Int.self, forKey: .height) ?? 0
        srcWidth = try c.decodeIfPresent(Int.self, forKey: .srcWidth) ?? 0
        srcHeight = try c.decodeIfPresent(Int.self, forKey: .srcHeight) ?? 0
        bits = try c.decodeIfPresent(Int.self, forKey: .bits) ?? 0
        flags = try c.decodeIfPresent(Int.self, forKey: .flags) ?? 0
        let rawFrames = try c.decodeIfPresent(Int.self, forKey: .frames) ?? 1
        frames = max(1, rawFrames)
        trailingBytes = try c.decodeIfPresent(Int64.self, forKey: .trailingBytes) ?? 0
        metadataBytes = try c.decodeIfPresent(Int64.self, forKey: .metadataBytes) ?? 0
        unaccountedBytes = try c.decodeIfPresent(Int64.self, forKey: .unaccountedBytes) ?? 0
        exif = try c.decodeIfPresent(ExifFacts.self, forKey: .exif)
    }
}

/// Fully decoded, sandboxed image raster (premultiplied RGBA).
public struct DecodedImage: Sendable {
    public let facts: ImageFacts
    /// Premultiplied RGBA pixels (4 bytes per pixel: [R, G, B, A]).
    public let rgbaPixels: Data

    public init(facts: ImageFacts, rgbaPixels: Data) {
        self.facts = facts
        self.rgbaPixels = rgbaPixels
    }
}
