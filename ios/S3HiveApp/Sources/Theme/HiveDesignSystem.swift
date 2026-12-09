import SwiftUI
import UIKit

enum UiMode: String, CaseIterable, Identifiable {
    case everyday
    case tech

    var id: String { rawValue }
}

struct HivePalette {
    let canvas: Color
    let surface: Color
    let surfaceWell: Color
    let rimSubtle: Color
    let inkPrimary: Color
    let inkSecondary: Color
    let accentPrimary: Color
    let onAccentPrimary: Color
    let accentVolt: Color
    let statusOnline: Color
    let statusOnlineTint: Color
    let statusCharging: Color
    let statusChargingTint: Color
    let statusOffline: Color
    let statusOfflineTint: Color
    let laneShared: Color
    let laneSharedTint: Color
    let laneLockbox: Color
    let laneLockboxTint: Color
    let laneLocal: Color
    let laneLocalTint: Color

    static let warmPaperLight = HivePalette(
        canvas: Color(hex: 0xF4F4EE),
        surface: Color(hex: 0xFCFCF9),
        surfaceWell: Color(hex: 0xEAEAE2),
        rimSubtle: Color(hex: 0x171A14).opacity(0.08),
        inkPrimary: Color(hex: 0x171A14),
        inkSecondary: Color(hex: 0x52594B),
        accentPrimary: Color(hex: 0x1E231A),
        onAccentPrimary: Color(hex: 0xD2FF00),
        accentVolt: Color(hex: 0xD2FF00),
        statusOnline: Color(hex: 0x1E7F43),
        statusOnlineTint: Color(hex: 0xE4F4EA),
        statusCharging: Color(hex: 0xA65300),
        statusChargingTint: Color(hex: 0xFBF0E2),
        statusOffline: Color(hex: 0xC62828),
        statusOfflineTint: Color(hex: 0xFBE9E7),
        laneShared: Color(hex: 0x0E6BA8),
        laneSharedTint: Color(hex: 0xE5F2FA),
        laneLockbox: Color(hex: 0x623CEA),
        laneLockboxTint: Color(hex: 0xEFEAFE),
        laneLocal: Color(hex: 0x52594B),
        laneLocalTint: Color(hex: 0xE6E6DD)
    )

    static let obsidianDark = HivePalette(
        canvas: Color(hex: 0x0D0F0B),
        surface: Color(hex: 0x141811),
        surfaceWell: Color(hex: 0x1E231A),
        rimSubtle: Color(hex: 0xF4F4EE).opacity(0.13),
        inkPrimary: Color(hex: 0xF4F4EE),
        inkSecondary: Color(hex: 0xA6AE9D),
        accentPrimary: Color(hex: 0xD2FF00),
        onAccentPrimary: Color(hex: 0x0D0F0B),
        accentVolt: Color(hex: 0xD2FF00),
        statusOnline: Color(hex: 0x34D399),
        statusOnlineTint: Color(hex: 0x34D399).opacity(0.16),
        statusCharging: Color(hex: 0xFBBF24),
        statusChargingTint: Color(hex: 0xFBBF24).opacity(0.16),
        statusOffline: Color(hex: 0xFB7185),
        statusOfflineTint: Color(hex: 0xFB7185).opacity(0.16),
        laneShared: Color(hex: 0x38BDF8),
        laneSharedTint: Color(hex: 0x38BDF8).opacity(0.16),
        laneLockbox: Color(hex: 0xC084FC),
        laneLockboxTint: Color(hex: 0xC084FC).opacity(0.16),
        laneLocal: Color(hex: 0xA6AE9D),
        laneLocalTint: Color(hex: 0xA6AE9D).opacity(0.16)
    )

    static func forScheme(_ scheme: ColorScheme) -> HivePalette {
        scheme == .dark ? .obsidianDark : .warmPaperLight
    }
}

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }
}

struct HivePressButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let opacity = if !isEnabled {
            0.5
        } else if configuration.isPressed {
            0.7
        } else {
            1.0
        }
        return configuration.label.opacity(opacity)
    }
}

struct HiveButton<Label: View>: View {
    private let action: () -> Void
    private let label: Label

    init(action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.action = action
        self.label = label()
    }

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            label
        }
        .buttonStyle(HivePressButtonStyle())
    }
}

struct HiveHexEmblem: View {
    let size: CGFloat
    @Environment(\.colorScheme) private var colorScheme

    private func hexPoints(center: CGPoint, radius: CGFloat) -> Path {
        Path { path in
            for i in 0..<6 {
                let angle = (Double.pi / 3.0) * Double(i) - Double.pi / 2.0
                let pt = CGPoint(
                    x: center.x + radius * CGFloat(cos(angle)),
                    y: center.y + radius * CGFloat(sin(angle))
                )
                if i == 0 { path.move(to: pt) } else { path.addLine(to: pt) }
            }
            path.closeSubpath()
        }
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        Canvas { context, canvasSize in
            let center = CGPoint(x: canvasSize.width / 2, y: canvasSize.height / 2)
            let outer = min(canvasSize.width, canvasSize.height) * 0.42
            let inner = outer * 0.48

            context.stroke(
                hexPoints(center: center, radius: outer),
                with: .color(palette.inkPrimary),
                style: StrokeStyle(lineWidth: 2.4, lineCap: .round, lineJoin: .round)
            )
            context.fill(
                hexPoints(center: center, radius: inner),
                with: .color(palette.accentVolt)
            )
            let ringRect = CGRect(
                x: center.x - outer * 1.15,
                y: center.y - outer * 1.15,
                width: outer * 2.30,
                height: outer * 2.30
            )
            context.stroke(
                Path(ellipseIn: ringRect),
                with: .color(palette.inkSecondary.opacity(0.26)),
                lineWidth: 1.0
            )
        }
        .frame(width: size, height: size)
    }
}

struct HiveCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @EnvironmentObject private var engine: HiveEngine
    let content: Content

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        VStack(alignment: .leading, spacing: 10) {
            content
        }
        .padding(tech ? 14 : 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.surface)
        .clipShape(RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous)
                .stroke(palette.rimSubtle, lineWidth: 1)
        )
    }
}

struct ModeSegmentedToggle: View {
    @Binding var mode: UiMode
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        HStack(spacing: 4) {
            ForEach(UiMode.allCases) { item in
                let selected = mode == item
                HiveButton {
                    withAnimation(.easeInOut(duration: 0.24)) {
                        mode = item
                    }
                } label: {
                    Text(item == .everyday ? "Everyday" : "Tech / Pro")
                        .font(.subheadline.weight(selected ? .bold : .medium))
                        .foregroundStyle(selected ? palette.onAccentPrimary : palette.inkSecondary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 9)
                        .background(selected ? palette.accentPrimary : Color.clear)
                        .clipShape(Capsule())
                }
            }
        }
        .padding(4)
        .background(palette.surfaceWell)
        .clipShape(Capsule())
        .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
    }
}

struct LivenessPill: View {
    let online: Bool
    var labelOverride: String? = nil
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let fg = online ? palette.statusOnline : palette.statusOffline
        let bg = online ? palette.statusOnlineTint : palette.statusOfflineTint
        HStack(spacing: 5) {
            Circle()
                .fill(fg)
                .frame(width: 6, height: 6)
            Text(labelOverride ?? (online ? "Online" : "Offline"))
                .font(.caption2.weight(.semibold))
                .foregroundStyle(fg)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(bg)
        .clipShape(Capsule())
    }
}

struct PrivacyLaneBadge: View {
    let scope: String
    let techMode: Bool
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let spec: (String, Color, Color) = {
            switch scope {
            case "private_vault":
                return (techMode ? "Lockbox" : "Private", palette.laneLockbox, palette.laneLockboxTint)
            case "local_only":
                return (techMode ? "Local" : "Phone Only", palette.laneLocal, palette.laneLocalTint)
            default:
                return (techMode ? "Common" : "Shared", palette.laneShared, palette.laneSharedTint)
            }
        }()
        Text(spec.0)
            .font(.caption2.weight(.semibold))
            .foregroundStyle(spec.1)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(spec.2)
            .clipShape(Capsule())
    }
}

struct FileMonogramTile: View {
    let fileName: String
    let contentType: String
    var size: CGFloat = 42
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let ext = (fileName as NSString).pathExtension.lowercased()
        let spec: (String, Color, Color) = {
            if contentType.lowercased().hasPrefix("image/") || ["jpg", "jpeg", "png", "webp", "gif", "heic", "heif"].contains(ext) {
                return ("IMG", palette.laneLockbox, palette.laneLockboxTint)
            }
            if contentType.lowercased().hasPrefix("video/") || ["mp4", "mov", "mkv", "webm"].contains(ext) {
                return ("VID", palette.statusCharging, palette.statusChargingTint)
            }
            if contentType.lowercased().hasPrefix("audio/") || ["mp3", "wav", "flac", "m4a"].contains(ext) {
                return ("AUD", palette.statusOnline, palette.statusOnlineTint)
            }
            if ext == "pdf" {
                return ("PDF", palette.statusOffline, palette.statusOfflineTint)
            }
            if ["zip", "tar", "gz", "7z", "rar"].contains(ext) {
                return ("ZIP", palette.statusCharging, palette.statusChargingTint)
            }
            if ["txt", "md", "csv", "json", "doc", "docx"].contains(ext) {
                return ("DOC", palette.laneShared, palette.laneSharedTint)
            }
            return ("FILE", palette.inkSecondary, palette.surfaceWell)
        }()

        ZStack {
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(spec.2)
                .frame(width: size, height: size)
            Text(spec.0)
                .font(.system(size: 11, weight: .bold, design: .monospaced))
                .foregroundStyle(spec.1)
        }
    }
}

struct HiveEmptyState: View {
    let title: String
    let subtitle: String
    var ctaLabel: String? = nil
    var onCta: (() -> Void)? = nil
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        HiveCard {
            VStack(spacing: 10) {
                HiveHexEmblem(size: 56)
                Text(title)
                    .font(.headline.weight(.bold))
                    .foregroundStyle(palette.inkPrimary)
                    .multilineTextAlignment(.center)
                Text(subtitle)
                    .font(.footnote)
                    .foregroundStyle(palette.inkSecondary)
                    .multilineTextAlignment(.center)
                if let ctaLabel, let onCta {
                    HiveButton(action: onCta) {
                        Text(ctaLabel)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.onAccentPrimary)
                            .padding(.horizontal, 18)
                            .padding(.vertical, 10)
                            .background(palette.accentPrimary)
                            .clipShape(Capsule())
                    }
                    .padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 14)
        }
    }
}

struct HiveTopBar: View {
    @EnvironmentObject private var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    let onOpenHiveSwitcher: () -> Void
    let onOpenStatusSheet: () -> Void

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let activeGroup = engine.groups.first { $0.id == engine.selectedGroupID } ?? engine.groups.first
        let hiveLabel = activeGroup?.name ?? humanizeSpaceName(engine.selectedBucket)
        let fallbackCount = engine.isBooted ? max(1, engine.nodes.count) : 0
        let onlineCount = activeGroup?.online_devices ?? fallbackCount
        let totalCount = activeGroup?.total_devices ?? fallbackCount

        HStack(spacing: 10) {
            HiveButton(action: onOpenHiveSwitcher) {
                HStack(spacing: 7) {
                    Circle()
                        .fill(onlineCount > 0 ? palette.statusOnline : palette.statusOffline)
                        .frame(width: 8, height: 8)
                    Text(hiveLabel)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                        .lineLimit(1)
                    Image(systemName: "chevron.down")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(palette.inkSecondary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(palette.surface)
                .clipShape(Capsule())
                .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
            }

            Spacer()

            HiveButton(action: onOpenStatusSheet) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(tech ? palette.accentVolt : (onlineCount > 0 ? palette.statusOnline : palette.statusOffline))
                        .frame(width: 7, height: 7)
                    Text(tech
                         ? "TECH · \(engine.localShardsHosted) SHARDS"
                         : (totalCount > 1 ? "\(onlineCount)/\(totalCount) Online" : (engine.isP2POnline ? "Ready" : "Local")))
                        .font(tech ? .system(size: 11, weight: .semibold, design: .monospaced) : .caption.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                        .lineLimit(1)
                    Image(systemName: "slider.horizontal.3")
                        .font(.caption2)
                        .foregroundStyle(palette.inkSecondary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(tech ? palette.surfaceWell : palette.surface)
                .clipShape(Capsule())
                .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
            }
        }
        .padding(.horizontal, tech ? 16 : 20)
        .padding(.vertical, 8)
        .background(palette.canvas)
    }
}

struct HiveSwitcherSheet: View {
    @EnvironmentObject private var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let onOpenCirclesTab: () -> Void

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if engine.groups.isEmpty {
                        Text(tech
                             ? "No Hives joined yet. Join via QR or create one on the Hives tab."
                             : "You haven't joined any shared circles yet. Your files are safe in your Personal Drive.")
                            .font(.footnote)
                            .foregroundStyle(palette.inkSecondary)
                    } else {
                        ForEach(engine.groups) { grp in
                            let selected = grp.id == (engine.selectedGroupID ?? engine.groups.first?.id)
                            HiveButton {
                                engine.selectGroup(grp.id)
                                dismiss()
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(grp.name)
                                            .font(.subheadline.weight(.semibold))
                                            .foregroundStyle(palette.inkPrimary)
                                        Text("\(grp.online_devices ?? 1)/\(grp.total_devices ?? 1) online")
                                            .font(.caption)
                                            .foregroundStyle(palette.inkSecondary)
                                    }
                                    Spacer()
                                    if selected {
                                        Image(systemName: "checkmark.circle.fill")
                                            .foregroundStyle(palette.statusOnline)
                                    }
                                }
                                .padding(14)
                                .background(selected ? palette.surfaceWell : palette.surface)
                                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                                        .stroke(selected ? palette.accentPrimary : palette.rimSubtle, lineWidth: 1)
                                )
                            }
                        }
                    }

                    HiveButton {
                        dismiss()
                        onOpenCirclesTab()
                    } label: {
                        Label(tech ? "Join or Create Hive" : "Join or Create a Circle", systemImage: "plus.circle")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                            .background(palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }
                }
                .padding(20)
            }
            .background(palette.canvas)
            .navigationTitle(tech ? "Switch Active Hive" : "Choose Circle")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .presentationDetents([.medium])
    }
}

struct QuickStatusAndModeSheet: View {
    @EnvironmentObject private var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let activeGroup = engine.groups.first { $0.id == engine.selectedGroupID } ?? engine.groups.first
        let fallbackCount = engine.isBooted ? max(1, engine.nodes.count) : 0
        let onlineCount = activeGroup?.online_devices ?? fallbackCount
        let totalCount = activeGroup?.total_devices ?? fallbackCount

        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(tech ? "Swarm Status & Mode" : "Backup Status")
                            .font(.headline.weight(.bold))
                            .foregroundStyle(palette.inkPrimary)
                        Text(tech
                             ? "\(engine.localShardsHosted) local shards · \(engine.isCharging ? "Charging" : "Battery \(engine.batteryPercent)%")"
                             : (onlineCount > 0 ? "\(onlineCount) of \(totalCount) device\(totalCount == 1 ? "" : "s") ready to sync" : "Waiting for your other devices"))
                            .font(.footnote)
                            .foregroundStyle(palette.inkSecondary)
                    }
                    Spacer()
                    LivenessPill(online: onlineCount > 0 || engine.isP2POnline)
                }

                HiveButton {
                    Task { await engine.syncAllGroupsNow() }
                    dismiss()
                } label: {
                    Label(engine.isSyncing ? "Syncing Now..." : "Sync Now", systemImage: "arrow.triangle.2.circlepath")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.onAccentPrimary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 13)
                        .background(palette.accentPrimary)
                        .clipShape(Capsule())
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text("App Mode")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                    Text(tech
                         ? "Tech Mode shows RS parity math, storage breakdown bars, WORM snapshots, PoR audits, and Node telemetry."
                         : "Everyday Mode keeps backups calm and jargon-free. Switch to Tech / Pro anytime for swarm controls.")
                        .font(.footnote)
                        .foregroundStyle(palette.inkSecondary)
                    ModeSegmentedToggle(mode: $engine.uiMode)
                }

                Spacer(minLength: 0)
            }
            .padding(20)
            .background(palette.canvas)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .presentationDetents([.medium])
    }
}
