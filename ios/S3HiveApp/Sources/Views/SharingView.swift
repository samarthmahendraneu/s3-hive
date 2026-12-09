import SwiftUI
import UIKit

struct SharingView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme

    @State private var showQrScanner = false
    @State private var showLinkQRScanner = false
    @State private var showAdvancedJoin = false
    @State private var showCreateCircle = false
    @State private var expandedQRGroupID: String? = nil
    @State private var copiedGroupID: String? = nil

    @State private var inviteLink: String = ""
    @State private var groupName: String = ""
    @State private var groupPassphrase: String = ""
    @State private var macPeerName: String = "mac-anchor"
    @State private var macEndpoint: String = ""
    @State private var newCircleName: String = ""
    @State private var newCirclePass: String = ""

    private var totalMyBytes: UInt64 {
        engine.groups.reduce(0) { $0 &+ ($1.storage?.my_data_bytes ?? 0) }
    }
    private var totalOthersBytes: UInt64 {
        engine.groups.reduce(0) { $0 &+ ($1.storage?.others_data_bytes ?? 0) }
    }
    private var totalParityBytes: UInt64 {
        engine.groups.reduce(0) { $0 &+ ($1.storage?.parity_and_meta_bytes ?? 0) }
    }
    private var totalLocalBytes: UInt64 {
        totalMyBytes &+ totalOthersBytes &+ totalParityBytes
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let gutter: CGFloat = tech ? 16 : 20

        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .center) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(tech ? "Hives & Peers" : "Your Circles")
                            .font(.title2.weight(.bold))
                            .foregroundStyle(palette.inkPrimary)
                        Text(tech ? "Wi-Fi LAN & 5G+ via iroh QUIC P2P" : "Shared groups synced directly between your devices")
                            .font(.caption)
                            .foregroundStyle(palette.inkSecondary)
                    }
                    Spacer()
                    HiveButton {
                        Task { await engine.syncAllGroupsNow() }
                    } label: {
                        Label(engine.isSyncing ? "Syncing" : "Sync", systemImage: "arrow.triangle.2.circlepath")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .background(palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }
                    .disabled(engine.isSyncing)
                }

                if tech && !engine.groups.isEmpty {
                    totalStorageBreakdownCard(palette: palette)
                }

                if engine.groups.isEmpty {
                    HiveEmptyState(
                        title: tech ? "No Hives joined yet" : "No shared circles yet",
                        subtitle: "Scan a friend's invite QR to join their group, or create your own Circle to pool storage across your devices.",
                        ctaLabel: "Scan QR Code",
                        onCta: { showQrScanner = true }
                    )
                } else {
                    ForEach(engine.groups) { grp in
                        circleCard(grp, palette: palette, tech: tech)
                    }
                }

                joinCircleCard(palette: palette, tech: tech)
                createCircleCard(palette: palette, tech: tech)
            }
            .padding(.horizontal, gutter)
            .padding(.top, 6)
            .padding(.bottom, 28)
        }
        .background(palette.canvas.ignoresSafeArea())
        .refreshable {
            await engine.syncAllGroupsNow()
        }
        .sheet(isPresented: $showQrScanner) {
            QRScannerSheet(
                title: tech ? "Scan Hive or Identity QR" : "Scan Circle QR Code",
                subtitle: "Point at a Mac, Linux, Windows, or Android S3-Hive QR code"
            ) { scanned in
                Task { await engine.handleScannedOrDeepLink(scanned) }
            }
        }
        .sheet(isPresented: $showLinkQRScanner) {
            QRScannerSheet(
                title: "Link to Mac / iPad",
                subtitle: "Point at your Mac's Pairing QR or Circle QR"
            ) { scanned in
                Task { await engine.handleScannedOrDeepLink(scanned) }
            }
        }
        .onAppear {
            if macEndpoint.isEmpty && !engine.remoteMacEndpoint.hasPrefix("s3fly://") {
                macEndpoint = engine.remoteMacEndpoint
            }
        }
    }

    @ViewBuilder
    private func totalStorageBreakdownCard(palette: HivePalette) -> some View {
        let denom = Double(max(totalLocalBytes, 1))
        let myFrac = min(1.0, Double(totalMyBytes) / denom)
        let othFrac = min(max(0.0, 1.0 - myFrac), Double(totalOthersBytes) / denom)
        let parFrac = min(max(0.0, 1.0 - myFrac - othFrac), Double(totalParityBytes) / denom)

        HiveCard {
            HStack {
                Text("iPhone Storage Breakdown")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.inkSecondary)
                Spacer()
                Text(formatByteSize(totalLocalBytes))
                    .font(.system(size: 12, weight: .bold, design: .monospaced))
                    .foregroundStyle(palette.inkPrimary)
            }
            GeometryReader { geo in
                HStack(spacing: 1) {
                    if myFrac > 0 { Rectangle().fill(palette.laneShared).frame(width: max(3, geo.size.width * myFrac)) }
                    if othFrac > 0 { Rectangle().fill(palette.laneLockbox).frame(width: max(3, geo.size.width * othFrac)) }
                    if parFrac > 0 { Rectangle().fill(palette.statusCharging).frame(width: max(3, geo.size.width * parFrac)) }
                    Spacer(minLength: 0)
                }
                .background(palette.surfaceWell)
                .clipShape(Capsule())
            }
            .frame(height: 8)
            Text("My data: \(formatByteSize(totalMyBytes)) · Others: \(formatByteSize(totalOthersBytes)) · Parity: \(formatByteSize(totalParityBytes))")
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(palette.inkSecondary)
        }
    }

    @ViewBuilder
    private func circleCard(_ grp: HiveGroupItem, palette: HivePalette, tech: Bool) -> some View {
        let st = grp.storage
        let myBytes = st?.my_data_bytes ?? 0
        let othBytes = st?.others_data_bytes ?? 0
        let parBytes = st?.parity_and_meta_bytes ?? 0
        let totBytes = st?.total_local_bytes ?? 0
        let capLabel = st?.quota_bytes.map { formatByteSize($0) } ?? "Unlimited"

        HiveCard {
            HStack(alignment: .center) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(grp.name)
                        .font(.headline.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)
                    Text("\(grp.online_devices ?? 1)/\(grp.total_devices ?? 1) online · \(formatByteSize(totBytes)) used")
                        .font(tech ? .system(size: 12, design: .monospaced) : .caption)
                        .foregroundStyle(palette.inkSecondary)
                }
                Spacer()
                LivenessPill(
                    online: (grp.online_devices ?? 0) > 0,
                    labelOverride: "\(grp.online_devices ?? 0) Online"
                )
            }

            if tech {
                Text("My data: \(formatByteSize(myBytes)) · Others: \(formatByteSize(othBytes)) · Parity: \(formatByteSize(parBytes))")
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(palette.inkSecondary)
            }

            if let devs = grp.devices, !devs.isEmpty {
                let hasUnlinkedPeer = devs.contains {
                    !$0.is_local && ($0.owner_vault_id == nil || $0.owner_vault_id != engine.vaultOwnerID)
                }
                VStack(spacing: 0) {
                    ForEach(Array(devs.enumerated()), id: \.element.id) { idx, d in
                        let isMine = d.is_local || (d.owner_vault_id != nil && d.owner_vault_id == engine.vaultOwnerID)
                        HStack(spacing: 10) {
                            Circle()
                                .fill(d.online ? palette.statusOnline : palette.statusOffline)
                                .frame(width: 8, height: 8)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(d.device_name)
                                    .font(.subheadline.weight(.medium))
                                    .foregroundStyle(palette.inkPrimary)
                                    .lineLimit(1)
                                Text(d.online
                                     ? (tech ? "Online · \(d.transport ?? "p2p")" : "Connected now")
                                     : "Last seen \(formatLastSeenAgo(d.last_seen))")
                                    .font(.caption2)
                                    .foregroundStyle(palette.inkSecondary)
                                    .lineLimit(1)
                            }
                            Spacer(minLength: 6)
                            Text(isMine ? "You" : (d.owner_name ?? "Member"))
                                .font(.caption2.weight(.semibold))
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .background(isMine ? palette.laneSharedTint : palette.laneLockboxTint)
                                .foregroundStyle(isMine ? palette.laneShared : palette.laneLockbox)
                                .clipShape(Capsule())
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        if idx < devs.count - 1 {
                            Divider().padding(.leading, 30)
                        }
                    }
                }
                .background(palette.surfaceWell)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))

                if hasUnlinkedPeer {
                    HiveButton {
                        showLinkQRScanner = true
                    } label: {
                        Label(tech ? "Own one of those devices? Scan Pairing QR to Link" : "Own one of those devices? Link it", systemImage: "qrcode.viewfinder")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.laneShared)
                    }
                }
            }

            HStack(spacing: 8) {
                if tech {
                    Menu {
                        Button("2 GB") { Task { await engine.setGroupQuota(groupID: grp.id, quotaGB: 2) } }
                        Button("5 GB") { Task { await engine.setGroupQuota(groupID: grp.id, quotaGB: 5) } }
                        Button("16 GB") { Task { await engine.setGroupQuota(groupID: grp.id, quotaGB: 16) } }
                        Button("32 GB") { Task { await engine.setGroupQuota(groupID: grp.id, quotaGB: 32) } }
                        Button("Unlimited") { Task { await engine.setGroupQuota(groupID: grp.id, quotaGB: 0) } }
                    } label: {
                        Label("Cap: \(capLabel)", systemImage: "internaldrive")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 9)
                            .background(palette.surfaceWell)
                            .clipShape(Capsule())
                    }
                }

                if let uri = grp.magnet_uri, !uri.isEmpty {
                    let qrExpanded = expandedQRGroupID == grp.id
                    let isCopied = copiedGroupID == grp.id
                    HiveButton {
                        withAnimation(.easeInOut(duration: 0.2)) {
                            expandedQRGroupID = qrExpanded ? nil : grp.id
                        }
                    } label: {
                        Label(qrExpanded ? "Hide QR" : "QR", systemImage: "qrcode")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 9)
                            .background(palette.surfaceWell)
                            .clipShape(Capsule())
                    }

                    ShareLink(item: uri) {
                        Label("Share Invite", systemImage: "square.and.arrow.up")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 9)
                            .background(palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }
                    .buttonStyle(HivePressButtonStyle())

                    HiveButton {
                        UIPasteboard.general.string = uri
                        HiveHaptics.success()
                        copiedGroupID = grp.id
                        engine.statusBanner = "Copied invite link for '\(grp.name)'"
                        Task {
                            try? await Task.sleep(nanoseconds: 1_800_000_000)
                            if copiedGroupID == grp.id { copiedGroupID = nil }
                        }
                    } label: {
                        Label(isCopied ? "Copied" : "Copy", systemImage: isCopied ? "checkmark" : "doc.on.doc")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(isCopied ? palette.statusOnline : palette.inkPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 9)
                            .background(palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }
                }
            }

            if expandedQRGroupID == grp.id, let uri = grp.magnet_uri, !uri.isEmpty {
                let qrPayload = (grp.qr_uri?.isEmpty == false) ? (grp.qr_uri ?? uri) : uri
                VStack(spacing: 8) {
                    QRCodeImageView(payload: qrPayload, size: 184)
                    Text("Scan on another iPhone or Android to join '\(grp.name)'")
                        .font(.caption2)
                        .foregroundStyle(palette.inkSecondary)
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 4)
            }
        }
    }

    @ViewBuilder
    private func joinCircleCard(palette: HivePalette, tech: Bool) -> some View {
        HiveCard {
            Text(tech ? "Join a Hive" : "Join a Circle")
                .font(.headline.weight(.bold))
                .foregroundStyle(palette.inkPrimary)
            Text("Scan an invite or pairing QR code from Mac, Linux, Windows, or Android.")
                .font(.caption)
                .foregroundStyle(palette.inkSecondary)

            HiveButton {
                showQrScanner = true
            } label: {
                Label("Scan QR Code", systemImage: "qrcode.viewfinder")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.onAccentPrimary)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 12)
                    .background(palette.accentPrimary)
                    .clipShape(Capsule())
            }

            DisclosureGroup(tech ? "Paste invite link or join by passphrase" : "Have an invite link?", isExpanded: $showAdvancedJoin) {
                VStack(alignment: .leading, spacing: 10) {
                    TextField("Paste s3fly://join?... or identity link", text: $inviteLink)
                        .textFieldStyle(.roundedBorder)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    if !inviteLink.trimmingCharacters(in: .whitespaces).isEmpty {
                        Button("Join From Link") {
                            let uri = inviteLink
                            inviteLink = ""
                            Task { await engine.handleScannedOrDeepLink(uri) }
                        }
                        .buttonStyle(.borderedProminent)
                    }

                    if tech {
                        TextField("Hive Name", text: $groupName)
                            .textFieldStyle(.roundedBorder)
                            .textInputAutocapitalization(.never)
                        SecureField("Shared Passphrase", text: $groupPassphrase)
                            .textFieldStyle(.roundedBorder)
                        Button("Join or Create by Passphrase") {
                            let n = groupName
                            let p = groupPassphrase
                            groupName = ""
                            groupPassphrase = ""
                            Task { await engine.joinSwarmGroup(name: n, passphrase: p) }
                        }
                        .buttonStyle(.bordered)
                        .disabled(groupName.isEmpty || groupPassphrase.isEmpty)

                        TextField("Peer Name", text: $macPeerName)
                            .textFieldStyle(.roundedBorder)
                            .textInputAutocapitalization(.never)
                        TextField("http://10.0.0.x:9000 or iroh ID", text: $macEndpoint)
                            .textFieldStyle(.roundedBorder)
                            .textInputAutocapitalization(.never)
                        Button("Connect Direct LAN / iroh Peer") {
                            let ep = macEndpoint
                            Task { await engine.pairWithMacPeer(peerName: macPeerName, endpointOrIroh: ep) }
                        }
                        .buttonStyle(.bordered)
                        .disabled(macEndpoint.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
                .padding(.top, 8)
            }
        }
    }

    @ViewBuilder
    private func createCircleCard(palette: HivePalette, tech: Bool) -> some View {
        HiveCard {
            DisclosureGroup(tech ? "Create New Hive" : "Create a New Circle", isExpanded: $showCreateCircle) {
                VStack(alignment: .leading, spacing: 10) {
                    TextField(tech ? "Hive Name" : "Circle Name (e.g. Family Photos)", text: $newCircleName)
                        .textFieldStyle(.roundedBorder)
                    if tech {
                        SecureField("Passcode", text: $newCirclePass)
                            .textFieldStyle(.roundedBorder)
                    }
                    Button(tech ? "Create Hive" : "Create Circle") {
                        let name = newCircleName
                        let pass = newCirclePass.isEmpty ? UUID().uuidString : newCirclePass
                        newCircleName = ""
                        newCirclePass = ""
                        Task { await engine.joinSwarmGroup(name: name, passphrase: pass) }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(newCircleName.trimmingCharacters(in: .whitespaces).isEmpty)
                }
                .padding(.top, 8)
            }
        }
    }
}
