package com.s3hive.app.core

import com.s3hive.app.ui.theme.UiMode
import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.time.OffsetDateTime
import java.util.Locale

enum class PrivacyLane(val wire: String, val label: String, val everydayLabel: String, val subtitle: String) {
    COMMON("common", "Common", "Shared", "Shared with your Circle"),
    PRIVATE_VAULT("private_vault", "Private Lockbox", "Private", "Only you across your linked devices"),
    LOCAL_ONLY("local_only", "Local Only", "This Phone", "Stays strictly on this phone"),
}

data class BrowseFileItem(
    val key: String,
    val name: String,
    val size: Long,
    val contentType: String,
    val scope: String,
    val uploadedByName: String,
    val uploadedFromDevice: String,
)

data class BrowseState(
    val folders: List<String> = emptyList(),
    val files: List<BrowseFileItem> = emptyList(),
)

data class HiveDeviceItem(
    val deviceId: String,
    val deviceName: String,
    val isLocal: Boolean,
    val online: Boolean,
    val lastSeen: String? = null,
    val transport: String,
    val ownerVaultId: String?,
    val ownerName: String?,
)

fun formatLastSeenAgo(iso: String?): String {
    if (iso.isNullOrBlank()) return "unknown"
    val instant = runCatching { OffsetDateTime.parse(iso).toInstant() }
        .getOrElse { return "unknown" }
    val secs = ((Instant.now().toEpochMilli() - instant.toEpochMilli()) / 1000L).coerceAtLeast(0L)
    return when {
        secs < 15L -> "just now"
        secs < 60L -> "${secs}s ago"
        secs < 3600L -> "${secs / 60L}m ago"
        secs < 86_400L -> "${secs / 3600L}h ago"
        else -> "${secs / 86_400L}d ago"
    }
}

data class HiveStorageBreakdown(
    val myDataBytes: Long = 0L,
    val myFilesCount: Int = 0,
    val othersDataBytes: Long = 0L,
    val othersFilesCount: Int = 0,
    val parityOverheadBytes: Long = 0L,
    val totalLocalBytes: Long = 0L,
    val quotaBytes: Long? = null,
)

data class HiveGroupItem(
    val id: String,
    val name: String,
    val onlineDevices: Int,
    val totalDevices: Int,
    val buckets: List<String>,
    val magnetUri: String,
    val qrUri: String = "",
    val storage: HiveStorageBreakdown,
    val devices: List<HiveDeviceItem>,
)

data class SnapshotItem(
    val snapshotId: String,
    val label: String,
    val objectCount: Int,
    val totalBytes: Long,
    val pinnedShardCount: Int,
    val isLocked: Boolean,
    val lockedUntil: String,
)

data class VaultDetails(
    val ownerId: String = "",
    val recoveryPhrase: String = "",
    val displayName: String = "My Devices",
    val deviceLabel: String = "Android",
    val identityUri: String = "",
)

data class ActiveUploadItem(
    val id: String,
    val fileName: String,
    val stageLabel: String,
    val progress: Float,
    val isComplete: Boolean = false,
)

data class SimulationResult(
    val profileLabel: String = "RS(3,3)",
    val lrcLabel: String? = null,
    val readAvailabilityPercent: Double = 99.9,
    val durabilityNines: Double = 11.2,
    val physicalPer100Gb: Double = 167.0,
    val failuresTolerated: Int = 3,
    val repairSavingsPercent: Double = 40.0,
)

data class HiveUiState(
    val engineReady: Boolean = false,
    val nativeLoaded: Boolean = false,
    val uiMode: UiMode = UiMode.EVERYDAY,
    val onboardingComplete: Boolean = false,
    val isGridView: Boolean = false,
    val localNodeId: String = "android-phone",
    val deviceLabel: String = "Android",
    val userDisplayName: String = "My Devices",
    val vaultOwnerId: String = "",
    val irohNodeId: String? = null,
    val p2pOnline: Boolean = false,
    val storageRole: String = "mobile",
    val isCharging: Boolean = false,
    val batteryPercent: Int = 80,
    val quotaMb: Long = 16_384L,
    val overnightSyncEnabled: Boolean = true,
    val aliveNodes: Int = 1,
    val totalNodes: Int = 1,
    val localShardCount: Int = 0,
    val localBytesStored: Long = 0L,
    val durabilityNines: Double = 0.0,
    val profileLabel: String = "RS(1,0)",
    val selectedGroupId: String? = null,
    val selectedBucket: String = "my-hive",
    val currentPrefix: String = "",
    val activeLane: PrivacyLane = PrivacyLane.COMMON,
    val buckets: List<String> = listOf("my-hive"),
    val groups: List<HiveGroupItem> = emptyList(),
    val snapshots: List<SnapshotItem> = emptyList(),
    val browse: BrowseState = BrowseState(),
    val vault: VaultDetails = VaultDetails(),
    val activeUploads: List<ActiveUploadItem> = emptyList(),
    val simResult: SimulationResult = SimulationResult(),
    val isSyncing: Boolean = false,
    val bannerMessage: String? = null,
    val bannerIsError: Boolean = false,
)

fun humanizeSpaceName(raw: String): String {
    if (raw == "my-hive") return "Personal Drive"
    return raw.split('-', '_')
        .filter { it.isNotBlank() }
        .joinToString(" ") { part ->
            part.replaceFirstChar { ch -> if (ch.isLowerCase()) ch.titlecase(Locale.US) else ch.toString() }
        }
        .ifBlank { raw }
}

fun isImageFile(file: BrowseFileItem): Boolean {
    if (file.contentType.startsWith("image/", ignoreCase = true)) return true
    val ext = file.name.substringAfterLast('.', "").lowercase(Locale.US)
    return ext in setOf("jpg", "jpeg", "png", "webp", "gif", "heic", "heif")
}

fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.2f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}

object HiveJsonParser {
    fun unwrapEnvelope(raw: String): Result<JSONObject> {
        return try {
            val root = JSONObject(raw)
            if (root.optBoolean("ok", false)) {
                val dataObj = root.optJSONObject("data") ?: JSONObject()
                Result.success(dataObj)
            } else {
                Result.failure(IllegalStateException(root.optString("error", "Unknown engine error")))
            }
        } catch (e: Exception) {
            Result.failure(e)
        }
    }

    fun parseBrowse(raw: String): BrowseState {
        val data = unwrapEnvelope(raw).getOrNull() ?: return BrowseState()
        val folders = mutableListOf<String>()
        val fArr = data.optJSONArray("folders") ?: JSONArray()
        for (i in 0 until fArr.length()) {
            val item = fArr.opt(i)
            when (item) {
                is String -> folders.add(item)
                is JSONObject -> {
                    val name = item.optString("name", item.optString("prefix", ""))
                    if (name.isNotEmpty()) folders.add(name)
                }
            }
        }
        val files = mutableListOf<BrowseFileItem>()
        val arr = data.optJSONArray("files") ?: JSONArray()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val key = o.optString("key", "")
            val name = o.optString("name", key.substringAfterLast('/'))
            files.add(
                BrowseFileItem(
                    key = key,
                    name = name,
                    size = o.optLong("size", 0L),
                    contentType = o.optString("content_type", "application/octet-stream"),
                    scope = o.optString("storage_scope", "common"),
                    uploadedByName = o.optString("uploaded_by_name", ""),
                    uploadedFromDevice = o.optString("uploaded_from_device", ""),
                )
            )
        }
        return BrowseState(folders = folders, files = files)
    }

    fun parseVault(raw: String): VaultDetails? {
        val d = unwrapEnvelope(raw).getOrNull() ?: return null
        return VaultDetails(
            ownerId = d.optString("owner_id", ""),
            recoveryPhrase = d.optString("recovery_phrase", ""),
            displayName = d.optString("display_name", "My Devices"),
            deviceLabel = d.optString("device_label", "Android"),
            identityUri = d.optString("identity_uri", ""),
        )
    }

    fun parseSimulation(raw: String): SimulationResult? {
        val d = unwrapEnvelope(raw).getOrNull() ?: return null
        return SimulationResult(
            profileLabel = d.optString("profile_label", "RS(3,3)"),
            lrcLabel = d.optString("lrc_profile_label", "").ifBlank { null },
            readAvailabilityPercent = d.optDouble("read_availability_percent", 99.9),
            durabilityNines = d.optDouble("permanent_durability_nines", 11.0),
            physicalPer100Gb = d.optDouble("physical_storage_per_100gb", 167.0),
            failuresTolerated = d.optInt("failures_tolerated", 2),
            repairSavingsPercent = d.optDouble("repair_bandwidth_savings_percent", 0.0),
        )
    }

    fun applyStatus(prev: HiveUiState, raw: String): HiveUiState {
        val d = unwrapEnvelope(raw).getOrNull() ?: return prev

        val buckets = mutableListOf<String>()
        val bArr = d.optJSONArray("buckets") ?: JSONArray()
        for (i in 0 until bArr.length()) {
            val b = bArr.optJSONObject(i)?.optString("name", "") ?: ""
            if (b.isNotEmpty()) buckets.add(b)
        }
        if (buckets.isEmpty()) buckets.add("my-hive")

        val groups = mutableListOf<HiveGroupItem>()
        val gArr = d.optJSONArray("groups") ?: JSONArray()
        for (i in 0 until gArr.length()) {
            val g = gArr.optJSONObject(i) ?: continue
            val gBuckets = mutableListOf<String>()
            val gbArr = g.optJSONArray("buckets") ?: JSONArray()
            for (j in 0 until gbArr.length()) {
                val bn = gbArr.optString(j, "")
                if (bn.isNotEmpty()) gBuckets.add(bn)
            }
            val devs = mutableListOf<HiveDeviceItem>()
            val dArr = g.optJSONArray("devices") ?: JSONArray()
            for (j in 0 until dArr.length()) {
                val dev = dArr.optJSONObject(j) ?: continue
                devs.add(
                    HiveDeviceItem(
                        deviceId = dev.optString("device_id", ""),
                        deviceName = dev.optString("device_name", "Device"),
                        isLocal = dev.optBoolean("is_local", false),
                        online = dev.optBoolean("online", false),
                        lastSeen = dev.optString("last_seen", "").ifBlank { null },
                        transport = dev.optString("transport", "p2p"),
                        ownerVaultId = dev.optString("owner_vault_id", "").ifBlank { null },
                        ownerName = dev.optString("owner_name", "").ifBlank { null },
                    )
                )
            }
            val stObj = g.optJSONObject("storage")
            val storage = HiveStorageBreakdown(
                myDataBytes = stObj?.optLong("my_data_bytes", 0L) ?: 0L,
                myFilesCount = stObj?.optInt("my_files_count", 0) ?: 0,
                othersDataBytes = stObj?.optLong("others_data_bytes", 0L) ?: 0L,
                othersFilesCount = stObj?.optInt("others_files_count", 0) ?: 0,
                parityOverheadBytes = stObj?.optLong("parity_overhead_bytes", 0L) ?: 0L,
                totalLocalBytes = stObj?.optLong("total_local_bytes", 0L) ?: 0L,
                quotaBytes = if (stObj != null && !stObj.isNull("quota_bytes")) {
                    stObj.optLong("quota_bytes", 0L).takeIf { it > 0L }
                } else {
                    null
                },
            )
            groups.add(
                HiveGroupItem(
                    id = g.optString("id", ""),
                    name = g.optString("name", "Hive"),
                    onlineDevices = g.optInt("online_devices", 0),
                    totalDevices = g.optInt("total_devices", devs.size),
                    buckets = gBuckets,
                    magnetUri = g.optString("magnet_uri", ""),
                    qrUri = g.optString("qr_uri", "").ifBlank { g.optString("magnet_uri", "") },
                    storage = storage,
                    devices = devs,
                )
            )
        }

        val v3 = d.optJSONObject("v3")
        val snaps = mutableListOf<SnapshotItem>()
        val sArr = v3?.optJSONArray("snapshots") ?: JSONArray()
        for (i in 0 until sArr.length()) {
            val s = sArr.optJSONObject(i) ?: continue
            snaps.add(
                SnapshotItem(
                    snapshotId = s.optString("snapshot_id", ""),
                    label = s.optString("label", "Backup"),
                    objectCount = s.optInt("object_count", 0),
                    totalBytes = s.optLong("total_bytes", 0L),
                    pinnedShardCount = s.optInt("pinned_shard_count", 0),
                    isLocked = s.optBoolean("is_locked", true),
                    lockedUntil = s.optString("locked_until", ""),
                )
            )
        }

        val localNode = d.optJSONObject("local_node")
        val devProf = localNode?.optJSONObject("device_profile")
        val orgStatus = d.optJSONObject("status")
        val dur = orgStatus?.optJSONObject("durability")
        val prof = dur?.optJSONObject("profile")
        val k = prof?.optInt("data_shards", 1) ?: 1
        val m = prof?.optInt("parity_shards", 0) ?: 0

        val selectedGroupId = prev.selectedGroupId
            ?.takeIf { id -> groups.any { it.id == id } }
            ?: groups.firstOrNull()?.id
        val activeGroupBuckets = groups
            .firstOrNull { it.id == selectedGroupId }
            ?.buckets
            ?.filter { buckets.contains(it) }
            .orEmpty()
        val scopedBuckets = if (activeGroupBuckets.isNotEmpty()) activeGroupBuckets else buckets
        val selectedBucket = if (scopedBuckets.contains(prev.selectedBucket)) {
            prev.selectedBucket
        } else {
            scopedBuckets.first()
        }

        return prev.copy(
            engineReady = true,
            nativeLoaded = S3HiveNative.isLoaded,
            localNodeId = d.optString("local_node_id", prev.localNodeId),
            deviceLabel = d.optString("device_label", "Android"),
            userDisplayName = d.optString("user_display_name", "My Devices"),
            vaultOwnerId = d.optString("vault_owner_id", prev.vaultOwnerId),
            irohNodeId = d.optString("iroh_node_id", "").ifBlank { null },
            p2pOnline = d.optBoolean("p2p_online", false),
            storageRole = devProf?.optString("storage_role", prev.storageRole) ?: prev.storageRole,
            localShardCount = localNode?.optInt("shard_count", 0) ?: 0,
            localBytesStored = localNode?.optLong("bytes_stored", 0L) ?: 0L,
            aliveNodes = orgStatus?.optInt("alive_nodes", 1) ?: 1,
            totalNodes = orgStatus?.optInt("total_nodes", 1) ?: 1,
            durabilityNines = dur?.optDouble("effective_durability_nines", 0.0) ?: 0.0,
            profileLabel = "RS($k,$m)",
            selectedGroupId = selectedGroupId,
            selectedBucket = selectedBucket,
            buckets = buckets,
            groups = groups,
            snapshots = snaps,
        )
    }
}
