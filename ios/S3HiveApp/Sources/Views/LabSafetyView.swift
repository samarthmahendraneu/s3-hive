import SwiftUI
import UIKit

struct LabSafetyView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme

    @State private var showQRScanner = false
    @State private var manualLinkInput = ""
    @State private var showCopiedPill = false
    @State private var showDurabilitySheet = false
    @State private var overnightEnabled = true

    @State private var simPeers: Double = 6
    @State private var simK: Double = 3
    @State private var simAvailPct: Double = 80
    @State private var useHomeFleetMix: Bool = false
    @State private var isRunningLab: Bool = false

    private var simResult: HiveErasureSimResult {
        engine.simulateErasure(
            peers: Int(simPeers),
            k: Int(simK),
            availPct: simAvailPct,
            heterogeneousHome: useHomeFleetMix
        )
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let gutter: CGFloat = tech ? 16 : 20

        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(tech ? "Safety & Identity" : "Settings")
                        .font(.title2.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)
                    Text(tech
                         ? "Cryptographic user identity, WORM snapshots, and Shamir key shares"
                         : "Link your computer, back up recovery words, and manage storage")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)
                }

                // App Mode Card
                HiveCard {
                    Text("App Mode")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)
                    Text(tech
                         ? "Tech Mode active: showing RS parity metrics, storage breakdown bars, WORM snapshots, Shamir shares, and Node telemetry."
                         : "Everyday Mode active: calm, jargon-free backup. Switch to Tech / Pro anytime for swarm controls.")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)
                    ModeSegmentedToggle(mode: $engine.uiMode)
                }

                // Link My Devices
                HiveCard {
                    HStack(spacing: 10) {
                        Image(systemName: "person.crop.circle.badge.checkmark")
                            .font(.title3.weight(.semibold))
                            .foregroundStyle(palette.laneLockbox)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(tech ? "Link My Devices (Same User Identity)" : "Link Your Computer or Android")
                                .font(.headline.weight(.bold))
                                .foregroundStyle(palette.inkPrimary)
                            Text(tech
                                 ? (engine.vaultOwnerID.isEmpty ? "16-Word Personal Vault" : engine.vaultOwnerID)
                                 : "Sync your Private files across all your own devices")
                                .font(tech ? .caption.monospaced() : .caption)
                                .foregroundStyle(palette.inkSecondary)
                        }
                    }

                    Text(tech
                         ? "Scan the Pairing QR from your Mac, PC, or Android so your Private Lockbox and 'My data' unify automatically."
                         : "Open S3-Hive on your computer, show its Pairing QR, and scan it here so your Private files stay synced.")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)

                    HiveButton {
                        showQRScanner = true
                    } label: {
                        Label("Scan Pairing QR", systemImage: "qrcode.viewfinder")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.onAccentPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                            .background(palette.accentPrimary)
                            .clipShape(Capsule())
                    }

                    HiveButton {
                        Task { await engine.revealVaultPhraseWithFaceID() }
                    } label: {
                        Label("Show My Pairing QR & 16 Words (Face ID)", systemImage: "faceid")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 11)
                            .background(palette.surfaceWell)
                            .clipShape(Capsule())
                    }

                    if let uri = engine.revealedIdentityURI, !uri.isEmpty {
                        VStack(spacing: 10) {
                            QRCodeImageView(payload: uri, size: 190)
                            HStack(spacing: 8) {
                                Button(showCopiedPill ? "Copied!" : "Copy Pairing Link") {
                                    UIPasteboard.general.string = uri
                                    HiveHaptics.success()
                                    showCopiedPill = true
                                    Task {
                                        try? await Task.sleep(nanoseconds: 1_800_000_000)
                                        showCopiedPill = false
                                    }
                                }
                                .buttonStyle(.borderedProminent)
                                .controlSize(.small)

                                Button("Hide") {
                                    engine.revealedVaultPhrase = nil
                                    engine.revealedIdentityURI = nil
                                }
                                .buttonStyle(.bordered)
                                .controlSize(.small)
                            }
                            if let phrase = engine.revealedVaultPhrase {
                                Text(phrase)
                                    .font(.system(.caption2, design: .monospaced))
                                    .foregroundStyle(palette.inkSecondary)
                                    .multilineTextAlignment(.center)
                                    .textSelection(.enabled)
                            }
                        }
                        .frame(maxWidth: .infinity)
                        .padding(12)
                        .background(palette.laneLockboxTint)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }

                    if tech {
                        HStack(spacing: 8) {
                            TextField("Paste s3fly://identity?... or 16 words", text: $manualLinkInput)
                                .textFieldStyle(.roundedBorder)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                            Button("Link") {
                                let input = manualLinkInput
                                manualLinkInput = ""
                                Task { await engine.linkUserIdentity(uriOrPhrase: input) }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(manualLinkInput.trimmingCharacters(in: .whitespacesAndNewlines).count < 8)
                        }
                    }
                }

                // Undo Backup / WORM Snapshots
                HiveCard {
                    HStack(spacing: 8) {
                        Image(systemName: "clock.arrow.circlepath")
                            .foregroundStyle(palette.statusOnline)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(tech ? "WORM Immutable Snapshots (\(engine.snapshots.count))" : "30-Day Undo Backup")
                                .font(.headline.weight(.bold))
                                .foregroundStyle(palette.inkPrimary)
                            Text(tech
                                 ? "Write-once checkpoints pinned against ransomware or accidental wipes"
                                 : "Save a restore point so you can undo accidental deletes for 30 days")
                                .font(.caption)
                                .foregroundStyle(palette.inkSecondary)
                        }
                    }

                    HiveButton {
                        Task { await engine.createWormSnapshot() }
                    } label: {
                        Text(tech ? "Lock 30-Day WORM Snapshot" : "Save Restore Point")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.onAccentPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                            .background(palette.accentPrimary)
                            .clipShape(Capsule())
                    }

                    if !engine.snapshots.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(Array(engine.snapshots.enumerated()), id: \.element.id) { idx, snap in
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(snap.label)
                                            .font(.subheadline.weight(.medium))
                                            .foregroundStyle(palette.inkPrimary)
                                        Text(tech
                                             ? "\(snap.object_count) files · \(snap.pinned_shard_count) pinned shards"
                                             : "\(snap.object_count) files")
                                            .font(.caption2.monospaced())
                                            .foregroundStyle(palette.inkSecondary)
                                    }
                                    Spacer()
                                    Button("Restore") {
                                        HiveHaptics.light()
                                        Task { await engine.restoreWormSnapshot(id: snap.snapshot_id) }
                                    }
                                    .buttonStyle(.bordered)
                                    .controlSize(.small)
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                if idx < engine.snapshots.count - 1 {
                                    Divider().padding(.leading, 12)
                                }
                            }
                        }
                        .background(palette.surfaceWell)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                }

                // Everyday Mode includes Phone Storage & Overnight Charging right in Settings
                if !tech {
                    HiveCard {
                        Text("iPhone Storage & Battery")
                            .font(.headline.weight(.bold))
                            .foregroundStyle(palette.inkPrimary)
                        Text("Maximum space this iPhone keeps for synced backups")
                            .font(.caption)
                            .foregroundStyle(palette.inkSecondary)

                        HStack(spacing: 8) {
                            ForEach([4.0, 16.0, 64.0], id: \.self) { gb in
                                let selected = Int(engine.storageQuotaGB) == Int(gb)
                                HiveButton {
                                    Task { await engine.applyStorageRole(engine.mobileRole, quotaGB: gb) }
                                } label: {
                                    Text("\(Int(gb)) GB")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(selected ? palette.onAccentPrimary : palette.inkPrimary)
                                        .padding(.horizontal, 14)
                                        .padding(.vertical, 8)
                                        .background(selected ? palette.accentPrimary : palette.surfaceWell)
                                        .clipShape(Capsule())
                                }
                            }
                        }

                        Toggle("Sync Only While Charging Overnight", isOn: $overnightEnabled)
                            .onChange(of: overnightEnabled) { _, on in
                                if on {
                                    S3HiveApp.scheduleOvernightChargingMaintenance()
                                }
                            }
                    }
                } else {
                    // Tech: Shamir Shares + Secondary Lab Sheet
                    HiveCard {
                        Text("Threshold Key Recovery (Shamir 2-of-3)")
                            .font(.headline.weight(.bold))
                            .foregroundStyle(palette.inkPrimary)
                        Button {
                            Task { await engine.generateShamir2of3Shares() }
                        } label: {
                            Label("Split Into 2-of-3 Shamir Shares", systemImage: "key.2.on.ring.fill")
                        }
                        .buttonStyle(.bordered)
                        ForEach(engine.shamirShares) { share in
                            Text("Share #\(share.index) · \(share.holder_label): \(String(share.data_hex.prefix(24)))...")
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(palette.inkSecondary)
                        }
                    }

                    HiveCard {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Availability & Durability Lab")
                                    .font(.subheadline.weight(.bold))
                                    .foregroundStyle(palette.inkPrimary)
                                Text(String(format: "%.3f%% read availability · %@", simResult.read_availability_percent, simResult.profile_label))
                                    .font(.system(size: 11, design: .monospaced))
                                    .foregroundStyle(palette.inkSecondary)
                            }
                            Spacer()
                            Button("Open Lab") {
                                showDurabilitySheet = true
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                }
            }
            .padding(.horizontal, gutter)
            .padding(.top, 6)
            .padding(.bottom, 28)
        }
        .background(palette.canvas.ignoresSafeArea())
        .sheet(isPresented: $showQRScanner) {
            QRScannerSheet(
                title: tech ? "Link to Mac / iPad / Android" : "Scan Device Pairing QR",
                subtitle: "Links this iPhone with your other devices' Private files"
            ) { scanned in
                Task { await engine.handleScannedOrDeepLink(scanned) }
            }
        }
        .sheet(isPresented: $showDurabilitySheet) {
            durabilityLabSheet(palette: palette)
        }
    }

    private func durabilityLabSheet(palette: HivePalette) -> some View {
        NavigationStack {
            Form {
                Section("Interactive Availability Simulator") {
                    Toggle("Heterogeneous Home Fleet", isOn: $useHomeFleetMix)
                    if !useHomeFleetMix {
                        VStack(alignment: .leading) {
                            HStack { Text("Peers (n)"); Spacer(); Text("\(Int(simPeers))").bold() }
                            Slider(value: $simPeers, in: 2...16, step: 1)
                        }
                    }
                    VStack(alignment: .leading) {
                        let maxK = Double(max(2, (useHomeFleetMix ? 6 : Int(simPeers)) - 1))
                        HStack { Text("Data shards (k)"); Spacer(); Text("\(Int(simK))").bold() }
                        Slider(value: $simK, in: 1...maxK, step: 1)
                    }
                    if !useHomeFleetMix {
                        VStack(alignment: .leading) {
                            HStack { Text("Peer online %"); Spacer(); Text("\(Int(simAvailPct))%").bold() }
                            Slider(value: $simAvailPct, in: 35...99, step: 1)
                        }
                    }
                    LabeledContent("Read Availability", value: String(format: "%.4f%%", simResult.read_availability_percent))
                    LabeledContent("Profile", value: simResult.lrc_profile_label ?? simResult.profile_label)
                }

                Section("Constrained Cortex & 224-Node Benchmark") {
                    Button {
                        Task {
                            isRunningLab = true
                            await engine.runDeterministic224NodeLab(seed: 42)
                            isRunningLab = false
                        }
                    } label: {
                        HStack {
                            Text("Run Seed #42 Comparison")
                            if isRunningLab { Spacer(); ProgressView() }
                        }
                    }
                    if let lab = engine.labReport {
                        ForEach(lab.results) { row in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(row.label).font(.caption.weight(.semibold))
                                Text(String(format: "Avail %.3f%% · Repair %.0f GB · Amp %.2fx", row.read_availability_percent, row.repair_bandwidth_gb, row.storage_amplification))
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
            .navigationTitle("Durability Lab")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { showDurabilitySheet = false }
                }
            }
        }
    }
}
