import SwiftUI

struct OnboardingView: View {
    @EnvironmentObject private var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @State private var showQRScanner = false

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)

        VStack(spacing: 0) {
            Spacer(minLength: 20)

            VStack(spacing: 16) {
                HiveHexEmblem(size: 86)

                Text("Your private cloud,\npowered by your own devices.")
                    .font(.title2.weight(.bold))
                    .foregroundStyle(palette.inkPrimary)
                    .multilineTextAlignment(.center)

                Text("Back up photos, share folders with friends, and keep private files locked strictly to your own devices.")
                    .font(.subheadline)
                    .foregroundStyle(palette.inkSecondary)
                    .multilineTextAlignment(.center)

                HiveGroupedContainer {
                    let features: [(String, Color, Color, String, String)] = [
                        (
                            "lock.shield.fill",
                            palette.laneLockbox,
                            palette.laneLockboxTint,
                            "Zero-Knowledge Private Vault",
                            "Encrypted on your iPhone before anything leaves."
                        ),
                        (
                            "wifi",
                            palette.laneShared,
                            palette.laneSharedTint,
                            "Home Wi-Fi & 5G P2P Sync",
                            "Pool your Macs, NAS, and phones with zero monthly cloud rent."
                        ),
                        (
                            "qrcode.viewfinder",
                            palette.statusOnline,
                            palette.statusOnlineTint,
                            "No Accounts Required",
                            "Join a family Circle or pair your Mac with one QR scan."
                        ),
                    ]
                    ForEach(Array(features.enumerated()), id: \.offset) { idx, item in
                        HStack(alignment: .center, spacing: 12) {
                            ZStack {
                                RoundedRectangle(cornerRadius: 9, style: .continuous)
                                    .fill(item.2)
                                    .frame(width: 36, height: 36)
                                Image(systemName: item.0)
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(item.1)
                            }
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.3)
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(palette.inkPrimary)
                                Text(item.4)
                                    .font(.caption)
                                    .foregroundStyle(palette.inkSecondary)
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                        if idx < features.count - 1 {
                            Divider()
                                .padding(.leading, 62)
                        }
                    }
                }
                .padding(.top, 4)
            }

            Spacer(minLength: 24)

            VStack(spacing: 10) {
                HiveButton {
                    showQRScanner = true
                } label: {
                    Label("Scan a QR Code", systemImage: "qrcode.viewfinder")
                        .font(.subheadline.weight(.bold))
                        .foregroundStyle(palette.onAccentPrimary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 15)
                        .background(palette.accentPrimary)
                        .clipShape(Capsule())
                }

                HiveButton {
                    engine.completeOnboarding(startInPrivate: true)
                } label: {
                    Label("Start My Own Private Backup", systemImage: "lock.fill")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 15)
                        .background(palette.surface)
                        .clipShape(Capsule())
                        .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                }
            }
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.canvas.ignoresSafeArea())
        .sheet(isPresented: $showQRScanner) {
            QRScannerSheet(
                title: "Scan Circle or Pairing QR",
                subtitle: "Automatically joins a friend's Circle or links your Mac / PC"
            ) { scanned in
                Task { await engine.handleScannedOrDeepLink(scanned) }
            }
        }
    }
}
