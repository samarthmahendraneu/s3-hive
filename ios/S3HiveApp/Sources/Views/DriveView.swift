import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

private enum DriveSortOrder: String, CaseIterable, Identifiable {
    case nameAsc = "Name (A–Z)"
    case sizeDesc = "Largest First"
    case kind = "File Type"

    var id: String { rawValue }
}

private func isImageFile(name: String, contentType: String) -> Bool {
    let ct = contentType.lowercased()
    let ext = (name as NSString).pathExtension.lowercased()
    return ct.hasPrefix("image/") || ["jpg", "jpeg", "png", "webp", "gif", "heic", "heif"].contains(ext)
}

private func isPDFFile(name: String, contentType: String) -> Bool {
    contentType.lowercased() == "application/pdf"
        || (name as NSString).pathExtension.lowercased() == "pdf"
}

private func isMediaFile(name: String, contentType: String) -> Bool {
    let ct = contentType.lowercased()
    let ext = (name as NSString).pathExtension.lowercased()
    return ct.hasPrefix("video/")
        || ct.hasPrefix("audio/")
        || ["mp4", "mov", "m4v", "mp3", "m4a", "wav", "aac"].contains(ext)
}

private struct FileThumbnailTile: View {
    @EnvironmentObject var engine: HiveEngine
    let bucket: String
    let file: HiveFileItem
    var size: CGFloat = 42
    var cornerRadius: CGFloat = 10

    @State private var thumbnail: UIImage?
    @State private var didAttemptLoad = false

    private var cacheKey: String { "\(bucket)/\(file.key)#\(file.size)" }

    var body: some View {
        Group {
            if let img = thumbnail {
                Image(uiImage: img)
                    .resizable()
                    .scaledToFill()
                    .frame(width: size, height: size)
                    .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            } else {
                FileMonogramTile(fileName: file.name, contentType: file.content_type, size: size)
            }
        }
        .task(id: cacheKey) {
            guard !didAttemptLoad,
                  isImageFile(name: file.name, contentType: file.content_type),
                  file.size > 0,
                  file.size <= 6 * 1024 * 1024
            else { return }
            if let cached = HiveThumbnailCache.shared.image(for: cacheKey) {
                thumbnail = cached
                didAttemptLoad = true
                return
            }
            didAttemptLoad = true
            if let bytes = await engine.downloadFile(key: file.key),
               let downsampled = HiveThumbnailCache.downsample(data: bytes, maxDimension: max(size * 3, 180)) {
                HiveThumbnailCache.shared.store(downsampled, for: cacheKey)
                thumbnail = downsampled
            }
        }
    }
}

struct DriveView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme
    @Namespace private var laneNamespace

    @State private var selectedPhotoItems: [PhotosPickerItem] = []
    @State private var showPhotoPicker = false
    @State private var showFileImporter = false
    @State private var showAddSheet = false
    @State private var showNewSpaceSheet = false
    @State private var showNewFolderAlert = false
    @State private var newFolderName = ""
    @State private var newSpaceName = ""
    @State private var newSpaceHiveID = ""
    @State private var newSpaceLane: StorageLane = .common

    @State private var searchQuery: String = ""
    @State private var sortOrder: DriveSortOrder = .nameAsc
    @State private var isSelecting: Bool = false
    @State private var selectedKeys: Set<String> = []
    @State private var showBatchDeleteConfirm = false

    @State private var previewTarget: HiveFileItem?
    @State private var previewData: Data?
    @State private var previewMediaURL: URL?
    @State private var isLoadingPreview = false
    @State private var showPreviewSheet = false

    @State private var shareURLItem: ShareItemURL?
    @State private var deleteConfirmTarget: HiveFileItem?
    @State private var toastMessage: String?

    private var activeHive: HiveGroupItem? {
        engine.groups.first { $0.id == engine.selectedGroupID }
            ?? engine.groups.first { ($0.buckets ?? []).contains(engine.selectedBucket) }
            ?? engine.groups.first
    }

    private var scopedBuckets: [HiveBucket] {
        if let grpBuckets = activeHive?.buckets, !grpBuckets.isEmpty {
            let matching = engine.buckets.filter { grpBuckets.contains($0.name) }
            if !matching.isEmpty { return matching }
        }
        return engine.buckets
    }

    private var bucketUploads: [ActiveUploadItem] {
        engine.activeUploads.filter { $0.bucket == engine.selectedBucket }
    }

    private var settledFiles: [HiveFileItem] {
        let uploadingKeys = Set(bucketUploads.map(\.key))
        return engine.files.filter { file in
            !uploadingKeys.contains(file.key)
                && file.name != ".keep"
                && file.name != ".s3hive-folder"
        }
    }

    private var filteredFolders: [HiveFolderItem] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let base = q.isEmpty
            ? engine.folders
            : engine.folders.filter { $0.name.lowercased().contains(q) }
        return base.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    private var filteredFiles: [HiveFileItem] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let base = q.isEmpty
            ? settledFiles
            : settledFiles.filter { $0.name.lowercased().contains(q) }
        switch sortOrder {
        case .nameAsc:
            return base.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        case .sizeDesc:
            return base.sorted { $0.size > $1.size }
        case .kind:
            return base.sorted {
                let extA = ($0.name as NSString).pathExtension.lowercased()
                let extB = ($1.name as NSString).pathExtension.lowercased()
                if extA == extB {
                    return $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
                }
                return extA < extB
            }
        }
    }

    private var totalFilteredBytes: UInt64 {
        filteredFiles.reduce(0) { $0 &+ $1.size }
    }

    private var breadcrumbSegments: [(label: String, prefix: String)] {
        let rootLabel = engine.uiMode == .tech
            ? engine.selectedBucket
            : humanizeSpaceName(engine.selectedBucket)
        var crumbs: [(String, String)] = [(rootLabel, "")]
        let parts = engine.currentPrefix.split(separator: "/").map(String.init)
        var running = ""
        for part in parts {
            running += "\(part)/"
            crumbs.append((part, running))
        }
        return crumbs
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let gutter: CGFloat = tech ? 16 : 20

        ZStack(alignment: .bottom) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    heroStatusCard(palette: palette, tech: tech)

                    if scopedBuckets.count > 1 || tech {
                        spaceChipsRow(palette: palette, tech: tech)
                    }

                    privacyLaneControl(palette: palette, tech: tech)

                    searchAndToolbarRow(palette: palette, tech: tech)

                    if !engine.currentPrefix.isEmpty {
                        breadcrumbTrailRow(palette: palette)
                    }

                    ForEach(bucketUploads) { item in
                        optimisticUploadCard(item, palette: palette)
                    }

                    if !filteredFolders.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            HiveSectionHeader(title: "Folders", detail: "\(filteredFolders.count)")
                            HiveGroupedContainer {
                                ForEach(Array(filteredFolders.enumerated()), id: \.element.id) { idx, folder in
                                    folderRow(folder, palette: palette, tech: tech)
                                    if idx < filteredFolders.count - 1 {
                                        Divider().padding(.leading, 64)
                                    }
                                }
                            }
                        }
                    }

                    if filteredFiles.isEmpty && bucketUploads.isEmpty && filteredFolders.isEmpty {
                        if !searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            HiveEmptyState(
                                title: "No matches for \"\(searchQuery)\"",
                                subtitle: "Try a different filename or clear your search filter.",
                                ctaLabel: "Clear Search",
                                onCta: { searchQuery = "" }
                            )
                        } else {
                            HiveEmptyState(
                                title: {
                                    switch engine.activeLane {
                                    case .privateVault: return "Your private vault is empty"
                                    case .localOnly: return "Nothing stored only on this iPhone"
                                    case .common: return "No shared files yet"
                                    }
                                }(),
                                subtitle: {
                                    switch engine.activeLane {
                                    case .privateVault: return "Photos or files you add here are locked strictly to your own linked devices."
                                    case .localOnly: return "Files added here stay offline on this iPhone without syncing to any Circle."
                                    case .common: return "Tap + Add below to pick photos, documents, or create folders synced across your devices."
                                    }
                                }(),
                                ctaLabel: "Add Photos or Files",
                                onCta: { showAddSheet = true }
                            )
                        }
                    } else if !filteredFiles.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            HiveSectionHeader(
                                title: "Files",
                                detail: "\(filteredFiles.count) · \(formatByteSize(totalFilteredBytes))"
                            )
                            if engine.isGridView {
                                LazyVGrid(
                                    columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 3),
                                    spacing: 10
                                ) {
                                    ForEach(filteredFiles) { file in
                                        fileGridCell(file, palette: palette, tech: tech)
                                    }
                                }
                            } else {
                                HiveGroupedContainer {
                                    ForEach(Array(filteredFiles.enumerated()), id: \.element.id) { idx, file in
                                        fileListRow(file, palette: palette, tech: tech)
                                        if idx < filteredFiles.count - 1 {
                                            Divider().padding(.leading, isSelecting ? 94 : 66)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, gutter)
                .padding(.top, 8)
                .padding(.bottom, 100)
            }
            .refreshable {
                await engine.syncAllGroupsNow()
            }

            // Bottom floating bar: either Batch Selection Bar or + Add pill
            if isSelecting {
                batchSelectionBar(palette: palette)
                    .padding(.horizontal, gutter)
                    .padding(.bottom, 14)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            } else {
                HStack {
                    Spacer()
                    HiveButton {
                        showAddSheet = true
                    } label: {
                        HStack(spacing: 7) {
                            Image(systemName: "plus")
                                .font(.subheadline.weight(.bold))
                            Text("Add")
                                .font(.subheadline.weight(.bold))
                        }
                        .foregroundStyle(palette.onAccentPrimary)
                        .padding(.horizontal, 18)
                        .padding(.vertical, 13)
                        .background(palette.accentPrimary)
                        .clipShape(Capsule())
                        .shadow(color: .black.opacity(0.18), radius: 10, y: 4)
                    }
                    .accessibilityLabel("Add photos, files, or folder")
                }
                .padding(.trailing, gutter)
                .padding(.bottom, 16)
            }

            if let msg = toastMessage {
                Text(msg)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.onAccentPrimary)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .background(palette.accentPrimary)
                    .clipShape(Capsule())
                    .padding(.bottom, 76)
                    .transition(.opacity.combined(with: .move(edge: .bottom)))
            }
        }
        .background(palette.canvas.ignoresSafeArea())
        .photosPicker(
            isPresented: $showPhotoPicker,
            selection: $selectedPhotoItems,
            maxSelectionCount: 15,
            matching: .any(of: [.images, .videos])
        )
        .onChange(of: selectedPhotoItems) { _, items in
            guard !items.isEmpty else { return }
            let picked = items
            selectedPhotoItems = []
            Task {
                let stamp = Int(Date().timeIntervalSince1970)
                for (idx, item) in picked.enumerated() {
                    if let data = try? await item.loadTransferable(type: Data.self) {
                        let isVideo = item.supportedContentTypes.contains { $0.conforms(to: .movie) }
                        let ext = isVideo ? "mov" : "jpg"
                        let mime = isVideo ? "video/quicktime" : "image/jpeg"
                        let name = "media-\(stamp)-\(idx + 1).\(ext)"
                        await engine.uploadFile(name: name, data: data, contentType: mime)
                    }
                }
                HiveHaptics.success()
            }
        }
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            guard case .success(let urls) = result else { return }
            Task {
                for url in urls {
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                    if let data = try? Data(contentsOf: url) {
                        let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
                        await engine.uploadFile(name: url.lastPathComponent, data: data, contentType: mime)
                    }
                }
                HiveHaptics.success()
            }
        }
        .confirmationDialog(
            "Add to \(tech ? engine.selectedBucket : humanizeSpaceName(engine.selectedBucket))",
            isPresented: $showAddSheet,
            titleVisibility: .visible
        ) {
            Button("Upload Photos or Videos") { showPhotoPicker = true }
            Button("Upload Files from iCloud / Files") { showFileImporter = true }
            Button("New Folder") {
                newFolderName = ""
                showNewFolderAlert = true
            }
            if tech {
                Button("Create New Space") {
                    newSpaceName = ""
                    newSpaceHiveID = activeHive?.id ?? engine.groups.first?.id ?? ""
                    newSpaceLane = engine.groups.isEmpty ? .localOnly : .common
                    showNewSpaceSheet = true
                }
            }
            Button("Cancel", role: .cancel) {}
        }
        .alert("New Folder", isPresented: $showNewFolderAlert) {
            TextField("Folder name (e.g. Trips)", text: $newFolderName)
            Button("Cancel", role: .cancel) {}
            Button("Create") {
                let clean = newFolderName
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .replacingOccurrences(of: "/", with: "-")
                guard !clean.isEmpty else { return }
                Task {
                    await engine.uploadFile(
                        name: "\(clean)/.keep",
                        data: Data(),
                        contentType: "application/x-directory"
                    )
                    engine.currentPrefix += "\(clean)/"
                    await engine.refreshBrowse()
                    showTransientToast("Created folder \"\(clean)\"")
                }
            }
        } message: {
            Text("Creates a folder inside \(breadcrumbSegments.last?.label ?? "this space").")
        }
        .confirmationDialog(
            "Delete \"\(deleteConfirmTarget?.name ?? "")\"?",
            isPresented: Binding(
                get: { deleteConfirmTarget != nil },
                set: { if !$0 { deleteConfirmTarget = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button("Delete File", role: .destructive) {
                if let target = deleteConfirmTarget {
                    HiveHaptics.warning()
                    Task { await engine.deleteFile(key: target.key) }
                }
                deleteConfirmTarget = nil
            }
            Button("Cancel", role: .cancel) {
                deleteConfirmTarget = nil
            }
        } message: {
            Text("This removes the file from your synced devices. Any saved 30-day restore point can still recover it.")
        }
        .confirmationDialog(
            "Delete \(selectedKeys.count) selected file\(selectedKeys.count == 1 ? "" : "s")?",
            isPresented: $showBatchDeleteConfirm,
            titleVisibility: .visible
        ) {
            Button("Delete \(selectedKeys.count) File\(selectedKeys.count == 1 ? "" : "s")", role: .destructive) {
                let keysToDelete = Array(selectedKeys)
                HiveHaptics.warning()
                selectedKeys.removeAll()
                isSelecting = false
                Task {
                    for key in keysToDelete {
                        await engine.deleteFile(key: key)
                    }
                    showTransientToast("Deleted \(keysToDelete.count) file\(keysToDelete.count == 1 ? "" : "s")")
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes the selected files from your synced devices. Saved 30-day restore points can still recover them.")
        }
        .sheet(isPresented: $showPreviewSheet, onDismiss: {
            if let tmp = previewMediaURL {
                try? FileManager.default.removeItem(at: tmp)
                previewMediaURL = nil
            }
        }) {
            filePreviewSheet
        }
        .sheet(item: $shareURLItem) { item in
            ActivityShareSheet(items: [item.url])
        }
        .sheet(isPresented: $showNewSpaceSheet) {
            newSpaceSheet
        }
    }

    // MARK: - Top Summary & Space Chips

    @ViewBuilder
    private func heroStatusCard(palette: HivePalette, tech: Bool) -> some View {
        let fallbackCount = engine.isBooted ? max(1, engine.nodes.count) : 0
        let onlineCount = activeHive?.online_devices ?? fallbackCount
        let totalCount = activeHive?.total_devices ?? fallbackCount

        HiveCard {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(
                        !engine.activeUploads.isEmpty || engine.isSyncing
                        ? "Syncing your files..."
                        : (totalCount > 1 && onlineCount > 1
                           ? "Backed up across \(onlineCount) devices"
                           : (settledFiles.isEmpty ? "Ready for your first backup" : "Saved safely on this iPhone"))
                    )
                    .font(.headline.weight(.bold))
                    .foregroundStyle(palette.inkPrimary)

                    Text({
                        switch engine.activeLane {
                        case .common: return "Visible to members in this \(tech ? "Hive" : "Circle")."
                        case .privateVault: return "Encrypted for you only across your linked devices."
                        case .localOnly: return "Kept only on this iPhone and never synced to peers."
                        }
                    }())
                    .font(.footnote)
                    .foregroundStyle(palette.inkSecondary)
                }
                Spacer()
                LivenessPill(
                    online: onlineCount > 0 || engine.isP2POnline,
                    labelOverride: engine.isSyncing ? "Syncing" : nil
                )
            }

            if tech {
                HStack {
                    Text("\(engine.localShardsHosted) shards · \(formatByteSize(engine.localBytesHosted)) · Dedup \(String(format: "%.0f%%", engine.dedupSavingsPercent))")
                        .font(.caption2.monospaced())
                        .foregroundStyle(palette.inkSecondary)
                    Spacer()
                    HiveButton {
                        Task { await engine.syncAllGroupsNow() }
                    } label: {
                        Image(systemName: "arrow.triangle.2.circlepath")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(palette.accentPrimary)
                            .frame(width: 28, height: 28)
                    }
                    .accessibilityLabel("Sync all hives now")
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(palette.surfaceWell)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
    }

    @ViewBuilder
    private func spaceChipsRow(palette: HivePalette, tech: Bool) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(scopedBuckets) { bucket in
                    let selected = bucket.name == engine.selectedBucket
                    HiveButton {
                        engine.selectedBucket = bucket.name
                        engine.currentPrefix = ""
                        selectedKeys.removeAll()
                        Task { await engine.refreshBrowse() }
                    } label: {
                        Text(tech ? bucket.name : humanizeSpaceName(bucket.name))
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(selected ? palette.onAccentPrimary : palette.inkPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 7)
                            .background(selected ? palette.accentPrimary : palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: selected ? 0 : 1))
                    }
                }

                if tech {
                    HiveButton {
                        newSpaceName = ""
                        newSpaceHiveID = activeHive?.id ?? engine.groups.first?.id ?? ""
                        newSpaceLane = engine.groups.isEmpty ? .localOnly : .common
                        showNewSpaceSheet = true
                    } label: {
                        Label("Space", systemImage: "plus")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 7)
                            .background(palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }
                }
            }
        }
    }

    // MARK: - Matched-Geometry 3-Way Privacy Lane Switcher

    @ViewBuilder
    private func privacyLaneControl(palette: HivePalette, tech: Bool) -> some View {
        HStack(spacing: 4) {
            ForEach(StorageLane.allCases) { lane in
                let selected = engine.activeLane == lane
                let label: String = {
                    switch lane {
                    case .common: return tech ? "Common" : "Shared"
                    case .privateVault: return tech ? "Lockbox" : "Private"
                    case .localOnly: return tech ? "Local" : "iPhone"
                    }
                }()
                Button {
                    guard engine.activeLane != lane else { return }
                    HiveHaptics.selection()
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.82)) {
                        engine.activeLane = lane
                        engine.currentPrefix = ""
                        selectedKeys.removeAll()
                    }
                    Task { await engine.refreshBrowse() }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: lane.systemImage)
                            .font(.caption2.weight(.semibold))
                        Text(label)
                            .font(.caption.weight(selected ? .semibold : .medium))
                            .lineLimit(1)
                    }
                    .foregroundStyle(selected ? palette.onAccentPrimary : palette.inkSecondary)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 9)
                    .background {
                        if selected {
                            Capsule()
                                .fill(palette.accentPrimary)
                                .matchedGeometryEffect(id: "lane-thumb", in: laneNamespace)
                        }
                    }
                }
                .buttonStyle(.plain)
            }
        }
        .padding(4)
        .background(palette.surfaceWell)
        .clipShape(Capsule())
        .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
    }

    // MARK: - Inline Search, Sort, Select & View Mode Row

    @ViewBuilder
    private func searchAndToolbarRow(palette: HivePalette, tech: Bool) -> some View {
        HStack(spacing: 8) {
            HStack(spacing: 7) {
                Image(systemName: "magnifyingglass")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(palette.inkSecondary)
                TextField("Search files & folders…", text: $searchQuery)
                    .font(.subheadline)
                    .foregroundStyle(palette.inkPrimary)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                if !searchQuery.isEmpty {
                    Button {
                        searchQuery = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.caption)
                            .foregroundStyle(palette.inkSecondary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Clear search")
                }
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 8)
            .background(palette.surface)
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(palette.rimSubtle, lineWidth: 1)
            )

            Menu {
                ForEach(DriveSortOrder.allCases) { order in
                    Button {
                        HiveHaptics.selection()
                        sortOrder = order
                    } label: {
                        if sortOrder == order {
                            Label(order.rawValue, systemImage: "checkmark")
                        } else {
                            Text(order.rawValue)
                        }
                    }
                }
            } label: {
                Image(systemName: "arrow.up.arrow.down")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.inkPrimary)
                    .frame(width: 34, height: 34)
                    .background(palette.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(palette.rimSubtle, lineWidth: 1)
                    )
            }
            .accessibilityLabel("Sort files")

            if !filteredFiles.isEmpty {
                HiveButton {
                    withAnimation(.spring(response: 0.25, dampingFraction: 0.82)) {
                        isSelecting.toggle()
                        if !isSelecting { selectedKeys.removeAll() }
                    }
                } label: {
                    Image(systemName: isSelecting ? "checkmark.circle.fill" : "checkmark.circle")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(isSelecting ? palette.onAccentPrimary : palette.inkPrimary)
                        .frame(width: 34, height: 34)
                        .background(isSelecting ? palette.accentPrimary : palette.surface)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .stroke(palette.rimSubtle, lineWidth: isSelecting ? 0 : 1)
                        )
                }
                .accessibilityLabel(isSelecting ? "Exit selection mode" : "Select multiple files")
            }

            HiveButton {
                HiveHaptics.selection()
                withAnimation(.easeInOut(duration: 0.18)) {
                    engine.isGridView.toggle()
                }
            } label: {
                Image(systemName: engine.isGridView ? "list.bullet" : "square.grid.3x3")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.inkPrimary)
                    .frame(width: 34, height: 34)
                    .background(palette.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(palette.rimSubtle, lineWidth: 1)
                    )
            }
            .accessibilityLabel(engine.isGridView ? "Switch to list view" : "Switch to grid view")
        }
    }

    @ViewBuilder
    private func breadcrumbTrailRow(palette: HivePalette) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                ForEach(Array(breadcrumbSegments.enumerated()), id: \.offset) { idx, seg in
                    if idx > 0 {
                        Image(systemName: "chevron.right")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.inkSecondary.opacity(0.6))
                    }
                    let isLast = idx == breadcrumbSegments.count - 1
                    HiveButton {
                        guard !isLast else { return }
                        engine.currentPrefix = seg.prefix
                        selectedKeys.removeAll()
                        Task { await engine.refreshBrowse() }
                    } label: {
                        Text(seg.label)
                            .font(.caption.weight(isLast ? .semibold : .medium))
                            .foregroundStyle(isLast ? palette.inkPrimary : palette.inkSecondary)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(isLast ? palette.surfaceWell : Color.clear)
                            .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                    }
                }
            }
        }
    }

    // MARK: - Upload, Folder & File Rows

    @ViewBuilder
    private func optimisticUploadCard(_ item: ActiveUploadItem, palette: HivePalette) -> some View {
        let barColor = item.failedMessage != nil ? palette.statusOffline : (item.isComplete ? palette.statusOnline : palette.accentPrimary)
        HiveCard {
            HStack(spacing: 12) {
                FileMonogramTile(fileName: item.name, contentType: item.contentType)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                        .lineLimit(1)
                    Text("\(formatByteSize(item.size)) · \(item.stageLabel)")
                        .font(.caption)
                        .foregroundStyle(barColor)
                        .lineLimit(1)
                }
                Spacer()
                Text("\(Int((item.progress * 100).rounded()))%")
                    .font(.caption.weight(.bold).monospacedDigit())
                    .foregroundStyle(palette.inkPrimary)
            }
            ProgressView(value: min(1.0, max(0.05, item.progress)))
                .tint(barColor)
        }
    }

    @ViewBuilder
    private func folderRow(_ folder: HiveFolderItem, palette: HivePalette, tech: Bool) -> some View {
        HiveButton {
            engine.currentPrefix = folder.prefix
            selectedKeys.removeAll()
            Task { await engine.refreshBrowse() }
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(palette.laneSharedTint)
                        .frame(width: 40, height: 40)
                    Image(systemName: "folder.fill")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.laneShared)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(folder.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                        .lineLimit(1)
                    Text("\(folder.file_count) item\(folder.file_count == 1 ? "" : "s")")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)
                }
                Spacer()
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.inkSecondary.opacity(0.7))
            }
            .padding(.horizontal, 14)
            .padding(.vertical, tech ? 10 : 12)
            .contentShape(Rectangle())
        }
    }

    @ViewBuilder
    private func fileListRow(_ file: HiveFileItem, palette: HivePalette, tech: Bool) -> some View {
        let isPicked = selectedKeys.contains(file.key)
        HStack(spacing: 12) {
            if isSelecting {
                Image(systemName: isPicked ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(isPicked ? palette.laneShared : palette.inkSecondary.opacity(0.6))
            }

            HiveButton {
                if isSelecting {
                    toggleSelect(file.key)
                } else {
                    openPreview(file)
                }
            } label: {
                HStack(spacing: 12) {
                    FileThumbnailTile(bucket: engine.selectedBucket, file: file, size: 42, cornerRadius: 9)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(file.name)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(palette.inkPrimary)
                            .lineLimit(1)
                        let fromDev = (file.uploaded_from_device ?? "").trimmingCharacters(in: .whitespaces)
                        Text(
                            tech && !fromDev.isEmpty
                            ? "\(formatByteSize(file.size)) · \(fromDev)"
                            : formatByteSize(file.size)
                        )
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(palette.inkSecondary)
                        .lineLimit(1)
                    }
                    Spacer()
                }
                .contentShape(Rectangle())
            }

            if !isSelecting {
                Menu {
                    Button { openPreview(file) } label: { Label("Quick Preview", systemImage: "eye") }
                    Button { shareDecryptedFile(file) } label: { Label("Share / Save", systemImage: "square.and.arrow.up") }
                    Button {
                        UIPasteboard.general.string = file.name
                        showTransientToast("Copied filename")
                    } label: { Label("Copy Filename", systemImage: "doc.on.doc") }
                    Divider()
                    Button(role: .destructive) { deleteConfirmTarget = file } label: { Label("Delete", systemImage: "trash") }
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkSecondary)
                        .frame(width: 36, height: 36)
                }
                .accessibilityLabel("Actions for \(file.name)")
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, isSelecting ? 14 : 6)
        .padding(.vertical, tech ? 9 : 10)
        .background(isPicked ? palette.laneSharedTint.opacity(0.45) : Color.clear)
        .contextMenu {
            Button { openPreview(file) } label: { Label("Quick Preview", systemImage: "eye") }
            Button { shareDecryptedFile(file) } label: { Label("Share / Save", systemImage: "square.and.arrow.up") }
            Button {
                UIPasteboard.general.string = file.name
                showTransientToast("Copied filename")
            } label: { Label("Copy Filename", systemImage: "doc.on.doc") }
            Button {
                isSelecting = true
                selectedKeys.insert(file.key)
            } label: { Label("Select", systemImage: "checkmark.circle") }
            Divider()
            Button(role: .destructive) { deleteConfirmTarget = file } label: { Label("Delete", systemImage: "trash") }
        }
    }

    @ViewBuilder
    private func fileGridCell(_ file: HiveFileItem, palette: HivePalette, tech: Bool) -> some View {
        let isPicked = selectedKeys.contains(file.key)
        ZStack(alignment: .topTrailing) {
            HiveButton {
                if isSelecting {
                    toggleSelect(file.key)
                } else {
                    openPreview(file)
                }
            } label: {
                VStack(spacing: 7) {
                    Spacer(minLength: 4)
                    FileThumbnailTile(bucket: engine.selectedBucket, file: file, size: 54, cornerRadius: 11)
                    VStack(spacing: 2) {
                        Text(file.name)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .lineLimit(1)
                        Text(formatByteSize(file.size))
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(palette.inkSecondary)
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity)
                .aspectRatio(0.90, contentMode: .fit)
                .background(isPicked ? palette.laneSharedTint.opacity(0.55) : palette.surface)
                .clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 13, style: .continuous)
                        .stroke(isPicked ? palette.laneShared : palette.rimSubtle, lineWidth: isPicked ? 1.5 : 1)
                )
            }

            if isSelecting {
                Image(systemName: isPicked ? "checkmark.circle.fill" : "circle")
                    .font(.subheadline)
                    .foregroundStyle(isPicked ? palette.laneShared : palette.inkSecondary)
                    .padding(7)
            } else {
                Menu {
                    Button { openPreview(file) } label: { Label("Quick Preview", systemImage: "eye") }
                    Button { shareDecryptedFile(file) } label: { Label("Share / Save", systemImage: "square.and.arrow.up") }
                    Divider()
                    Button(role: .destructive) { deleteConfirmTarget = file } label: { Label("Delete", systemImage: "trash") }
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(palette.inkSecondary)
                        .padding(8)
                }
                .accessibilityLabel("Actions for \(file.name)")
            }
        }
        .contextMenu {
            Button { openPreview(file) } label: { Label("Quick Preview", systemImage: "eye") }
            Button { shareDecryptedFile(file) } label: { Label("Share / Save", systemImage: "square.and.arrow.up") }
            Divider()
            Button(role: .destructive) { deleteConfirmTarget = file } label: { Label("Delete", systemImage: "trash") }
        }
    }

    // MARK: - Batch Selection Floating Bar

    @ViewBuilder
    private func batchSelectionBar(palette: HivePalette) -> some View {
        HStack(spacing: 12) {
            Text("\(selectedKeys.count) selected")
                .font(.subheadline.weight(.semibold).monospacedDigit())
                .foregroundStyle(palette.inkPrimary)

            Spacer()

            HiveButton {
                let allKeys = Set(filteredFiles.map(\.key))
                if selectedKeys.count == allKeys.count {
                    selectedKeys.removeAll()
                } else {
                    selectedKeys = allKeys
                }
            } label: {
                Text(selectedKeys.count == filteredFiles.count ? "None" : "All")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.inkPrimary)
                    .padding(.horizontal, 11)
                    .padding(.vertical, 7)
                    .background(palette.surfaceWell)
                    .clipShape(Capsule())
            }

            HiveButton {
                showBatchDeleteConfirm = true
            } label: {
                Label("Delete", systemImage: "trash")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.statusOffline)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .background(palette.statusOfflineTint)
                    .clipShape(Capsule())
            }
            .disabled(selectedKeys.isEmpty)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(palette.surface)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(palette.rimSubtle, lineWidth: 1)
        )
        .shadow(color: .black.opacity(0.14), radius: 12, y: 4)
    }

    // MARK: - Rich Native File Preview Sheet (Images + PDF + Video/Audio + Text)

    private var filePreviewSheet: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let target = previewTarget
        let fname = target?.name ?? "Preview"
        let ct = target?.content_type ?? ""

        return NavigationStack {
            VStack(spacing: 0) {
                Group {
                    if isLoadingPreview {
                        VStack(spacing: 12) {
                            ProgressView()
                                .controlSize(.large)
                            Text("Decrypting locally…")
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(palette.inkSecondary)
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else if let data = previewData, isImageFile(name: fname, contentType: ct), let img = UIImage(data: data) {
                        ZoomableImageView(image: img)
                            .background(palette.canvas)
                    } else if let data = previewData, isPDFFile(name: fname, contentType: ct) {
                        NativePDFKitView(data: data)
                            .ignoresSafeArea(edges: .bottom)
                    } else if let mediaURL = previewMediaURL {
                        TempMediaPlayerView(url: mediaURL)
                    } else if let data = previewData, let txt = String(data: data, encoding: .utf8) {
                        ScrollView {
                            Text(txt)
                                .font(.footnote.monospaced())
                                .foregroundStyle(palette.inkPrimary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .textSelection(.enabled)
                                .padding()
                        }
                        .background(palette.canvas)
                    } else {
                        ContentUnavailableView(
                            "Binary File",
                            systemImage: "doc.fill",
                            description: Text("Decrypted \(formatByteSize(UInt64(previewData?.count ?? 0))) cleanly. Tap Share above to open in another app.")
                        )
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if let target {
                    HStack(spacing: 10) {
                        Text(formatByteSize(target.size))
                            .font(.caption.weight(.semibold).monospacedDigit())
                            .foregroundStyle(palette.inkPrimary)
                        if let dev = target.uploaded_from_device, !dev.isEmpty {
                            Text("· \(dev)")
                                .font(.caption)
                                .foregroundStyle(palette.inkSecondary)
                                .lineLimit(1)
                        }
                        Spacer()
                        PrivacyLaneBadge(scope: target.storage_scope ?? engine.activeLane.rawValue, techMode: engine.uiMode == .tech)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 10)
                    .background(palette.surface)
                    .overlay(alignment: .top) {
                        Rectangle().fill(palette.rimSubtle).frame(height: 0.5)
                    }
                }
            }
            .navigationTitle(fname)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if let target, previewData != nil {
                        Button {
                            sharePreviewBuffer(file: target)
                        } label: {
                            Image(systemName: "square.and.arrow.up")
                        }
                        .accessibilityLabel("Share file")
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { showPreviewSheet = false }
                }
            }
        }
    }

    private var newSpaceSheet: some View {
        NavigationStack {
            Form {
                Section("Space Name") {
                    TextField("e.g. family-photos or work-docs", text: $newSpaceName)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }
                Section("Where Should This Space Sync?") {
                    Picker("Belongs to Hive", selection: $newSpaceHiveID) {
                        ForEach(engine.groups) { grp in
                            Text(grp.name).tag(grp.id)
                        }
                        Text("This iPhone Only").tag("")
                    }
                    Picker("Privacy Lane", selection: $newSpaceLane) {
                        ForEach(StorageLane.allCases) { lane in
                            Text(lane.title).tag(lane)
                        }
                    }
                }
            }
            .navigationTitle("New Space")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { showNewSpaceSheet = false }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        let chosenHive = newSpaceHiveID.isEmpty ? nil : newSpaceHiveID
                        let chosenLane = chosenHive == nil ? .localOnly : newSpaceLane
                        let name = newSpaceName
                        showNewSpaceSheet = false
                        Task {
                            await engine.createSpace(name: name, lane: chosenLane, hiveID: chosenHive)
                        }
                    }
                    .disabled(newSpaceName.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
    }

    // MARK: - Actions

    private func toggleSelect(_ key: String) {
        HiveHaptics.selection()
        if selectedKeys.contains(key) {
            selectedKeys.remove(key)
        } else {
            selectedKeys.insert(key)
        }
    }

    private func showTransientToast(_ message: String) {
        withAnimation(.easeInOut(duration: 0.2)) {
            toastMessage = message
        }
        Task {
            try? await Task.sleep(nanoseconds: 2_200_000_000)
            if toastMessage == message {
                withAnimation(.easeOut(duration: 0.25)) {
                    toastMessage = nil
                }
            }
        }
    }

    private func openPreview(_ file: HiveFileItem) {
        previewTarget = file
        previewData = nil
        previewMediaURL = nil
        isLoadingPreview = true
        showPreviewSheet = true

        Task {
            let bytes = await engine.downloadFile(key: file.key)
            previewData = bytes
            if let bytes, isMediaFile(name: file.name, contentType: file.content_type) {
                let safeName = "\(UUID().uuidString)-\(file.name.replacingOccurrences(of: "/", with: "_"))"
                let tmpURL = FileManager.default.temporaryDirectory.appendingPathComponent(safeName)
                if (try? bytes.write(to: tmpURL)) != nil {
                    previewMediaURL = tmpURL
                }
            }
            isLoadingPreview = false
        }
    }

    private func sharePreviewBuffer(file: HiveFileItem) {
        guard let bytes = previewData else { return }
        let safeName = file.name.replacingOccurrences(of: "/", with: "_")
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(safeName)
        try? bytes.write(to: url)
        showPreviewSheet = false
        Task {
            try? await Task.sleep(nanoseconds: 350_000_000)
            shareURLItem = ShareItemURL(url: url)
        }
    }

    private func shareDecryptedFile(_ file: HiveFileItem) {
        Task {
            guard let bytes = await engine.downloadFile(key: file.key) else { return }
            let safeName = file.name.replacingOccurrences(of: "/", with: "_")
            let url = FileManager.default.temporaryDirectory.appendingPathComponent(safeName)
            try? bytes.write(to: url)
            shareURLItem = ShareItemURL(url: url)
        }
    }
}

private struct ShareItemURL: Identifiable {
    let url: URL
    var id: URL { url }
}

private struct ActivityShareSheet: UIViewControllerRepresentable {
    let items: [Any]
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: items, applicationActivities: nil)
    }
    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
