// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import Foundation
import ArcaCore
#if canImport(Security)
import Security
#endif

/// Manages the optional, locally persisted 36-byte Patron Passport record.
///
/// Local statistics are ON by default on fresh installs and can be switched off
/// at any time. When enabled, the 36-byte binary payload is stored in the
/// device-only Keychain (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, never
/// backed up or synced), with a backup-excluded, file-protected fallback only
/// if Keychain is unavailable. Switching statistics off immediately wipes all
/// stored counters.
public actor PatronStore {
    /// UserDefaults key controlling optional local statistics (default: `true`).
    public static let enabledKey = "arca.stats.enabled"

    private static let recordLength = 36
    private static let keychainService = "org.arca.viewer.patron"
    private static let keychainAccount = "patron_record_v1"
    private static let recordFileName = "patron_record.bin"

    private let fileURL: URL
    private let defaults: UserDefaults
    private var cachedRecord: Data?

    public init(fileManager: FileManager = .default, userDefaults: UserDefaults = .standard) {
        let appSupport = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.temporaryDirectory
        let dir = appSupport.appendingPathComponent("Arca", isDirectory: true)
        try? fileManager.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent(Self.recordFileName)
        self.fileURL = url
        self.defaults = userDefaults

        if userDefaults.object(forKey: Self.enabledKey) as? Bool == false {
            if userDefaults === UserDefaults.standard {
                Self.deleteDeviceOnly(service: Self.keychainService, account: Self.keychainAccount)
            }
            try? fileManager.removeItem(at: url)
        }
    }

    /// Whether optional local statistics are enabled (`true` by default).
    public var isEnabled: Bool {
        defaults.object(forKey: Self.enabledKey) as? Bool ?? true
    }

    /// Enables or disables optional local statistics.
    /// When set to `false`, all stored counters are wiped immediately.
    public func setEnabled(_ enabled: Bool) {
        defaults.set(enabled, forKey: Self.enabledKey)
        if !enabled {
            reset()
        }
    }

    /// Loads the current 36-byte record, or returns an empty `Data` when disabled or fresh.
    public func loadRecord() -> Data {
        guard isEnabled else {
            cachedRecord = nil
            return Data()
        }
        if let cached = cachedRecord {
            return cached
        }
        if defaults === UserDefaults.standard,
           let keychainData = Self.readDeviceOnly(service: Self.keychainService, account: Self.keychainAccount),
           keychainData.count == Self.recordLength {
            cachedRecord = keychainData
            return keychainData
        }
        guard let data = try? Data(contentsOf: fileURL), data.count == Self.recordLength else {
            return Data()
        }
        if defaults === UserDefaults.standard,
           Self.writeDeviceOnly(data, service: Self.keychainService, account: Self.keychainAccount) {
            try? FileManager.default.removeItem(at: fileURL)
        }
        cachedRecord = data
        return data
    }

    /// Updates the record after opening a document, strictly guarded by `isEnabled`.
    public func recordDocumentOpened(trackers: Int, active: Int) {
        guard isEnabled else {
            cachedRecord = nil
            return
        }
        let current = loadRecord()
        let today = Int32(clamping: Int(Date().timeIntervalSince1970 / 86400.0))

        var buf = ArcaBuffer(data: nil, len: 0)
        let status = current.withUnsafeBytes { ptr -> Int32 in
            let base = ptr.baseAddress?.assumingMemoryBound(to: UInt8.self)
            return arca_passport_update(
                base,
                ptr.count,
                today,
                Int32(clamping: trackers),
                Int32(clamping: active),
                &buf
            )
        }

        guard status == ArcaStatusCode.ok, let dataPtr = buf.data, buf.len == Self.recordLength else {
            arca_buffer_free(buf)
            return
        }

        let updated = Data(bytes: dataPtr, count: buf.len)
        arca_buffer_free(buf)

        cachedRecord = updated
        persist(updated)
    }

    /// Immediately resets and wipes the local patron statistics from memory, Keychain, and disk.
    public func reset() {
        cachedRecord = nil
        if defaults === UserDefaults.standard {
            Self.deleteDeviceOnly(service: Self.keychainService, account: Self.keychainAccount)
        }
        try? FileManager.default.removeItem(at: fileURL)
    }

    // MARK: - Persistence

    private func persist(_ data: Data) {
        if defaults === UserDefaults.standard,
           Self.writeDeviceOnly(data, service: Self.keychainService, account: Self.keychainAccount) {
            try? FileManager.default.removeItem(at: fileURL)
            return
        }
        var options: Data.WritingOptions = [.atomic]
        #if os(iOS) || os(tvOS) || os(watchOS)
        options.insert(.completeFileProtection)
        #endif
        try? data.write(to: fileURL, options: options)
        var targetURL = fileURL
        var resourceValues = URLResourceValues()
        resourceValues.isExcludedFromBackup = true
        try? targetURL.setResourceValues(resourceValues)
    }

    // MARK: - Shared Device-Only Keychain Helpers

    static func deleteDefaultStorage(fileManager: FileManager = .default) {
        deleteDeviceOnly(service: keychainService, account: keychainAccount)
        let appSupport = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.temporaryDirectory
        let url = appSupport
            .appendingPathComponent("Arca", isDirectory: true)
            .appendingPathComponent(recordFileName)
        try? fileManager.removeItem(at: url)
    }

    static func readDeviceOnly(service: String, account: String) -> Data? {
        #if canImport(Security)
        var query = baseQuery(service: service, account: account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne

        var item: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess else {
            return nil
        }
        return item as? Data
        #else
        return nil
        #endif
    }

    @discardableResult
    static func writeDeviceOnly(_ data: Data, service: String, account: String) -> Bool {
        #if canImport(Security)
        deleteDeviceOnly(service: service, account: account)
        var attributes = baseQuery(service: service, account: account)
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        return SecItemAdd(attributes as CFDictionary, nil) == errSecSuccess
        #else
        return false
        #endif
    }

    static func deleteDeviceOnly(service: String, account: String) {
        #if canImport(Security)
        SecItemDelete(baseQuery(service: service, account: account) as CFDictionary)
        #endif
    }

    #if canImport(Security)
    private static func baseQuery(service: String, account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: false
        ]
    }
    #endif
}
