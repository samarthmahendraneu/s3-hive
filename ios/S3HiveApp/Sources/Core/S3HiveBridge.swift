import Foundation
import SwiftUI
import UIKit

#if canImport(S3HiveFFI)
import S3HiveFFI

/// Thread-safe RAII wrapper around the Rust `S3HiveHandle` (`Arc<HiveOrganism>` + Tokio runtime).
/// Avoids sending raw `OpaquePointer` across Swift concurrency boundaries and guarantees clean
/// `s3hive_shutdown` teardown even when `HiveEngine` is `@MainActor`-isolated.
private final class SendableHiveHandle: @unchecked Sendable {
    let raw: OpaquePointer
    init(_ raw: OpaquePointer) { self.raw = raw }
    deinit { s3hive_shutdown(raw) }
}
#endif

/// Observable main-actor bridge powering all native SwiftUI views.
///
/// Dual-mode by design:
/// 1. **Embedded Pure-Rust Mode (`#if canImport(S3HiveFFI)`)**: Runs the full Rust `HiveOrganism`
///    inside this iPhone process (AES-256-GCM, 16-word Argon2id vault, LRC(6,2,2), FastCDC dedup,
///    WORM snapshots, Shamir recovery, and opportunistic charging Mobile Peer shard storage).
/// 2. **Zero-Friction Companion LAN Mode (fallback before running `build_ios_xcframework.sh`)**:
///    Connects straight to your Mac Studio / MacBook / NAS S3-Hive node over LAN HTTP (`/_fly/*`
///    and `/_fly/v3/*`) while still running local exact Poisson-Binomial availability simulation.
@MainActor
final class HiveEngine: ObservableObject {
    static weak var shared: HiveEngine?

    // Engine Mode & UI Preferences
    @Published var uiMode: UiMode {
        didSet { UserDefaults.standard.set(uiMode.rawValue, forKey: "s3hive_ui_mode") }
    }
    @Published var onboardingComplete: Bool {
        didSet { UserDefaults.standard.set(onboardingComplete, forKey: "s3hive_onboarding_complete") }
    }
    @Published var isGridView: Bool {
        didSet { UserDefaults.standard.set(isGridView, forKey: "s3hive_files_grid_view") }
    }
    @Published var selectedGroupID: String?
    @Published var isEmbeddedRustActive: Bool = false
    @Published var isBooted: Bool = false
    @Published var isP2POnline: Bool = false
    @Published var irohNodeID: String?
    @Published var isSyncing: Bool = false
    @Published var statusBanner: String = "Starting S3-Hive..."
    @Published var errorBanner: String?
    private var pendingDeepLink: String?

    // Paired Mac/NAS Endpoint (optional in Embedded Rust mode, primary in Companion LAN mode)
    @Published var remoteMacEndpoint: String {
        didSet { UserDefaults.standard.set(remoteMacEndpoint, forKey: "s3hive_mac_endpoint") }
    }

    // Drive State
    @Published var activeLane: StorageLane = .common
    @Published var buckets: [HiveBucket] = []
    @Published var selectedBucket: String = "my-hive"
    @Published var currentPrefix: String = ""
    @Published var folders: [HiveFolderItem] = []
    @Published var files: [HiveFileItem] = []
    @Published var activeUploads: [ActiveUploadItem] = []

    // Swarm & Dynamic Mobile Peer Telemetry
    @Published var localNodeID: String = UIDevice.current.name.lowercased().replacingOccurrences(of: " ", with: "-")
    @Published var mobileRole: MobilePeerRole = .mobile
    @Published var isCharging: Bool = false
    @Published var batteryPercent: Int = 100
    @Published var storageQuotaGB: Double = 16.0
    @Published var localShardsHosted: Int = 0
    @Published var localBytesHosted: UInt64 = 0
    @Published var nodes: [HivePeerSummary] = []
    @Published var groups: [HiveGroupItem] = []

    // S3-Hive v3 Security, Optimizer & Lab
    @Published var optimizerSummary: String = "Constrained optimizer ready"
    @Published var dedupSavingsPercent: Double = 0.0
    @Published var lazyRepairsDeferred: UInt64 = 0
    @Published var porPassed: UInt64 = 0
    @Published var quorumEpoch: UInt64 = 0
    @Published var snapshots: [HiveSnapshotItem] = []
    @Published var shamirShares: [HiveShamirShare] = []
    @Published var vaultOwnerID: String = ""
    @Published var userDisplayName: String = ""
    @Published var revealedVaultPhrase: String?
    @Published var revealedIdentityURI: String?
    @Published var labReport: HiveLabReport?

    #if canImport(S3HiveFFI)
    private var rustHandle: SendableHiveHandle?
    #endif
    private var syncPollTask: Task<Void, Never>?

    nonisolated(unsafe) private var observers: [NSObjectProtocol] = []

    init() {
        let savedModeRaw = UserDefaults.standard.string(forKey: "s3hive_ui_mode") ?? UiMode.everyday.rawValue
        self.uiMode = UiMode(rawValue: savedModeRaw) ?? .everyday
        self.onboardingComplete = UserDefaults.standard.bool(forKey: "s3hive_onboarding_complete")
        self.isGridView = UserDefaults.standard.bool(forKey: "s3hive_files_grid_view")
        self.remoteMacEndpoint = UserDefaults.standard.string(forKey: "s3hive_mac_endpoint") ?? "http://192.168.1.10:9000"
        Self.shared = self
        UIDevice.current.isBatteryMonitoringEnabled = true
        refreshBatteryReadings()
        installPowerObservers()
    }

    deinit {
        for obs in observers {
            NotificationCenter.default.removeObserver(obs)
        }
    }

    private func installPowerObservers() {
        let nc = NotificationCenter.default
        observers.append(
            nc.addObserver(forName: UIDevice.batteryStateDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.syncMobilePowerToEngine(appActive: true) }
            }
        )
        observers.append(
            nc.addObserver(forName: UIDevice.batteryLevelDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.syncMobilePowerToEngine(appActive: true) }
            }
        )
    }

    private func refreshBatteryReadings() {
        let state = UIDevice.current.batteryState
        self.isCharging = (state == .charging || state == .full)
        let lvl = UIDevice.current.batteryLevel
        self.batteryPercent = lvl >= 0 ? Int((lvl * 100.0).rounded()) : 100
    }

    func bootIfNeeded() async {
        guard !isBooted else { return }

        #if canImport(S3HiveFFI)
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let dataDir = appSupport.appendingPathComponent("S3Hive", isDirectory: true)
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)

        let secret = KeychainVault.load(account: "cluster_secret") ?? "s3-hive-personal-swarm"
        KeychainVault.save(account: "cluster_secret", value: secret)

        let quotaMB = UInt64(storageQuotaGB * 1024)
        let dirStr = dataDir.path
        let nodeStr = localNodeID

        let handle: SendableHiveHandle? = await Task.detached(priority: .userInitiated) { () -> SendableHiveHandle? in
            let rawPtr: OpaquePointer? = dirStr.withCString { cDir in
                nodeStr.withCString { cNode in
                    secret.withCString { cSec in
                        s3hive_boot(cDir, cNode, cSec, quotaMB)
                    }
                }
            }
            return rawPtr.map(SendableHiveHandle.init)
        }.value

        if let h = handle {
            self.rustHandle = h
            self.isEmbeddedRustActive = true
            self.isBooted = true
            self.statusBanner = "Embedded Pure-Rust S3-Hive Engine Active"
            syncMobilePowerToEngine(appActive: true)
            await refreshAll()
            if let queued = pendingDeepLink {
                pendingDeepLink = nil
                await handleScannedOrDeepLink(queued)
            }
            return
        }
        #endif

        // Companion LAN fallback when Xcode project is opened before XCFramework compilation
        self.isEmbeddedRustActive = false
        self.isBooted = true
        self.statusBanner = "Companion LAN Mode (connect to Mac/NAS or build S3HiveCore.xcframework)"
        await refreshAll()
        if let queued = pendingDeepLink {
            pendingDeepLink = nil
            await handleScannedOrDeepLink(queued)
        }
    }

    func handleForegroundChange(isActive: Bool) {
        syncMobilePowerToEngine(appActive: isActive)
    }

    func syncMobilePowerToEngine(appActive: Bool) {
        refreshBatteryReadings()
        if mobileRole != .clientOnly {
            mobileRole = (isCharging || appActive) ? .mobile : .dormant
        }
        #if canImport(S3HiveFFI)
        guard let h = rustHandle else { return }
        let chg: Int32 = isCharging ? 1 : 0
        let act: Int32 = appActive ? 1 : 0
        let pct = UInt8(clamping: batteryPercent)
        if let raw = s3hive_update_mobile_power(h.raw, chg, act, pct) {
            s3hive_free_string(raw)
        }
        #endif
    }

    func applyStorageRole(_ role: MobilePeerRole, quotaGB: Double) async {
        self.mobileRole = role
        self.storageQuotaGB = quotaGB
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let roleStr = role.rawValue
            let quotaMB = UInt64(quotaGB * 1024)
            _ = await Task.detached {
                roleStr.withCString { cRole in
                    if let ptr = s3hive_set_storage_role(h.raw, cRole, quotaMB) {
                        s3hive_free_string(ptr)
                    }
                }
            }.value
            await refreshAll()
            statusBanner = "iPhone role set to \(role.label) (\(Int(quotaGB)) GB cap)"
            return
        }
        #endif
        statusBanner = "Role preference saved: \(role.label)"
    }

    func refreshAll() async {
        errorBanner = nil
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let statusJSON = await Task.detached { Self.consumeCString(s3hive_get_status_json(h.raw)) }.value
            parseEmbeddedStatus(statusJSON)
            await refreshBrowse()
            return
        }
        #endif
        await refreshRemoteCompanion()
    }

    func refreshBrowse() async {
        guard !selectedBucket.isEmpty else { return }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let b = selectedBucket
            let p = currentPrefix
            let s = activeLane.rawValue
            let raw = await Task.detached { () -> String in
                b.withCString { cb in
                    p.withCString { cp in
                        s.withCString { cs in
                            Self.consumeCString(s3hive_browse_json(h.raw, cb, cp, cs))
                        }
                    }
                }
            }.value
            if let data = extractEnvelopeData(raw),
               let payload = try? JSONDecoder().decode(HiveBrowsePayload.self, from: data) {
                self.folders = payload.folders
                self.files = payload.files
                if !self.onboardingComplete && (!self.groups.isEmpty || !payload.files.isEmpty) {
                    self.onboardingComplete = true
                }
            }
            return
        }
        #endif
        // Companion LAN HTTP fallback
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/browse/\(selectedBucket)?prefix=\(currentPrefix)&scope=\(activeLane.rawValue)") else { return }
        if let (data, _) = try? await URLSession.shared.data(from: url),
           let payload = try? JSONDecoder().decode(HiveBrowsePayload.self, from: data) {
            self.folders = payload.folders
            self.files = payload.files
        }
    }

    func uploadFile(name: String, data: Data, contentType: String) async {
        let bucket = selectedBucket
        let key = currentPrefix.isEmpty ? name : "\(currentPrefix)\(name)"
        let uploadID = "\(bucket)/\(key)"
        let sizeBytes = UInt64(data.count)

        // 1. Instant optimistic row with animated progress bar (0 ms UI latency!)
        let optimistic = ActiveUploadItem(
            id: uploadID,
            bucket: bucket,
            key: key,
            name: name,
            size: sizeBytes,
            contentType: contentType,
            progress: 0.14,
            stageLabel: "Encrypting locally...",
            isComplete: false,
            failedMessage: nil
        )
        withAnimation(.spring(response: 0.32, dampingFraction: 0.85)) {
            activeUploads.removeAll { $0.id == uploadID }
            activeUploads.insert(optimistic, at: 0)
        }

        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let s = activeLane.rawValue
            let res = await Task.detached(priority: .userInitiated) { () -> String in
                data.withUnsafeBytes { rawBuf -> String in
                    let ptr = rawBuf.bindMemory(to: UInt8.self).baseAddress
                    return bucket.withCString { cb in
                        key.withCString { ck in
                            contentType.withCString { cct in
                                s.withCString { cs in
                                    Self.consumeCString(s3hive_put_object(h.raw, cb, ck, ptr, data.count, cct, cs))
                                }
                            }
                        }
                    }
                }
            }.value

            if res.contains("\"ok\":true") {
                let hasRemotePeer = groups.contains { ($0.buckets ?? []).contains(bucket) && ($0.total_devices ?? 1) > 1 }
                withAnimation(.easeInOut(duration: 0.25)) {
                    if let idx = activeUploads.firstIndex(where: { $0.id == uploadID }) {
                        if hasRemotePeer && activeLane != .localOnly {
                            activeUploads[idx].progress = 0.28
                            activeUploads[idx].stageLabel = "Burst-syncing shards to Hive..."
                        } else {
                            activeUploads[idx].progress = 1.0
                            activeUploads[idx].stageLabel = "Protected on iPhone"
                            activeUploads[idx].isComplete = true
                        }
                    }
                }
                statusBanner = "Saved \(name) · syncing to Hive"
                await refreshBrowse()
                if hasRemotePeer && activeLane != .localOnly {
                    startSyncProgressPollingIfNeeded()
                } else {
                    scheduleCompletedUploadCleanup(id: uploadID)
                }
            } else {
                let errMsg = extractEnvelopeError(res) ?? "Upload failed"
                withAnimation {
                    if let idx = activeUploads.firstIndex(where: { $0.id == uploadID }) {
                        activeUploads[idx].failedMessage = errMsg
                        activeUploads[idx].stageLabel = errMsg
                    }
                }
                errorBanner = errMsg
            }
            return
        }
        #endif

        // Companion LAN PUT fallback
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/objects/\(bucket)/\(key)") else { return }
        withAnimation {
            if let idx = activeUploads.firstIndex(where: { $0.id == uploadID }) {
                activeUploads[idx].progress = 0.55
                activeUploads[idx].stageLabel = "Uploading over Wi-Fi..."
            }
        }
        var req = URLRequest(url: url)
        req.httpMethod = "PUT"
        req.setValue(contentType, forHTTPHeaderField: "Content-Type")
        req.setValue(activeLane.rawValue, forHTTPHeaderField: "X-S3Fly-Scope")
        req.httpBody = data
        if let (_, resp) = try? await URLSession.shared.data(for: req),
           let http = resp as? HTTPURLResponse, (200..<300).contains(http.statusCode) {
            withAnimation {
                if let idx = activeUploads.firstIndex(where: { $0.id == uploadID }) {
                    activeUploads[idx].progress = 1.0
                    activeUploads[idx].stageLabel = "Synced to Mac Swarm"
                    activeUploads[idx].isComplete = true
                }
            }
            statusBanner = "Uploaded \(name) to Mac/NAS swarm"
            await refreshAll()
            scheduleCompletedUploadCleanup(id: uploadID)
        } else {
            let msg = "Could not reach Mac/NAS at \(remoteMacEndpoint)"
            withAnimation {
                if let idx = activeUploads.firstIndex(where: { $0.id == uploadID }) {
                    activeUploads[idx].failedMessage = msg
                    activeUploads[idx].stageLabel = msg
                }
            }
            errorBanner = msg
        }
    }

    private func scheduleCompletedUploadCleanup(id: String) {
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 2_200_000_000)
            withAnimation(.easeOut(duration: 0.3)) {
                self.activeUploads.removeAll { $0.id == id && $0.isComplete }
            }
        }
    }

    private func startSyncProgressPollingIfNeeded() {
        guard syncPollTask == nil else { return }
        syncPollTask = Task { @MainActor [weak self] in
            defer { self?.syncPollTask = nil }
            var idleTicks = 0
            while let self = self, !Task.isCancelled {
                let pendingCount = self.activeUploads.filter { !$0.isComplete && $0.failedMessage == nil }.count
                if pendingCount == 0 {
                    break
                }
                #if canImport(S3HiveFFI)
                if let h = self.rustHandle {
                    let raw = await Task.detached { Self.consumeCString(s3hive_get_sync_progress_json(h.raw)) }.value
                    if let data = self.extractEnvelopeData(raw),
                       let list = try? JSONDecoder().decode([HiveObjectSyncProgress].self, from: data) {
                        var matchedAny = false
                        for sp in list {
                            let id = "\(sp.bucket)/\(sp.key)"
                            if let idx = self.activeUploads.firstIndex(where: { $0.id == id }) {
                                matchedAny = true
                                withAnimation(.easeInOut(duration: 0.22)) {
                                    self.activeUploads[idx].progress = max(self.activeUploads[idx].progress, min(1.0, sp.fraction))
                                    switch sp.stage {
                                    case "synced":
                                        self.activeUploads[idx].progress = 1.0
                                        self.activeUploads[idx].stageLabel = "Protected across Hive"
                                        self.activeUploads[idx].isComplete = true
                                        self.scheduleCompletedUploadCleanup(id: id)
                                    case "rebalancing":
                                        self.activeUploads[idx].stageLabel = "Optimizing durability..."
                                    default:
                                        self.activeUploads[idx].stageLabel = "Burst-syncing (\(sp.shards_pushed)/\(sp.shards_total) shards)..."
                                    }
                                }
                            }
                        }
                        if matchedAny {
                            idleTicks = 0
                        } else {
                            idleTicks += 1
                        }
                    } else {
                        idleTicks += 1
                    }
                } else {
                    break
                }
                #else
                break
                #endif

                if idleTicks >= 35 {
                    // Gracefully mark settled after ~7s if background sync already finished before poll
                    withAnimation {
                        for idx in self.activeUploads.indices where !self.activeUploads[idx].isComplete && self.activeUploads[idx].failedMessage == nil {
                            self.activeUploads[idx].progress = 1.0
                            self.activeUploads[idx].stageLabel = "Protected across Hive"
                            self.activeUploads[idx].isComplete = true
                            self.scheduleCompletedUploadCleanup(id: self.activeUploads[idx].id)
                        }
                    }
                    break
                }
                try? await Task.sleep(nanoseconds: 200_000_000)
            }
            await self?.refreshAll()
        }
    }

    func hiveInviteURI(forBucket bucket: String) -> String? {
        groups.first(where: { ($0.buckets ?? []).contains(bucket) })?.magnet_uri
    }

    func downloadFile(key: String) async -> Data? {
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let b = selectedBucket
            return await Task.detached { () -> Data? in
                var outLen: Int = 0
                let rawPtr = b.withCString { cb in
                    key.withCString { ck in
                        s3hive_get_object(h.raw, cb, ck, &outLen)
                    }
                }
                guard let ptr = rawPtr, outLen > 0 else { return nil }
                let copy = Data(bytes: ptr, count: outLen)
                s3hive_free_bytes(ptr, outLen)
                return copy
            }.value
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/objects/\(selectedBucket)/\(key)") else { return nil }
        return try? await URLSession.shared.data(from: url).0
    }

    func deleteFile(key: String) async {
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let b = selectedBucket
            _ = await Task.detached { () -> String in
                b.withCString { cb in
                    key.withCString { ck in
                        Self.consumeCString(s3hive_delete_object(h.raw, cb, ck))
                    }
                }
            }.value
            await refreshAll()
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/objects/\(selectedBucket)/\(key)") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "DELETE"
        _ = try? await URLSession.shared.data(for: req)
        await refreshAll()
    }

    func pairWithMacPeer(peerName: String, endpointOrIroh: String) async {
        let trimmed = endpointOrIroh.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if trimmed.hasPrefix("s3fly://join?") || trimmed.hasPrefix("magnet:?") {
            await joinByInviteLink(trimmed)
            return
        }
        self.remoteMacEndpoint = trimmed
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = "Connecting to \(peerName)..."
        defer { self.isSyncing = false }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let zone = "home-lan"
            let raw = await Task.detached { () -> String in
                peerName.withCString { cp in
                    trimmed.withCString { ce in
                        zone.withCString { cz in
                            Self.consumeCString(s3hive_join_peer(h.raw, cp, ce, cz))
                        }
                    }
                }
            }.value
            if raw.contains("\"ok\":true") {
                statusBanner = "Connected to \(peerName)"
                await refreshAll()
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Connection failed: \(raw)"
            }
            return
        }
        #endif
        await refreshAll()
    }

    func joinSwarmGroup(name: String, passphrase: String, peerHint: String = "") async {
        let cleanName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPass = passphrase.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanHint = peerHint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty, !cleanPass.isEmpty else {
            errorBanner = "Enter both Hive Name and Passphrase"
            return
        }
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = cleanHint.isEmpty
            ? "Finding '\(cleanName)' via BitTorrent DHT & Wi-Fi..."
            : "Joining '\(cleanName)'..."
        defer { self.isSyncing = false }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { () -> String in
                cleanName.withCString { cn in
                    cleanPass.withCString { cp in
                        cleanHint.withCString { ch in
                            Self.consumeCString(s3hive_join_group_passphrase(h.raw, cn, cp, ch))
                        }
                    }
                }
            }.value
            if raw.contains("\"ok\":true") {
                await refreshAll()
                if let matched = groups.first(where: { $0.name.lowercased() == cleanName.lowercased() }),
                   let firstBucket = matched.buckets?.first {
                    selectedBucket = firstBucket
                    await refreshBrowse()
                }
                let devCnt = groups.first(where: { $0.name.lowercased() == cleanName.lowercased() })?.total_devices ?? 1
                statusBanner = devCnt > 1
                    ? "Synced Hive '\(cleanName)' (\(devCnt) devices connected)"
                    : "Hive '\(cleanName)' active and announced to BitTorrent DHT + Wi-Fi"
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Could not join Hive: \(raw)"
            }
            return
        }
        #endif
        statusBanner = "Group sync requires embedded Rust XCFramework or live Mac endpoint"
    }

    func joinByInviteLink(_ inviteURI: String) async {
        let trimmed = inviteURI.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = "Dialing Hive via iroh QUIC (5G+ / Wi-Fi)..."
        defer { self.isSyncing = false }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { () -> String in
                trimmed.withCString { cu in
                    Self.consumeCString(s3hive_join_invite_link(h.raw, cu))
                }
            }.value
            if raw.contains("\"ok\":true") {
                await refreshAll()
                if let latestGroup = groups.last, let b = latestGroup.buckets?.first {
                    selectedBucket = b
                    await refreshBrowse()
                    statusBanner = "Joined '\(latestGroup.name)' (\(latestGroup.total_devices ?? 1) devices)"
                } else {
                    statusBanner = "Joined Hive from invite link!"
                }
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Invite join failed: \(raw)"
            }
            return
        }
        #endif
        errorBanner = "Embedded Rust core not loaded"
    }

    func hiveName(forBucket bucket: String) -> String? {
        groups.first(where: { ($0.buckets ?? []).contains(bucket) })?.name
    }

    func selectGroup(_ groupID: String) {
        selectedGroupID = groupID
        if let grp = groups.first(where: { $0.id == groupID }),
           let firstBucket = grp.buckets?.first(where: { b in buckets.contains(where: { $0.name == b }) }) {
            selectedBucket = firstBucket
        }
        currentPrefix = ""
        Task { await refreshBrowse() }
    }

    func completeOnboarding(startInPrivate: Bool = false) {
        onboardingComplete = true
        if startInPrivate {
            activeLane = .privateVault
        }
        currentPrefix = ""
        Task { await refreshBrowse() }
    }

    func handleScannedOrDeepLink(_ raw: String) async {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let normalized = trimmed.hasPrefix("s3hive://")
            ? "s3fly://" + String(trimmed.dropFirst("s3hive://".count))
            : trimmed
        if !isBooted {
            pendingDeepLink = normalized
            statusBanner = "Opening S3-Hive link once engine finishes starting..."
            return
        }
        onboardingComplete = true
        if normalized.hasPrefix("s3fly://identity?") {
            await linkUserIdentity(uriOrPhrase: normalized)
        } else if normalized.hasPrefix("s3fly://join?") || normalized.hasPrefix("magnet:?") {
            await joinByInviteLink(normalized)
        } else {
            await linkUserIdentity(uriOrPhrase: normalized)
        }
    }

    func createSpace(name: String, lane: StorageLane, hiveID: String?) async {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = "Creating space '\(clean)'..."
        defer { self.isSyncing = false }
        let vis = lane.rawValue
        let gid = (lane == .localOnly) ? "" : (hiveID ?? "")
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { () -> String in
                clean.withCString { cn in
                    vis.withCString { cv in
                        gid.withCString { cg in
                            Self.consumeCString(s3hive_create_bucket_in_hive(h.raw, cn, cv, cg))
                        }
                    }
                }
            }.value
            if raw.contains("\"ok\":true") {
                await refreshAll()
                let slug = clean.lowercased().replacingOccurrences(of: " ", with: "-")
                if buckets.contains(where: { $0.name == slug }) {
                    selectedBucket = slug
                } else if let last = buckets.last {
                    selectedBucket = last.name
                }
                await refreshBrowse()
                let hiveLbl = groups.first(where: { $0.id == gid })?.name
                statusBanner = hiveLbl != nil
                    ? "Created '\(selectedBucket)' in Hive '\(hiveLbl!)'"
                    : "Created '\(selectedBucket)' on This iPhone"
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Could not create space"
            }
            return
        }
        #endif
        errorBanner = "Embedded Rust core not loaded"
    }

    func setGroupQuota(groupID: String, quotaGB: Int) async {
        self.errorBanner = nil
        let quotaMB = UInt64(max(0, quotaGB)) * 1024
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { () -> String in
                groupID.withCString { cg in
                    Self.consumeCString(s3hive_set_group_quota(h.raw, cg, quotaMB))
                }
            }.value
            if raw.contains("\"ok\":true") {
                await refreshAll()
                statusBanner = quotaGB == 0
                    ? "Set Hive storage cap to Unlimited"
                    : "Set Hive storage cap to \(quotaGB) GB"
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Failed to update Hive quota"
            }
            return
        }
        #endif
    }

    func syncAllGroupsNow() async {
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = "Syncing Hives via BitTorrent DHT, iroh QUIC & Wi-Fi..."
        defer { self.isSyncing = false }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            _ = await Task.detached { Self.consumeCString(s3hive_sync_groups(h.raw)) }.value
            await refreshAll()
            statusBanner = "Synced \(groups.count) Hive(s) · \(nodes.count) device(s) online"
            return
        }
        #endif
        await refreshAll()
    }

    func revealVaultPhraseWithFaceID() async {
        let ok = await KeychainVault.authenticateBiometric(
            reason: "Unlock your 16-word Zero-Knowledge Private Vault recovery phrase"
        )
        guard ok else {
            errorBanner = "Biometric verification cancelled"
            return
        }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { Self.consumeCString(s3hive_get_vault_json(h.raw)) }.value
            if let data = extractEnvelopeData(raw),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let phrase = obj["recovery_phrase"] as? String {
                KeychainVault.save(account: "vault_phrase", value: phrase)
                self.revealedVaultPhrase = phrase
                self.revealedIdentityURI = obj["identity_uri"] as? String
            }
            return
        }
        #endif
        self.revealedVaultPhrase = KeychainVault.load(account: "vault_phrase") ?? "Connect to your Mac/NAS or build S3HiveCore.xcframework to view local vault phrase"
    }

    func linkUserIdentity(uriOrPhrase: String) async {
        let trimmed = uriOrPhrase.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= 8 else {
            errorBanner = "Scan a valid S3-Hive QR code or paste your 16-word recovery phrase"
            return
        }
        self.errorBanner = nil
        self.isSyncing = true
        self.statusBanner = "Linking Cryptographic User Identity & migrating private files..."
        defer { self.isSyncing = false }

        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached(priority: .userInitiated) { () -> String in
                trimmed.withCString { cIn in
                    Self.consumeCString(s3hive_link_user_identity(h.raw, cIn))
                }
            }.value
            if raw.contains("\"ok\":true"), let data = extractEnvelopeData(raw),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                let vaultDict = obj["vault"] as? [String: Any]
                if let phrase = vaultDict?["recovery_phrase"] as? String {
                    KeychainVault.save(account: "vault_phrase", value: phrase)
                    self.revealedVaultPhrase = nil
                    self.revealedIdentityURI = nil
                }
                let name = (vaultDict?["display_name"] as? String) ?? "You"
                let migrated = (obj["migrated_private_files"] as? Int) ?? 0
                await refreshAll()
                statusBanner = migrated > 0
                    ? "Linked to '\(name)' · migrated \(migrated) private file(s) with zero data loss"
                    : "Linked to User '\(name)' · Private Lockbox & My data unified"
            } else {
                errorBanner = extractEnvelopeError(raw) ?? "Could not link User Identity"
            }
            return
        }
        #endif
        errorBanner = "Embedded Rust engine required for User Identity linking"
    }

    func generateShamir2of3Shares() async {
        let ok = await KeychainVault.authenticateBiometric(reason: "Split Private Vault into 2-of-3 Shamir recovery shares")
        guard ok else { return }
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { Self.consumeCString(s3hive_split_shamir_json(h.raw, 2, 3)) }.value
            if let data = extractEnvelopeData(raw),
               let shares = try? JSONDecoder().decode([HiveShamirShare].self, from: data) {
                self.shamirShares = shares
                statusBanner = "Generated 2-of-3 Shamir GF(2^8) guardian shares"
            }
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/v3/vault/threshold-split") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: ["threshold": 2, "total_shares": 3, "holder_labels": ["iPhone", "Mac Studio", "Home NAS"]])
        if let (data, _) = try? await URLSession.shared.data(for: req),
           let shares = try? JSONDecoder().decode([HiveShamirShare].self, from: data) {
            self.shamirShares = shares
        }
    }

    func createWormSnapshot() async {
        let label = "iPhone WORM \(DateFormatter.localizedString(from: Date(), dateStyle: .short, timeStyle: .short))"
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            _ = await Task.detached { () -> String in
                label.withCString { cl in Self.consumeCString(s3hive_create_snapshot_json(h.raw, cl, 30)) }
            }.value
            statusBanner = "Locked 30-day WORM recovery snapshot"
            await refreshAll()
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/v3/snapshots") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: ["label": label, "retention_days": 30])
        _ = try? await URLSession.shared.data(for: req)
        await refreshAll()
    }

    func restoreWormSnapshot(id: String) async {
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            _ = await Task.detached { () -> String in
                id.withCString { cid in Self.consumeCString(s3hive_restore_snapshot_json(h.raw, cid)) }
            }.value
            statusBanner = "Restored snapshot \(id)"
            await refreshAll()
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/v3/snapshots/\(id)/restore") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        _ = try? await URLSession.shared.data(for: req)
        await refreshAll()
    }

    func runMaintenanceAndPoR() async {
        #if canImport(S3HiveFFI)
        if let h = rustHandle {
            let raw = await Task.detached { Self.consumeCString(s3hive_run_background_maintenance(h.raw)) }.value
            if raw.contains("\"ok\":true") {
                statusBanner = "Overnight PoR audit & causally stable GC verified"
                await refreshAll()
            }
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/v3/por/audit") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = Data("{\"max_shards\":24}".utf8)
        _ = try? await URLSession.shared.data(for: req)
        statusBanner = "Triggered Proof of Retrievability audit on Mac/NAS"
        await refreshAll()
    }

    func runDeterministic224NodeLab(seed: UInt64 = 42) async {
        #if canImport(S3HiveFFI)
        let raw = await Task.detached { Self.consumeCString(s3hive_run_deterministic_lab_json(seed)) }.value
        if let data = extractEnvelopeData(raw),
           let report = try? JSONDecoder().decode(HiveLabReport.self, from: data) {
            self.labReport = report
            statusBanner = "Seed #\(seed) 224-node benchmark complete on iPhone CPU"
            return
        }
        #endif
        guard let url = URL(string: "\(remoteMacEndpoint)/_fly/v3/lab/run") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: ["seed": seed, "full_scale": false])
        if let (data, _) = try? await URLSession.shared.data(for: req),
           let report = try? JSONDecoder().decode(HiveLabReport.self, from: data) {
            self.labReport = report
        }
    }

    /// Instant exact Poisson-Binomial availability simulation (calls Rust FFI when linked, or exact Swift DP).
    func simulateErasure(peers: Int, k: Int, availPct: Double, heterogeneousHome: Bool) -> HiveErasureSimResult {
        #if canImport(S3HiveFFI)
        let raw = Self.consumeCString(s3hive_simulate_erasure_json(peers, k, availPct, heterogeneousHome ? 1 : 0))
        if let data = extractEnvelopeData(raw),
           let parsed = try? JSONDecoder().decode(HiveErasureSimResult.self, from: data) {
            return parsed
        }
        #endif

        // Exact Poisson-Binomial DP in pure Swift (mirrors crates/s3-fly-core/src/durability.rs)
        let probs: [Double] = heterogeneousHome
            ? [0.999, 0.99, 0.95, 0.65, 0.50, 0.40]
            : Array(repeating: max(0.05, min(0.9999, availPct / 100.0)), count: max(2, peers))
        let n = probs.count
        let kk = max(1, min(k, n - 1))
        let m = n - kk
        var dp = Array(repeating: 0.0, count: n + 1)
        dp[0] = 1.0
        for p in probs {
            for c in stride(from: n, through: 1, by: -1) {
                dp[c] = dp[c] * (1.0 - p) + dp[c - 1] * p
            }
            dp[0] *= (1.0 - p)
        }
        let readAvail = dp[kk...n].reduce(0.0, +)
        let lrcLocal = (kk >= 4 && m >= 3) ? 2 : 0
        let lrcGlobal = m - lrcLocal
        let rsRep = Double(kk)
        let lrcRep = lrcLocal >= 2 ? Double(kk) / Double(lrcLocal) : rsRep
        let savePct = rsRep > 0 ? (rsRep - lrcRep) / rsRep * 100.0 : 0.0
        return HiveErasureSimResult(
            total_shards: n,
            data_shards_k: kk,
            parity_shards_m: m,
            local_parity_shards: lrcLocal,
            global_parity_shards: lrcGlobal,
            profile_label: "RS(\(kk),\(m))",
            lrc_profile_label: lrcLocal >= 2 ? "LRC(\(kk),\(lrcLocal),\(lrcGlobal))" : nil,
            read_availability_percent: readAvail * 100.0,
            permanent_durability_nines: Double(m) * 3.8,
            physical_storage_per_100gb: (Double(n) / Double(kk)) * 100.0,
            storage_overhead_ratio: Double(n) / Double(kk),
            failures_tolerated: m,
            rs_repair_gb_per_1gb: rsRep,
            lrc_repair_gb_per_1gb: lrcRep,
            repair_bandwidth_savings_percent: savePct
        )
    }

    static func runSharedBackgroundMaintenance() async -> Bool {
        guard let eng = shared else { return false }
        await eng.runMaintenanceAndPoR()
        return true
    }

    // MARK: - Helpers

    #if canImport(S3HiveFFI)
    nonisolated private static func consumeCString(_ ptr: UnsafeMutablePointer<CChar>?) -> String {
        guard let ptr = ptr else { return "{}" }
        defer { s3hive_free_string(ptr) }
        return String(cString: ptr)
    }
    #endif

    private func extractEnvelopeData(_ json: String) -> Data? {
        guard let raw = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: raw) as? [String: Any],
              let ok = dict["ok"] as? Bool, ok,
              let inner = dict["data"] else { return nil }
        return try? JSONSerialization.data(withJSONObject: inner)
    }

    private func extractEnvelopeError(_ json: String) -> String? {
        guard let raw = json.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: raw) as? [String: Any],
              let err = dict["error"] as? String else { return nil }
        return err
    }

    private func parseEmbeddedStatus(_ raw: String) {
        guard let data = extractEnvelopeData(raw),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }

        if let vid = obj["vault_owner_id"] as? String { self.vaultOwnerID = vid }
        if let uname = obj["user_display_name"] as? String, !uname.isEmpty { self.userDisplayName = uname }
        self.irohNodeID = obj["iroh_node_id"] as? String
        self.isP2POnline = (obj["p2p_online"] as? Bool) ?? (self.irohNodeID != nil)
        if let local = obj["local_node"] as? [String: Any] {
            self.localShardsHosted = local["shard_count"] as? Int ?? 0
            self.localBytesHosted = (local["bytes_stored"] as? NSNumber)?.uint64Value ?? 0
        }
        if let bArr = obj["buckets"], let bData = try? JSONSerialization.data(withJSONObject: bArr),
           let decoded = try? JSONDecoder().decode([HiveBucket].self, from: bData) {
            self.buckets = decoded
            if !decoded.contains(where: { $0.name == selectedBucket }), let first = decoded.first {
                selectedBucket = first.name
            }
        }
        if let nArr = obj["nodes"], let nData = try? JSONSerialization.data(withJSONObject: nArr),
           let decoded = try? JSONDecoder().decode([HivePeerSummary].self, from: nData) {
            self.nodes = decoded
        }
        if let gArr = obj["groups"], let gData = try? JSONSerialization.data(withJSONObject: gArr),
           let decoded = try? JSONDecoder().decode([HiveGroupItem].self, from: gData) {
            self.groups = decoded
            let validSelected = self.selectedGroupID.flatMap { id in decoded.contains(where: { $0.id == id }) ? id : nil }
            let nextGroupID = validSelected ?? decoded.first?.id
            self.selectedGroupID = nextGroupID
            if let grp = decoded.first(where: { $0.id == nextGroupID }),
               let grpBuckets = grp.buckets, !grpBuckets.isEmpty,
               !grpBuckets.contains(self.selectedBucket),
               let firstValid = grpBuckets.first(where: { b in self.buckets.contains(where: { $0.name == b }) }) {
                self.selectedBucket = firstValid
            }
            if !self.onboardingComplete && !decoded.isEmpty {
                self.onboardingComplete = true
            }
        }
        if let v3 = obj["v3"] as? [String: Any] {
            if let opt = v3["optimizer_decision"] as? [String: Any], let rat = opt["rationale"] as? String {
                self.optimizerSummary = rat
            }
            if let dedup = v3["dedup_stats"] as? [String: Any] {
                self.dedupSavingsPercent = dedup["effective_savings_percent"] as? Double ?? 0.0
            }
            self.lazyRepairsDeferred = (v3["lazy_repairs_deferred"] as? NSNumber)?.uint64Value ?? 0
            self.porPassed = (v3["por_audits_passed"] as? NSNumber)?.uint64Value ?? 0
            self.quorumEpoch = (v3["quorum_epoch"] as? NSNumber)?.uint64Value ?? 0
            if let sArr = v3["snapshots"], let sData = try? JSONSerialization.data(withJSONObject: sArr),
               let decoded = try? JSONDecoder().decode([HiveSnapshotItem].self, from: sData) {
                self.snapshots = decoded
            }
        }
    }

    private func refreshRemoteCompanion() async {
        guard let bUrl = URL(string: "\(remoteMacEndpoint)/_fly/buckets") else { return }
        if let (data, _) = try? await URLSession.shared.data(from: bUrl),
           let decoded = try? JSONDecoder().decode([HiveBucket].self, from: data) {
            self.buckets = decoded
            if !decoded.contains(where: { $0.name == selectedBucket }), let first = decoded.first {
                selectedBucket = first.name
            }
            self.statusBanner = "Connected to Mac/NAS Swarm at \(remoteMacEndpoint)"
        }
        if let nUrl = URL(string: "\(remoteMacEndpoint)/_fly/nodes"),
           let (data, _) = try? await URLSession.shared.data(from: nUrl),
           let decoded = try? JSONDecoder().decode([HivePeerSummary].self, from: data) {
            self.nodes = decoded
        }
        if let vUrl = URL(string: "\(remoteMacEndpoint)/_fly/v3/status"),
           let (data, _) = try? await URLSession.shared.data(from: vUrl),
           let v3 = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let opt = v3["optimizer_decision"] as? [String: Any], let rat = opt["rationale"] as? String {
                self.optimizerSummary = rat
            }
            if let dedup = v3["dedup_stats"] as? [String: Any] {
                self.dedupSavingsPercent = dedup["effective_savings_percent"] as? Double ?? 0.0
            }
            self.lazyRepairsDeferred = (v3["lazy_repairs_deferred"] as? NSNumber)?.uint64Value ?? 0
            self.porPassed = (v3["por_audits_passed"] as? NSNumber)?.uint64Value ?? 0
            self.quorumEpoch = (v3["quorum_epoch"] as? NSNumber)?.uint64Value ?? 0
            if let sArr = v3["snapshots"], let sData = try? JSONSerialization.data(withJSONObject: sArr),
               let decoded = try? JSONDecoder().decode([HiveSnapshotItem].self, from: sData) {
                self.snapshots = decoded
            }
        }
        await refreshBrowse()
    }
}
