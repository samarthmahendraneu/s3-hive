import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct DriveView: View {
    @EnvironmentObject var engine: HiveEngine
    @Environment(\.colorScheme) private var colorScheme

    @State private var selectedPhotoItems: [PhotosPickerItem] = []
    @State private var showPhotoPicker = false
    @State private var showFileImporter = false
    @State private var showAddSheet = false
    @State private var showNewSpaceSheet = false
    @State private var newSpaceName = ""
    @State private var newSpaceHiveID = ""
    @State private var newSpaceLane: StorageLane = .common

    @State private var previewTitle: String = ""
    @State private var previewData: Data?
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
        return engine.files.filter { !uploadingKeys.contains($0.key) }
    }

    var body: some View {
        let palette = HivePalette.forScheme(colorScheme)
        let tech = engine.uiMode == .tech
        let gutter: CGFloat = tech ? 16 : 20

        ZStack(alignment: .bottomTrailing) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    heroStatusCard(palette: palette, tech: tech)

                    if scopedBuckets.count > 1 || tech {
                        spaceChipsRow(palette: palette, tech: tech)
                    }

                    privacyLaneControl(palette: palette, tech: tech)

                    ForEach(bucketUploads) { item in
                        optimisticUploadCard(item, palette: palette)
                    }

                    breadcrumbAndViewToggleRow(palette: palette, tech: tech)

                    if !engine.folders.isEmpty {
                        ForEach(engine.folders) { folder in
                            folderRowCard(folder, palette: palette, tech: tech)
                        }
                    }

                    if settledFiles.isEmpty && bucketUploads.isEmpty && engine.folders.isEmpty {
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
                                case .common: return "Tap + Add below to pick photos or documents and sync them across your online devices."
                                }
                            }(),
                            ctaLabel: "Add Photos or Files",
                            onCta: { showAddSheet = true }
                        )
                    } else if engine.isGridView {
                        LazyVGrid(
                            columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3),
                            spacing: 8
                        ) {
                            ForEach(settledFiles) { file in
                                fileGridCell(file, palette: palette, tech: tech)
                            }
                        }
                    } else {
                        ForEach(settledFiles) { file in
                            fileRowCard(file, palette: palette, tech: tech)
                        }
                    }
                }
                .padding(.horizontal, gutter)
                .padding(.top, 6)
                .padding(.bottom, 92)
            }
            .refreshable {
                await engine.syncAllGroupsNow()
            }

            // Floating + Add Pill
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
                .shadow(color: .black.opacity(0.18), radius: 8, y: 3)
            }
            .padding(.trailing, gutter)
            .padding(.bottom, 16)

            if let msg = toastMessage {
                Text(msg)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.onAccentPrimary)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .background(palette.accentPrimary)
                    .clipShape(Capsule())
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(.bottom, 76)
            }
        }
        .background(palette.canvas.ignoresSafeArea())
        .photosPicker(
            isPresented: $showPhotoPicker,
            selection: $selectedPhotoItems,
            maxSelectionCount: 10,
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
            }
        }
        .confirmationDialog(
            "Add to \(tech ? engine.selectedBucket : humanizeSpaceName(engine.selectedBucket))",
            isPresented: $showAddSheet,
            titleVisibility: .visible
        ) {
            Button("Upload Photos or Videos") { showPhotoPicker = true }
            Button("Upload Files from iCloud / Files") { showFileImporter = true }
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
        .sheet(isPresented: $showPreviewSheet) {
            filePreviewSheet
        }
        .sheet(item: $shareURLItem) { item in
            ActivityShareSheet(items: [item.url])
        }
        .sheet(isPresented: $showNewSpaceSheet) {
            newSpaceSheet
        }
    }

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
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(palette.inkSecondary)
                    Spacer()
                    HiveButton {
                        Task { await engine.syncAllGroupsNow() }
                    } label: {
                        Image(systemName: "arrow.triangle.2.circlepath")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(palette.accentPrimary)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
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

    @ViewBuilder
    private func privacyLaneControl(palette: HivePalette, tech: Bool) -> some View {
        if tech {
            HStack(spacing: 8) {
                ForEach(StorageLane.allCases) { lane in
                    let selected = engine.activeLane == lane
                    HiveButton {
                        engine.activeLane = lane
                        engine.currentPrefix = ""
                        Task { await engine.refreshBrowse() }
                    } label: {
                        Label(lane.title, systemImage: lane.systemImage)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(selected ? palette.onAccentPrimary : palette.inkPrimary)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 8)
                            .background(selected ? palette.accentPrimary : palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: selected ? 0 : 1))
                    }
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 4) {
                    ForEach([StorageLane.common, StorageLane.privateVault]) { lane in
                        let selected = engine.activeLane == lane
                        let label = lane == .common ? "Shared" : "Private (Just Me)"
                        HiveButton {
                            engine.activeLane = lane
                            engine.currentPrefix = ""
                            Task { await engine.refreshBrowse() }
                        } label: {
                            Label(label, systemImage: lane == .common ? "person.2.fill" : "lock.fill")
                                .font(.caption.weight(selected ? .bold : .medium))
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

                if engine.activeLane == .localOnly {
                    HiveButton {
                        engine.activeLane = .common
                        Task { await engine.refreshBrowse() }
                    } label: {
                        Text("Viewing: This iPhone Only (tap to return to Shared)")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.laneLocal)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(palette.laneLocalTint)
                            .clipShape(Capsule())
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func breadcrumbAndViewToggleRow(palette: HivePalette, tech: Bool) -> some View {
        HStack {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    HiveButton {
                        engine.currentPrefix = ""
                        Task { await engine.refreshBrowse() }
                    } label: {
                        Text(tech ? engine.selectedBucket : humanizeSpaceName(engine.selectedBucket))
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(engine.currentPrefix.isEmpty ? palette.surfaceWell : palette.surface)
                            .clipShape(Capsule())
                            .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                    }

                    if !engine.currentPrefix.isEmpty {
                        HiveButton {
                            let parts = engine.currentPrefix.split(separator: "/").dropLast()
                            engine.currentPrefix = parts.isEmpty ? "" : parts.joined(separator: "/") + "/"
                            Task { await engine.refreshBrowse() }
                        } label: {
                            Label("Up", systemImage: "arrow.uturn.backward")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(palette.inkSecondary)
                                .padding(.horizontal, 9)
                                .padding(.vertical, 5)
                                .background(palette.surface)
                                .clipShape(Capsule())
                                .overlay(Capsule().stroke(palette.rimSubtle, lineWidth: 1))
                        }
                    }
                }
            }

            if !tech {
                HiveButton {
                    engine.activeLane = (engine.activeLane == .localOnly) ? .common : .localOnly
                    engine.currentPrefix = ""
                    Task { await engine.refreshBrowse() }
                } label: {
                    Text(engine.activeLane == .localOnly ? "Shared" : "This iPhone")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(palette.inkSecondary)
                }
            }

            HiveButton {
                engine.isGridView.toggle()
            } label: {
                Image(systemName: engine.isGridView ? "list.bullet" : "square.grid.3x3")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.inkPrimary)
                    .frame(width: 36, height: 36)
            }
        }
    }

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
    private func folderRowCard(_ folder: HiveFolderItem, palette: HivePalette, tech: Bool) -> some View {
        HiveButton {
            engine.currentPrefix = folder.prefix
            Task { await engine.refreshBrowse() }
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(palette.laneSharedTint)
                        .frame(width: 42, height: 42)
                    Image(systemName: "folder.fill")
                        .foregroundStyle(palette.laneShared)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(folder.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.inkPrimary)
                    Text("\(folder.file_count) item\(folder.file_count == 1 ? "" : "s")")
                        .font(.caption)
                        .foregroundStyle(palette.inkSecondary)
                }
                Spacer()
                Image(systemName: "chevron.right")
                    .font(.caption)
                    .foregroundStyle(palette.inkSecondary)
            }
            .padding(tech ? 10 : 12)
            .background(palette.surface)
            .clipShape(RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous).stroke(palette.rimSubtle, lineWidth: 1))
        }
    }

    @ViewBuilder
    private func fileRowCard(_ file: HiveFileItem, palette: HivePalette, tech: Bool) -> some View {
        HStack(spacing: 12) {
            HiveButton {
                openPreview(file)
            } label: {
                HStack(spacing: 12) {
                    FileMonogramTile(fileName: file.name, contentType: file.content_type)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(file.name)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .lineLimit(1)
                        HStack(spacing: 6) {
                            let fromDev = (file.uploaded_from_device ?? "").trimmingCharacters(in: .whitespaces)
                            Text(tech && !fromDev.isEmpty
                                 ? "\(formatByteSize(file.size)) · \(fromDev)"
                                 : formatByteSize(file.size))
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(palette.inkSecondary)
                            PrivacyLaneBadge(scope: file.storage_scope ?? engine.activeLane.rawValue, techMode: tech)
                        }
                    }
                    Spacer()
                }
            }

            Menu {
                Button {
                    openPreview(file)
                } label: {
                    Label("Open Preview", systemImage: "eye")
                }
                Button {
                    shareDecryptedFile(file)
                } label: {
                    Label("Share File", systemImage: "square.and.arrow.up")
                }
                Divider()
                Button(role: .destructive) {
                    deleteConfirmTarget = file
                } label: {
                    Label("Delete", systemImage: "trash")
                }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.inkSecondary)
                    .frame(width: 40, height: 40)
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 6)
        .padding(.vertical, tech ? 8 : 10)
        .background(palette.surface)
        .clipShape(RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: tech ? 12 : 16, style: .continuous).stroke(palette.rimSubtle, lineWidth: 1))
    }

    @ViewBuilder
    private func fileGridCell(_ file: HiveFileItem, palette: HivePalette, tech: Bool) -> some View {
        ZStack(alignment: .topTrailing) {
            HiveButton {
                openPreview(file)
            } label: {
                VStack(spacing: 8) {
                    Spacer(minLength: 8)
                    FileMonogramTile(fileName: file.name, contentType: file.content_type, size: 46)
                    VStack(spacing: 2) {
                        Text(file.name)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.inkPrimary)
                            .lineLimit(1)
                        Text(formatByteSize(file.size))
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundStyle(palette.inkSecondary)
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity)
                .aspectRatio(0.92, contentMode: .fit)
                .background(palette.surface)
                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(palette.rimSubtle, lineWidth: 1))
            }

            Menu {
                Button { openPreview(file) } label: { Label("Open Preview", systemImage: "eye") }
                Button { shareDecryptedFile(file) } label: { Label("Share File", systemImage: "square.and.arrow.up") }
                Divider()
                Button(role: .destructive) { deleteConfirmTarget = file } label: { Label("Delete", systemImage: "trash") }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(palette.inkSecondary)
                    .padding(8)
            }
        }
        .overlay(alignment: .topLeading) {
            if (file.storage_scope ?? engine.activeLane.rawValue) == "private_vault" {
                Image(systemName: "lock.fill")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(palette.laneLockbox)
                    .padding(5)
                    .background(palette.laneLockboxTint)
                    .clipShape(Circle())
                    .padding(6)
            }
        }
    }

    private var filePreviewSheet: some View {
        NavigationStack {
            Group {
                if let data = previewData, let img = UIImage(data: data) {
                    Image(uiImage: img)
                        .resizable()
                        .scaledToFit()
                        .padding()
                } else if let data = previewData, let txt = String(data: data, encoding: .utf8) {
                    ScrollView {
                        Text(txt)
                            .font(.system(.body, design: .monospaced))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding()
                    }
                } else {
                    ContentUnavailableView(
                        "Binary File",
                        systemImage: "doc.fill",
                        description: Text("Decrypted \(formatByteSize(UInt64(previewData?.count ?? 0))) cleanly.")
                    )
                }
            }
            .navigationTitle(previewTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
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

    private func openPreview(_ file: HiveFileItem) {
        Task {
            if let bytes = await engine.downloadFile(key: file.key) {
                previewTitle = file.name
                previewData = bytes
                showPreviewSheet = true
            }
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
