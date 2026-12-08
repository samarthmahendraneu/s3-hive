package com.s3hive.app.core

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.provider.OpenableColumns
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.s3hive.app.ui.theme.UiMode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

class S3HiveViewModel(application: Application) : AndroidViewModel(application) {
    private val _state = MutableStateFlow(HiveUiState(nativeLoaded = S3HiveNative.isLoaded))
    val state: StateFlow<HiveUiState> = _state.asStateFlow()

    @Volatile
    private var handle: Long = 0L

    @Volatile
    private var pendingDeepLink: String? = null

    private val prefs = application.getSharedPreferences("s3hive_prefs", Context.MODE_PRIVATE)

    private val powerReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            refreshPowerTelemetry(appActive = true)
        }
    }

    init {
        val overnight = prefs.getBoolean("overnight_sync", true)
        val quotaMb = prefs.getLong("quota_mb", 16_384L)
        val savedMode = if (prefs.getString("ui_mode", "everyday") == "tech") UiMode.TECH else UiMode.EVERYDAY
        val onboarded = prefs.getBoolean("onboarding_complete", false)
        val gridView = prefs.getBoolean("files_grid_view", false)
        _state.update {
            it.copy(
                overnightSyncEnabled = overnight,
                quotaMb = quotaMb,
                uiMode = savedMode,
                onboardingComplete = onboarded,
                isGridView = gridView,
            )
        }
        ChargingSyncWorker.schedule(application, overnight)

        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_POWER_CONNECTED)
            addAction(Intent.ACTION_POWER_DISCONNECTED)
            addAction(Intent.ACTION_BATTERY_CHANGED)
        }
        ContextCompat.registerReceiver(
            application,
            powerReceiver,
            filter,
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )

        bootEngine(quotaMb)
    }

    private fun bootEngine(quotaMb: Long) {
        viewModelScope.launch(Dispatchers.IO) {
            if (!S3HiveNative.isLoaded) {
                _state.update {
                    it.copy(
                        bannerMessage = "Native Rust library (libs3_fly_android.so) not bundled in this build.",
                        bannerIsError = true,
                    )
                }
                return@launch
            }
            val dataDir = File(getApplication<Application>().filesDir, "s3hive_data").apply {
                mkdirs()
            }.absolutePath
            val modelSlug = Build.MODEL.lowercase().replace(Regex("[^a-z0-9]+"), "-").trim('-')
                .ifBlank { "phone" }
            val nodeId = "android-$modelSlug"
            val h = S3HiveNative.nativeBoot(dataDir, nodeId, "s3-hive-personal-swarm", quotaMb)
            if (h == 0L) {
                _state.update {
                    it.copy(bannerMessage = "Failed to start embedded S3-Hive Rust engine", bannerIsError = true)
                }
                return@launch
            }
            handle = h
            refreshPowerTelemetrySync(appActive = true)
            refreshAllSync()
            runSimulation(6, 3, 85, true)
            val queued = pendingDeepLink
            if (queued != null) {
                pendingDeepLink = null
                handleScannedOrDeepLink(queued)
            }
        }
    }

    fun onAppForegroundChanged(active: Boolean) {
        refreshPowerTelemetry(appActive = active)
    }

    private fun refreshPowerTelemetry(appActive: Boolean) {
        viewModelScope.launch(Dispatchers.IO) {
            refreshPowerTelemetrySync(appActive)
        }
    }

    private fun refreshPowerTelemetrySync(appActive: Boolean) {
        val h = handle
        if (h == 0L) return
        val app = getApplication<Application>()
        val bm = app.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
        val pct = bm?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)?.coerceIn(0, 100) ?: 80
        val charging = bm?.isCharging ?: false
        S3HiveNative.nativeUpdateMobilePower(h, charging, appActive, pct)
        _state.update { it.copy(isCharging = charging, batteryPercent = pct) }
    }

    fun refreshAll() {
        viewModelScope.launch(Dispatchers.IO) {
            refreshAllSync()
        }
    }

    private fun refreshAllSync() {
        val h = handle
        if (h == 0L) return
        val statusRaw = S3HiveNative.nativeGetStatusJson(h)
        val vaultRaw = S3HiveNative.nativeGetVaultJson(h)
        val updated = HiveJsonParser.applyStatus(_state.value, statusRaw)
        val vault = HiveJsonParser.parseVault(vaultRaw) ?: updated.vault
        val browseRaw = S3HiveNative.nativeBrowseJson(
            h,
            updated.selectedBucket,
            updated.currentPrefix,
            updated.activeLane.wire,
        )
        val browse = HiveJsonParser.parseBrowse(browseRaw)
        val shouldMarkOnboarded = updated.onboardingComplete || updated.groups.isNotEmpty() || browse.files.isNotEmpty()
        if (shouldMarkOnboarded && !updated.onboardingComplete) {
            prefs.edit().putBoolean("onboarding_complete", true).apply()
        }
        _state.value = updated.copy(
            vault = vault,
            browse = browse,
            onboardingComplete = shouldMarkOnboarded,
        )
    }

    fun setUiMode(mode: UiMode) {
        prefs.edit().putString("ui_mode", if (mode == UiMode.TECH) "tech" else "everyday").apply()
        _state.update { it.copy(uiMode = mode) }
    }

    fun setGridView(grid: Boolean) {
        prefs.edit().putBoolean("files_grid_view", grid).apply()
        _state.update { it.copy(isGridView = grid) }
    }

    fun completeOnboarding(startInPrivate: Boolean = false) {
        prefs.edit().putBoolean("onboarding_complete", true).apply()
        _state.update {
            it.copy(
                onboardingComplete = true,
                activeLane = if (startInPrivate) PrivacyLane.PRIVATE_VAULT else it.activeLane,
                currentPrefix = "",
            )
        }
        refreshAll()
    }

    fun selectGroup(groupId: String) {
        val grp = _state.value.groups.firstOrNull { it.id == groupId }
        val nextBucket = grp?.buckets?.firstOrNull { _state.value.buckets.contains(it) }
            ?: _state.value.selectedBucket
        _state.update {
            it.copy(
                selectedGroupId = groupId,
                selectedBucket = nextBucket,
                currentPrefix = "",
            )
        }
        refreshAll()
    }

    fun selectBucket(bucket: String) {
        _state.update { it.copy(selectedBucket = bucket, currentPrefix = "") }
        refreshAll()
    }

    fun selectLane(lane: PrivacyLane) {
        _state.update { it.copy(activeLane = lane, currentPrefix = "") }
        refreshAll()
    }

    fun navigateToPrefix(prefix: String) {
        _state.update { it.copy(currentPrefix = prefix) }
        refreshAll()
    }

    fun clearBanner() {
        _state.update { it.copy(bannerMessage = null, bannerIsError = false) }
    }

    fun uploadUri(uri: Uri) {
        val app = getApplication<Application>()
        val cr = app.contentResolver
        val fileName = queryDisplayName(cr, uri) ?: "upload-${System.currentTimeMillis()}"
        val mime = cr.getType(uri) ?: "application/octet-stream"
        val uploadId = UUID.randomUUID().toString()
        val bucket = _state.value.selectedBucket
        val key = _state.value.currentPrefix + fileName
        val lane = _state.value.activeLane

        _state.update { st ->
            st.copy(
                activeUploads = st.activeUploads + ActiveUploadItem(
                    id = uploadId,
                    fileName = fileName,
                    stageLabel = "Encrypting & sharding...",
                    progress = 0.25f,
                )
            )
        }

        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            try {
                val bytes = cr.openInputStream(uri)?.use { it.readBytes() }
                    ?: throw IllegalStateException("Could not read selected file")
                updateUploadProgress(uploadId, 0.65f, "Burst-syncing to Hive...")
                val raw = S3HiveNative.nativePutObjectJson(h, bucket, key, mime, lane.wire, bytes)
                val res = HiveJsonParser.unwrapEnvelope(raw)
                if (res.isSuccess) {
                    updateUploadProgress(uploadId, 1.0f, "Encrypted & saved", complete = true)
                    refreshAllSync()
                    delay(1200)
                    removeUpload(uploadId)
                } else {
                    removeUpload(uploadId)
                    setBanner(res.exceptionOrNull()?.message ?: "Upload failed", isError = true)
                }
            } catch (e: Exception) {
                removeUpload(uploadId)
                setBanner("Upload failed: ${e.message}", isError = true)
            }
        }
    }

    private fun updateUploadProgress(id: String, progress: Float, stage: String, complete: Boolean = false) {
        _state.update { st ->
            st.copy(
                activeUploads = st.activeUploads.map {
                    if (it.id == id) it.copy(progress = progress, stageLabel = stage, isComplete = complete)
                    else it
                }
            )
        }
    }

    private fun removeUpload(id: String) {
        _state.update { st ->
            st.copy(activeUploads = st.activeUploads.filterNot { it.id == id })
        }
    }

    fun deleteFile(key: String) {
        val bucket = _state.value.selectedBucket
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(S3HiveNative.nativeDeleteObjectJson(h, bucket, key))
            if (res.isSuccess) {
                setBanner("Deleted ${key.substringAfterLast('/')}", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Delete failed", isError = true)
            }
        }
    }

    fun shareFile(file: BrowseFileItem, onReady: (Intent) -> Unit) {
        prepareLocalFileIntent(file, Intent.ACTION_SEND, onReady)
    }

    fun openFile(file: BrowseFileItem, onReady: (Intent) -> Unit) {
        prepareLocalFileIntent(file, Intent.ACTION_VIEW, onReady)
    }

    private fun prepareLocalFileIntent(file: BrowseFileItem, action: String, onReady: (Intent) -> Unit) {
        val bucket = _state.value.selectedBucket
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val bytes = S3HiveNative.nativeGetObjectBytes(h, bucket, file.key)
            if (bytes == null) {
                setBanner("Could not decrypt '${file.name}'", isError = true)
                return@launch
            }
            val app = getApplication<Application>()
            val outFile = File(app.cacheDir, file.name.replace('/', '_'))
            outFile.writeBytes(bytes)
            val uri = FileProvider.getUriForFile(app, "${app.packageName}.fileprovider", outFile)
            val mime = file.contentType.ifBlank { "*/*" }
            val intent = if (action == Intent.ACTION_VIEW) {
                Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, mime)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            } else {
                Intent(Intent.ACTION_SEND).apply {
                    type = mime
                    putExtra(Intent.EXTRA_STREAM, uri)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            }
            withContext(Dispatchers.Main) { onReady(intent) }
        }
    }

    fun createFolder(name: String) {
        val clean = name.trim().trim('/')
        if (clean.isEmpty()) return
        val bucket = _state.value.selectedBucket
        val full = _state.value.currentPrefix + clean
        val lane = _state.value.activeLane
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeCreateFolderJson(h, bucket, full, lane.wire)
            )
            if (res.isSuccess) {
                setBanner("Created folder '$clean'", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Folder creation failed", isError = true)
            }
        }
    }

    fun createSpace(name: String, groupId: String? = _state.value.selectedGroupId) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        val lane = _state.value.activeLane
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeCreateBucketJson(h, clean, lane.wire, groupId ?: "")
            )
            if (res.isSuccess) {
                setBanner("Created folder '$clean'", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Folder creation failed", isError = true)
            }
        }
    }

    fun createHive(name: String, passphrase: String) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeCreateGroupJson(h, clean, passphrase.trim(), "")
            )
            if (res.isSuccess) {
                setBanner("Created Hive '$clean'", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Could not create Hive", isError = true)
            }
        }
    }

    fun joinHiveByPassphrase(name: String, passphrase: String, peerHint: String) {
        if (name.isBlank() || passphrase.isBlank()) return
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            _state.update { it.copy(isSyncing = true) }
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeJoinGroupJson(h, name.trim(), passphrase.trim(), peerHint.trim())
            )
            _state.update { it.copy(isSyncing = false) }
            if (res.isSuccess) {
                setBanner("Joined Hive '${name.trim()}'", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Join failed", isError = true)
            }
        }
    }

    fun handleScannedOrDeepLink(raw: String) {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return
        val normalized = if (trimmed.startsWith("s3hive://")) {
            "s3fly://" + trimmed.removePrefix("s3hive://")
        } else {
            trimmed
        }
        if (handle == 0L) {
            pendingDeepLink = normalized
            setBanner("Opening S3-Hive link as soon as engine finishes starting...", isError = false)
            return
        }
        if (!prefs.getBoolean("onboarding_complete", false)) {
            prefs.edit().putBoolean("onboarding_complete", true).apply()
            _state.update { it.copy(onboardingComplete = true) }
        }
        if (normalized.startsWith("s3fly://identity?")) {
            linkUserIdentity(normalized)
        } else if (normalized.startsWith("s3fly://join?") || normalized.startsWith("magnet:?")) {
            joinHiveByLink(normalized)
        } else {
            linkUserIdentity(normalized)
        }
    }

    fun joinHiveByLink(magnetUri: String) {
        if (magnetUri.isBlank()) return
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            _state.update { it.copy(isSyncing = true) }
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeJoinGroupMagnetJson(h, magnetUri.trim())
            )
            _state.update { it.copy(isSyncing = false) }
            if (res.isSuccess) {
                setBanner("Joined Hive via invite link", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Invite link join failed", isError = true)
            }
        }
    }

    fun syncAllHives() {
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            _state.update { it.copy(isSyncing = true) }
            val res = HiveJsonParser.unwrapEnvelope(S3HiveNative.nativeSyncAllGroupsJson(h))
            _state.update { it.copy(isSyncing = false) }
            if (res.isSuccess) {
                val count = res.getOrNull()?.optInt("synced_groups", 0) ?: 0
                setBanner("Synced $count Hive(s) across Wi-Fi & 5G+ P2P", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Sync failed", isError = true)
            }
        }
    }

    fun setGroupQuotaMb(groupId: String, quotaMb: Long) {
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeSetGroupQuotaJson(h, groupId, quotaMb)
            )
            if (res.isSuccess) {
                val label = if (quotaMb == 0L) "Unlimited" else "${quotaMb / 1024} GB"
                setBanner("Hive storage cap set to $label", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Could not update cap", isError = true)
            }
        }
    }

    fun linkUserIdentity(uriOrPhrase: String) {
        if (uriOrPhrase.isBlank()) return
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            _state.update { it.copy(isSyncing = true) }
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeLinkUserIdentityJson(h, uriOrPhrase.trim())
            )
            _state.update { it.copy(isSyncing = false) }
            if (res.isSuccess) {
                val data = res.getOrNull()
                val migPriv = data?.optInt("migrated_private_files", 0) ?: 0
                setBanner(
                    "Devices linked! Migrated $migPriv Private Lockbox file(s) with zero data loss.",
                    isError = false,
                )
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Identity link failed", isError = true)
            }
        }
    }

    fun createSnapshot(label: String, retentionDays: Int) {
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeCreateSnapshotJson(h, label, retentionDays)
            )
            if (res.isSuccess) {
                setBanner("Locked immutable WORM snapshot for ${retentionDays}d", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Snapshot failed", isError = true)
            }
        }
    }

    fun restoreSnapshot(snapshotId: String) {
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(
                S3HiveNative.nativeRestoreSnapshotJson(h, snapshotId)
            )
            if (res.isSuccess) {
                val n = res.getOrNull()?.optInt("restored_objects", 0) ?: 0
                setBanner("Restored $n encrypted object(s) from WORM snapshot", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Restore failed", isError = true)
            }
        }
    }

    fun runMaintenanceNow() {
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            val res = HiveJsonParser.unwrapEnvelope(S3HiveNative.nativeRunMaintenanceJson(h))
            if (res.isSuccess) {
                val verified = res.getOrNull()?.optJSONObject("por_audit")?.optInt("proofs_verified", 0) ?: 0
                setBanner("Proof of Retrievability audit passed ($verified shards verified)", isError = false)
                refreshAllSync()
            } else {
                setBanner(res.exceptionOrNull()?.message ?: "Maintenance failed", isError = true)
            }
        }
    }

    fun setStorageRoleAndQuota(role: String, quotaMb: Long) {
        prefs.edit().putLong("quota_mb", quotaMb).apply()
        _state.update { it.copy(quotaMb = quotaMb) }
        viewModelScope.launch(Dispatchers.IO) {
            val h = handle
            if (h == 0L) return@launch
            S3HiveNative.nativeSetStorageRole(h, role, quotaMb)
            refreshAllSync()
        }
    }

    fun setOvernightSync(enabled: Boolean) {
        prefs.edit().putBoolean("overnight_sync", enabled).apply()
        _state.update { it.copy(overnightSyncEnabled = enabled) }
        ChargingSyncWorker.schedule(getApplication(), enabled)
    }

    fun runSimulation(peers: Int, k: Int, availPct: Int, heterogeneous: Boolean) {
        viewModelScope.launch(Dispatchers.IO) {
            if (!S3HiveNative.isLoaded) return@launch
            val raw = S3HiveNative.nativeSimulateErasureJson(peers, k, availPct, heterogeneous)
            HiveJsonParser.parseSimulation(raw)?.let { sim ->
                _state.update { it.copy(simResult = sim) }
            }
        }
    }

    private fun setBanner(message: String, isError: Boolean) {
        _state.update { it.copy(bannerMessage = message, bannerIsError = isError) }
    }

    private fun queryDisplayName(cr: android.content.ContentResolver, uri: Uri): String? {
        cr.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (idx >= 0) return c.getString(idx)
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/')
    }

    override fun onCleared() {
        try {
            getApplication<Application>().unregisterReceiver(powerReceiver)
        } catch (_: Exception) {
        }
        val h = handle
        handle = 0L
        if (h != 0L) {
            S3HiveNative.nativeShutdown(h)
        }
        super.onCleared()
    }
}
