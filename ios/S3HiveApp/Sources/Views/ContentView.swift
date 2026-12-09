import SwiftUI

struct ContentView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @State private var selectedTab: Int = 0
    @State private var showHiveSwitcher = false
    @State private var showStatusSheet = false

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech

        Group {
            if !engine.onboardingComplete && engine.groups.isEmpty && engine.files.isEmpty {
                OnboardingView()
            } else {
                VStack(spacing: 0) {
                    HiveTopBar(
                        onOpenHiveSwitcher: { showHiveSwitcher = true },
                        onOpenStatusSheet: { showStatusSheet = true }
                    )

                    if let err = engine.errorBanner, !err.isEmpty {
                        HStack(spacing: 8) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(palette.statusOffline)
                            Text(err)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(palette.statusOffline)
                                .lineLimit(2)
                            Spacer()
                            Button {
                                withAnimation(.easeOut(duration: 0.2)) {
                                    engine.errorBanner = nil
                                }
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.caption2.weight(.bold))
                                    .foregroundStyle(palette.inkSecondary)
                                    .frame(width: 28, height: 28)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Dismiss error")
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 7)
                        .background(palette.statusOfflineTint)
                        .transition(.move(edge: .top).combined(with: .opacity))
                    } else if !engine.statusBanner.isEmpty && engine.statusBanner != "Embedded Pure-Rust S3-Hive Engine Active" {
                        HStack(spacing: 8) {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(palette.statusOnline)
                            Text(engine.statusBanner)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(palette.inkPrimary)
                                .lineLimit(2)
                            Spacer()
                            Button {
                                withAnimation(.easeOut(duration: 0.2)) {
                                    engine.statusBanner = ""
                                }
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.caption2.weight(.bold))
                                    .foregroundStyle(palette.inkSecondary)
                                    .frame(width: 28, height: 28)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Dismiss notification")
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .background(palette.surfaceWell)
                        .transition(.move(edge: .top).combined(with: .opacity))
                        .task(id: engine.statusBanner) {
                            let current = engine.statusBanner
                            try? await Task.sleep(nanoseconds: 3_600_000_000)
                            if engine.statusBanner == current {
                                withAnimation(.easeOut(duration: 0.25)) {
                                    engine.statusBanner = ""
                                }
                            }
                        }
                    }

                    TabView(selection: $selectedTab) {
                        DriveView()
                            .tag(0)
                            .tabItem {
                                Label("Files", systemImage: "folder.fill")
                            }

                        SharingView()
                            .tag(1)
                            .tabItem {
                                Label(tech ? "Hives" : "Circles", systemImage: "person.2.fill")
                            }

                        LabSafetyView()
                            .tag(2)
                            .tabItem {
                                Label(tech ? "Safety" : "Settings", systemImage: tech ? "shield.lefthalf.filled" : "gearshape.fill")
                            }

                        if tech {
                            MobilePeerView()
                                .tag(3)
                                .tabItem {
                                    Label("Node", systemImage: "bolt.batteryblock.fill")
                                }
                        }
                    }
                    .tint(palette.accentPrimary)
                }
                .background(palette.canvas.ignoresSafeArea())
                .onChange(of: engine.uiMode) { _, newMode in
                    if newMode == .everyday && selectedTab > 2 {
                        selectedTab = 2
                    }
                }
                .sheet(isPresented: $showHiveSwitcher) {
                    HiveSwitcherSheet {
                        selectedTab = 1
                    }
                }
                .sheet(isPresented: $showStatusSheet) {
                    QuickStatusAndModeSheet()
                }
            }
        }
    }
}
