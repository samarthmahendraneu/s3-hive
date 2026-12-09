import Foundation
import SwiftUI

enum StorageLane: String, CaseIterable, Identifiable {
    case common = "common"
    case privateVault = "private_vault"
    case localOnly = "local_only"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .common: return "Shared Drive"
        case .privateVault: return "Private Lockbox"
        case .localOnly: return "This iPhone"
        }
    }

    var shortTitle: String {
        switch self {
        case .common: return "Shared"
        case .privateVault: return "Private"
        case .localOnly: return "Local"
        }
    }

    var systemImage: String {
        switch self {
        case .common: return "person.2.fill"
        case .privateVault: return "lock.shield.fill"
        case .localOnly: return "iphone"
        }
    }

    var accentColor: Color {
        switch self {
        case .common: return .blue
        case .privateVault: return .purple
        case .localOnly: return .teal
        }
    }
}

enum MobilePeerRole: String, CaseIterable, Identifiable {
    case mobile = "mobile"
    case dormant = "dormant"
    case edgeCache = "edge_cache"
    case clientOnly = "client_only"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .mobile: return "Mobile Peer (Charging)"
        case .dormant: return "Dormant (Retaining Shards)"
        case .edgeCache: return "Edge Cache"
        case .clientOnly: return "Client Only (0 Shards)"
        }
    }

    var subtitle: String {
        switch self {
        case .mobile: return "Stores encrypted shards opportunistically while plugged in or active."
        case .dormant: return "Unplugged/locked: existing shards stay safe during grace window."
        case .edgeCache: return "Caches hot family photos for instant offline viewing."
        case .clientOnly: return "Browses and uploads without hosting swarm shards."
        }
    }
}

struct HiveBucket: Identifiable, Codable, Hashable {
    let name: String
    var id: String { name }
}

struct HiveFileItem: Identifiable, Codable, Hashable {
    let key: String
    let name: String
    let size: UInt64
    let content_type: String
    let storage_scope: String?
    let encrypted: Bool?
    let uploaded_by_name: String?
    let uploaded_from_device: String?
    var id: String { key }
}

struct ActiveUploadItem: Identifiable, Hashable {
    let id: String
    let bucket: String
    let key: String
    let name: String
    let size: UInt64
    let contentType: String
    var progress: Double
    var stageLabel: String
    var isComplete: Bool
    var failedMessage: String?
}

struct HiveObjectSyncProgress: Codable, Hashable {
    let bucket: String
    let key: String
    let total_bytes: UInt64
    let shards_pushed: Int
    let shards_total: Int
    let peers_reached: Int
    let fraction: Double
    let stage: String
    let updated_at_ms: Int64
}

struct HiveFolderItem: Identifiable, Codable, Hashable {
    let name: String
    let prefix: String
    let file_count: Int
    var id: String { prefix }
}

struct HiveBrowsePayload: Codable {
    let bucket: String
    let prefix: String
    let folders: [HiveFolderItem]
    let files: [HiveFileItem]
}

struct HivePeerSummary: Identifiable, Codable, Hashable {
    let id: String
    let addr: String
    let zone: String
    let shard_count: Int
    let bytes_stored: UInt64
    let device_profile: HiveDeviceProfile?
}

struct HiveDeviceProfile: Codable, Hashable {
    let model_name: String?
    let storage_role: String?
    let storage_eligible: Bool?
    let uptime_score: Double?
    let on_ac_power: Bool?
    let battery_percent: Int?
}

struct HiveGroupStorage: Codable, Hashable {
    let my_data_bytes: UInt64
    let others_data_bytes: UInt64
    let parity_and_meta_bytes: UInt64
    let total_local_bytes: UInt64
    let my_file_count: Int?
    let others_file_count: Int?
    let quota_bytes: UInt64?
    let quota_used_percent: Double?
}

struct HiveGroupDevice: Identifiable, Codable, Hashable {
    let device_id: String
    let device_name: String
    let is_local: Bool
    let online: Bool
    let last_seen: String?
    let transport: String?
    let owner_vault_id: String?
    let owner_name: String?
    var id: String { device_id }
}

struct HiveGroupItem: Identifiable, Codable, Hashable {
    let id: String
    let name: String
    let online_devices: Int?
    let total_devices: Int?
    let buckets: [String]?
    let magnet_uri: String?
    let qr_uri: String?
    let storage: HiveGroupStorage?
    let devices: [HiveGroupDevice]?
}

struct HiveSnapshotItem: Identifiable, Codable, Hashable {
    let snapshot_id: String
    let label: String
    let locked_until: String
    let is_locked: Bool
    let object_count: Int
    let pinned_shard_count: Int
    var id: String { snapshot_id }
}

struct HiveShamirShare: Identifiable, Codable, Hashable {
    let index: UInt8
    let threshold: UInt8
    let total_shares: UInt8
    let data_hex: String
    let holder_label: String
    let secret_commitment: String
    var id: UInt8 { index }
}

struct HiveErasureSimResult: Codable {
    let total_shards: Int
    let data_shards_k: Int
    let parity_shards_m: Int
    let local_parity_shards: Int
    let global_parity_shards: Int
    let profile_label: String
    let lrc_profile_label: String?
    let read_availability_percent: Double
    let permanent_durability_nines: Double
    let physical_storage_per_100gb: Double
    let storage_overhead_ratio: Double
    let failures_tolerated: Int
    let rs_repair_gb_per_1gb: Double
    let lrc_repair_gb_per_1gb: Double
    let repair_bandwidth_savings_percent: Double
}

struct HiveLabArchRow: Identifiable, Codable {
    let architecture: String
    let label: String
    let read_availability_percent: Double
    let repair_bandwidth_gb: Double
    let storage_amplification: Double
    let p99_latency_ms: Double
    let energy_consumption_wh_day: Double
    let metadata_correctness_violations: UInt64
    var id: String { architecture }
}

struct HiveLabReport: Codable {
    let seed: UInt64
    let fleet_summary: String
    let simulated_days: Double
    let results: [HiveLabArchRow]
    let highlights: [String]
}

func formatByteSize(_ bytes: UInt64) -> String {
    let fmt = ByteCountFormatter()
    fmt.countStyle = .file
    return fmt.string(fromByteCount: Int64(bytes))
}

func humanizeSpaceName(_ raw: String) -> String {
    if raw == "my-hive" { return "Personal Drive" }
    return raw
        .split(whereSeparator: { $0 == "-" || $0 == "_" })
        .filter { !$0.isEmpty }
        .map { part in
            let s = String(part)
            return s.prefix(1).uppercased() + s.dropFirst()
        }
        .joined(separator: " ")
        .ifEmpty(raw)
}

private extension String {
    func ifEmpty(_ fallback: String) -> String {
        isEmpty ? fallback : self
    }
}

func formatLastSeenAgo(_ iso: String?) -> String {
    guard let iso, !iso.isEmpty else { return "unknown" }
    let withFrac = ISO8601DateFormatter()
    withFrac.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let plain = ISO8601DateFormatter()
    plain.formatOptions = [.withInternetDateTime]
    guard let date = withFrac.date(from: iso) ?? plain.date(from: iso) else {
        return "unknown"
    }
    let secs = max(0, Int(Date().timeIntervalSince(date)))
    if secs < 15 {
        return "just now"
    } else if secs < 60 {
        return "\(secs)s ago"
    } else if secs < 3600 {
        return "\(secs / 60)m ago"
    } else if secs < 86_400 {
        return "\(secs / 3600)h ago"
    } else {
        return "\(secs / 86_400)d ago"
    }
}
