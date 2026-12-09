import SwiftUI
import UIKit

struct MobilePeerView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @State private var overnightEnabled = true
    @State private var selectedRole: MobilePeerRole = .mobile
    @State private var quotaGB: Double = 16.0
    @State private var copiedEndpoint = false

    private var quotaFraction: Double {
        let cap = max(quotaGB * 1024.0 * 1024.0 * 1024.0, 1.0)
        return min(1.0, Double(engine.localBytesHosted) / cap)
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)

        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Local Node Telemetry")
                        .font(.title2.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)
                    Text("Battery-aware opportunistic storage & NAT-traversing iroh QUIC node")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)
                }

                HiveCard {
                    HStack(spacing: 12) {
                        Image(systemName: engine.isCharging ? "battery.100.bolt" : "iphone")
                            .font(.title2.weight(.semibold))
                            .foregroundStyle(engine.isCharging ? palette.statusOnline : palette.laneShared)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(engine.mobileRole.label)
                                .font(.subheadline.weight(.bold))
                                .foregroundStyle(palette.inkPrimary)
                            Text("\(engine.isCharging ? "Charging" : "Battery") \(engine.batteryPercent)% · \(engine.localShardsHosted) shards · \(formatByteSize(engine.localBytesHosted))")
                                .font(.caption2.monospaced())
                                .foregroundStyle(palette.inkSecondary)
                        }
                        Spacer()
                        LivenessPill(online: engine.isP2POnline)
                    }

                    ProgressView(value: quotaFraction)
                        .tint(palette.accentPrimary)

                    HStack {
                        Text("Node ID: \(engine.localNodeID)")
                        Spacer()
                        Text("Deferred repairs: \(engine.lazyRepairsDeferred)")
                    }
                    .font(.caption2.monospaced())
                    .foregroundStyle(palette.inkSecondary)
                }

                HiveCard {
                    Text("Participation Policy")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)

                    Picker("Role", selection: $selectedRole) {
                        ForEach(MobilePeerRole.allCases) { role in
                            Text(role.label).tag(role)
                        }
                    }
                    .pickerStyle(.menu)

                    Text(selectedRole.subtitle)
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)

                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text("iPhone Storage Cap")
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(palette.inkPrimary)
                            Spacer()
                            Text("\(Int(quotaGB)) GB")
                                .font(.system(size: 13, weight: .bold, design: .monospaced))
                                .foregroundStyle(palette.inkPrimary)
                        }
                        Slider(value: $quotaGB, in: 2...64, step: 2)
                    }

                    Toggle("Overnight Charging Sync", isOn: $overnightEnabled)
                        .onChange(of: overnightEnabled) { _, on in
                            if on {
                                S3HiveApp.scheduleOvernightChargingMaintenance()
                            }
                        }

                    HiveButton {
                        Task { await engine.applyStorageRole(selectedRole, quotaGB: quotaGB) }
                    } label: {
                        Text("Save Mobile Peer Policy")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.onAccentPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                            .background(palette.accentPrimary)
                            .clipShape(Capsule())
                    }
                }

                HiveCard {
                    Text("Global P2P Identity (iroh QUIC)")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(palette.inkPrimary)

                    if let ep = engine.irohNodeID, !ep.isEmpty {
                        Text(ep)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(palette.surfaceWell)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

                        HiveButton {
                            UIPasteboard.general.string = ep
                            HiveHaptics.success()
                            copiedEndpoint = true
                            Task {
                                try? await Task.sleep(nanoseconds: 1_800_000_000)
                                copiedEndpoint = false
                            }
                        } label: {
                            Label(copiedEndpoint ? "Copied EndpointId" : "Copy EndpointId", systemImage: copiedEndpoint ? "checkmark" : "doc.on.doc")
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(copiedEndpoint ? palette.statusOnline : palette.inkPrimary)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 10)
                                .background(palette.surfaceWell)
                                .clipShape(Capsule())
                        }
                    } else {
                        Text("Starting iroh QUIC endpoint...")
                            .font(.caption)
                            .foregroundStyle(palette.inkSecondary)
                    }

                    Button {
                        Task { await engine.runMaintenanceAndPoR() }
                    } label: {
                        Label("Run PoR Audit & Rebalance Now", systemImage: "checkmark.shield")
                    }
                    .buttonStyle(.bordered)
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 6)
            .padding(.bottom, 28)
        }
        .background(palette.canvas.ignoresSafeArea())
        .onAppear {
            selectedRole = engine.mobileRole
            quotaGB = engine.storageQuotaGB
        }
    }
}
