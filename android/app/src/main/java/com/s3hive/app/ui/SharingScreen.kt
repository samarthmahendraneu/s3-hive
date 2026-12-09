package com.s3hive.app.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.QrCode2
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Sync
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.s3hive.app.core.HiveGroupItem
import com.s3hive.app.core.HiveUiState
import com.s3hive.app.core.S3HiveViewModel
import com.s3hive.app.core.formatBytes
import com.s3hive.app.core.formatLastSeenAgo
import com.s3hive.app.ui.components.HiveCard
import com.s3hive.app.ui.components.HiveEmptyState
import com.s3hive.app.ui.components.LivenessPill
import com.s3hive.app.ui.components.feedbackClickable
import com.s3hive.app.ui.components.withTapFeedback
import com.s3hive.app.ui.theme.HiveMonoStyle
import com.s3hive.app.ui.theme.HiveTheme

@Composable
fun SharingScreen(
    state: HiveUiState,
    vm: S3HiveViewModel,
    onOpenIdentityQrScanner: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val colors = HiveTheme.colors
    val density = HiveTheme.density
    val tech = HiveTheme.isTech

    var showHiveQrScanner by remember { mutableStateOf(false) }
    var showAdvancedJoin by remember { mutableStateOf(false) }
    var showCreateCircle by remember { mutableStateOf(false) }
    var joinName by remember { mutableStateOf("") }
    var joinPass by remember { mutableStateOf("") }
    var joinHint by remember { mutableStateOf("") }
    var inviteLink by remember { mutableStateOf("") }
    var newHiveName by remember { mutableStateOf("") }
    var newHivePass by remember { mutableStateOf("") }

    LazyColumn(
        modifier = modifier.fillMaxSize(),
        contentPadding = PaddingValues(
            start = density.gutter,
            end = density.gutter,
            top = 6.dp,
            bottom = 28.dp,
        ),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = if (tech) "Hives & Peers" else "Your Circles",
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold,
                        color = colors.inkPrimary,
                    )
                    Text(
                        text = if (tech) {
                            "Wi-Fi LAN & 5G+ via iroh QUIC P2P"
                        } else {
                            "Shared groups synced directly between your devices"
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.inkSecondary,
                    )
                }
                OutlinedButton(
                    onClick = withTapFeedback { vm.syncAllHives() },
                    shape = CircleShape,
                    border = BorderStroke(1.dp, colors.rimSubtle),
                ) {
                    Icon(Icons.Default.Sync, contentDescription = "Sync", modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(if (state.isSyncing) "Syncing" else "Sync")
                }
            }
        }

        if (state.groups.isEmpty()) {
            item {
                HiveEmptyState(
                    title = if (tech) "No Hives joined yet" else "No shared circles yet",
                    subtitle = "Scan a friend's invite QR to join their group, or create your own Circle to pool storage across your devices.",
                    ctaLabel = "Scan QR Code",
                    onCta = { showHiveQrScanner = true },
                )
            }
        }

        // Active Circles / Hives
        items(state.groups, key = { it.id }) { group ->
            HiveGroupCard(
                group = group,
                myVaultId = state.vaultOwnerId,
                techMode = tech,
                onShareInvite = {
                    val shareIntent = Intent(Intent.ACTION_SEND).apply {
                        type = "text/plain"
                        putExtra(Intent.EXTRA_SUBJECT, "Join my S3-Hive circle: ${group.name}")
                        putExtra(Intent.EXTRA_TEXT, group.magnetUri)
                    }
                    context.startActivity(Intent.createChooser(shareIntent, "Share ${group.name} invite"))
                },
                onCopyInvite = {
                    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    cm.setPrimaryClip(ClipData.newPlainText("S3-Hive Invite", group.magnetUri))
                },
                onSetQuotaMb = { mb -> vm.setGroupQuotaMb(group.id, mb) },
                onScanIdentityQr = onOpenIdentityQrScanner,
            )
        }

        // Join via QR (simple upfront, manual/URI collapsed in Tech/Advanced)
        item {
            HiveCard {
                Text(
                    text = if (tech) "Join a Hive" else "Join a Circle",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = colors.inkPrimary,
                )
                Text(
                    text = "Point your camera at a Hive invite or pairing QR code from Mac, Linux, Windows, or iPhone.",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.inkSecondary,
                )
                Button(
                    onClick = withTapFeedback { showHiveQrScanner = true },
                    shape = CircleShape,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.accentPrimary,
                        contentColor = colors.onAccentPrimary,
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = 48.dp),
                ) {
                    Icon(Icons.Default.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Scan QR Code", fontWeight = FontWeight.SemiBold)
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .feedbackClickable { showAdvancedJoin = !showAdvancedJoin }
                        .padding(vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (tech) "Paste invite link or join by passphrase" else "Have an invite link?",
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.inkSecondary,
                    )
                    Icon(
                        imageVector = if (showAdvancedJoin) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                        contentDescription = null,
                        tint = colors.inkSecondary,
                    )
                }

                AnimatedVisibility(visible = showAdvancedJoin) {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        OutlinedTextField(
                            value = inviteLink,
                            onValueChange = { inviteLink = it },
                            label = { Text("Paste s3fly://join?... or identity link") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = {
                                focus.clearFocus()
                                vm.handleScannedOrDeepLink(inviteLink)
                                inviteLink = ""
                            }),
                        )
                        if (inviteLink.isNotBlank()) {
                            OutlinedButton(
                                onClick = withTapFeedback {
                                    focus.clearFocus()
                                    vm.handleScannedOrDeepLink(inviteLink)
                                    inviteLink = ""
                                },
                                shape = CircleShape,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Icon(Icons.Default.Link, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Join From Link")
                            }
                        }

                        if (tech) {
                            OutlinedTextField(
                                value = joinName,
                                onValueChange = { joinName = it },
                                label = { Text("Hive Name") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            OutlinedTextField(
                                value = joinPass,
                                onValueChange = { joinPass = it },
                                label = { Text("Shared Passphrase") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            OutlinedTextField(
                                value = joinHint,
                                onValueChange = { joinHint = it },
                                label = { Text("Optional Mac/PC LAN URL or iroh ID") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                                keyboardActions = KeyboardActions(onDone = { focus.clearFocus() }),
                            )
                            Button(
                                onClick = withTapFeedback {
                                    focus.clearFocus()
                                    vm.joinHiveByPassphrase(joinName, joinPass, joinHint)
                                },
                                enabled = joinName.isNotBlank() && joinPass.isNotBlank(),
                                shape = CircleShape,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text("Join by Passphrase")
                            }
                        }
                    }
                }
            }
        }

        // Create New Circle / Hive (collapsible in Everyday, open in Tech)
        item {
            HiveCard {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .feedbackClickable { showCreateCircle = !showCreateCircle },
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (tech) "Create New Hive" else "Create a New Circle",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = colors.inkPrimary,
                    )
                    Icon(
                        imageVector = if (showCreateCircle || tech) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                        contentDescription = null,
                        tint = colors.inkSecondary,
                    )
                }

                AnimatedVisibility(visible = showCreateCircle || tech) {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        OutlinedTextField(
                            value = newHiveName,
                            onValueChange = { newHiveName = it },
                            label = { Text(if (tech) "Hive Name" else "Circle Name (e.g. Family Photos)") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        if (tech) {
                            OutlinedTextField(
                                value = newHivePass,
                                onValueChange = { newHivePass = it },
                                label = { Text("Optional Passphrase") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                                keyboardActions = KeyboardActions(onDone = { focus.clearFocus() }),
                            )
                        }
                        OutlinedButton(
                            onClick = withTapFeedback {
                                focus.clearFocus()
                                vm.createHive(newHiveName, newHivePass)
                                newHiveName = ""
                                newHivePass = ""
                            },
                            enabled = newHiveName.isNotBlank(),
                            shape = CircleShape,
                            border = BorderStroke(1.dp, colors.rimSubtle),
                            modifier = Modifier
                                .fillMaxWidth()
                                .defaultMinSize(minHeight = 46.dp),
                        ) {
                            Text(if (tech) "Create Hive" else "Create Circle", fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
            }
        }
    }

    if (showHiveQrScanner) {
        QrScannerDialog(
            title = if (tech) "Scan Hive or Identity QR" else "Scan Circle QR Code",
            subtitle = "Point at a Mac, Linux, Windows, or iPhone S3-Hive QR code",
            onScanned = { scanned -> vm.handleScannedOrDeepLink(scanned) },
            onDismiss = { showHiveQrScanner = false },
        )
    }
}

@Composable
private fun HiveGroupCard(
    group: HiveGroupItem,
    myVaultId: String,
    techMode: Boolean,
    onShareInvite: () -> Unit,
    onCopyInvite: () -> Unit,
    onSetQuotaMb: (Long) -> Unit,
    onScanIdentityQr: () -> Unit,
) {
    val colors = HiveTheme.colors
    val st = group.storage
    val totalBar = (st.myDataBytes + st.othersDataBytes + st.parityOverheadBytes).coerceAtLeast(1L)
    val myFrac = (st.myDataBytes.toFloat() / totalBar).coerceIn(0f, 1f)
    val othersFrac = (st.othersDataBytes.toFloat() / totalBar).coerceIn(0f, 1f)
    val parityFrac = (st.parityOverheadBytes.toFloat() / totalBar).coerceIn(0f, 1f)

    val hasUnlinkedOtherDevice = group.devices.any { dev ->
        !dev.isLocal && (dev.ownerVaultId == null || dev.ownerVaultId != myVaultId)
    }
    var showQr by remember(group.id) { mutableStateOf(false) }

    HiveCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = group.name,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = colors.inkPrimary,
                )
                Text(
                    text = "${group.onlineDevices}/${group.totalDevices} online · ${formatBytes(st.totalLocalBytes)} used",
                    style = if (techMode) HiveMonoStyle.copy(fontSize = 12.sp) else MaterialTheme.typography.bodySmall,
                    color = colors.inkSecondary,
                )
            }
            LivenessPill(online = group.onlineDevices > 0, labelOverride = "${group.onlineDevices} Online")
        }

        if (techMode) {
            // Tech Mode Storage Breakdown Bar + Per-Hive Caps
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(9.dp)
                    .clip(CircleShape)
                    .background(colors.surfaceWell),
            ) {
                if (myFrac > 0f) {
                    Box(modifier = Modifier.weight(myFrac).height(9.dp).background(colors.laneShared))
                }
                if (othersFrac > 0f) {
                    Box(modifier = Modifier.weight(othersFrac).height(9.dp).background(colors.laneLockbox))
                }
                if (parityFrac > 0f) {
                    Box(modifier = Modifier.weight(parityFrac).height(9.dp).background(colors.statusCharging))
                }
            }
            Text(
                text = "My data: ${formatBytes(st.myDataBytes)} (${st.myFilesCount}) · For others: ${formatBytes(st.othersDataBytes)} (${st.othersFilesCount}) · Parity: ${formatBytes(st.parityOverheadBytes)}",
                style = HiveMonoStyle.copy(fontSize = 11.sp),
                color = colors.inkSecondary,
            )

            val caps = listOf(
                5_120L to "5 GB",
                25_600L to "25 GB",
                102_400L to "100 GB",
                0L to "Unlimited",
            )
            val currentMb = (st.quotaBytes ?: 0L) / (1024L * 1024L)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                caps.forEach { (mb, label) ->
                    FilterChip(
                        selected = currentMb == mb,
                        onClick = withTapFeedback { onSetQuotaMb(mb) },
                        label = { Text(label) },
                    )
                }
            }
        }

        // Devices List
        group.devices.forEach { dev ->
            val isYours = dev.isLocal || (dev.ownerVaultId != null && dev.ownerVaultId == myVaultId)
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = colors.surfaceWell,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(if (dev.online) colors.statusOnline else colors.statusOffline),
                        )
                        Spacer(Modifier.width(10.dp))
                        Column {
                            Text(
                                text = dev.deviceName,
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = colors.inkPrimary,
                            )
                            Text(
                                text = if (dev.online) {
                                    if (techMode) dev.transport else "Connected now"
                                } else {
                                    val base = "Last seen ${formatLastSeenAgo(dev.lastSeen)}"
                                    if (techMode) "$base · ${dev.transport}" else base
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = colors.inkSecondary,
                            )
                        }
                    }

                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        LivenessPill(online = dev.online)
                        Surface(
                            color = if (isYours) colors.laneSharedTint else colors.laneLockboxTint,
                            shape = CircleShape,
                        ) {
                            Text(
                                text = if (isYours) "You" else (dev.ownerName ?: "Member"),
                                style = MaterialTheme.typography.labelSmall,
                                color = if (isYours) colors.laneShared else colors.laneLockbox,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            )
                        }
                    }
                }
            }
        }

        // Invite actions
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedButton(
                onClick = withTapFeedback { showQr = !showQr },
                shape = CircleShape,
                border = BorderStroke(1.dp, colors.rimSubtle),
                modifier = Modifier.defaultMinSize(minHeight = 44.dp),
            ) {
                Icon(Icons.Default.QrCode2, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(4.dp))
                Text(if (showQr) "Hide" else "QR")
            }
            OutlinedButton(
                onClick = withTapFeedback(onShareInvite),
                shape = CircleShape,
                border = BorderStroke(1.dp, colors.rimSubtle),
                modifier = Modifier
                    .weight(1f)
                    .defaultMinSize(minHeight = 44.dp),
            ) {
                Icon(Icons.Default.Share, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Share Invite")
            }
            OutlinedButton(
                onClick = withTapFeedback(onCopyInvite),
                shape = CircleShape,
                border = BorderStroke(1.dp, colors.rimSubtle),
                modifier = Modifier.defaultMinSize(minHeight = 44.dp),
            ) {
                Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Copy")
            }
        }

        AnimatedVisibility(visible = showQr) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 6.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                QrCodeCardImage(
                    payload = group.qrUri.ifBlank { group.magnetUri },
                    size = 190.dp,
                )
                Text(
                    text = "Scan on iPhone or Android to join '${group.name}'",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.inkSecondary,
                )
            }
        }

        if (hasUnlinkedOtherDevice) {
            TextButton(
                onClick = withTapFeedback(onScanIdentityQr),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(Icons.Default.QrCodeScanner, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(
                    text = if (techMode) "Own one of those devices? Scan Pairing QR to Link" else "Own one of those devices? Link it",
                    color = colors.laneShared,
                )
            }
        }
    }
}
