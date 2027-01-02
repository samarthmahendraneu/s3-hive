#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod everyday_views;
mod hive_canvas;
mod icons_3d;
mod state;
mod theme;
mod views;

use crate::hive_canvas::HiveCellSnapshot;
use crate::icons_3d::render_3d_hive_cube;
use crate::state::DesktopCore;
use crate::theme::*;
use gpui::{
    div, point, prelude::*, px, rgb, rgba, size, App, Application, Bounds, ClipboardItem, Context,
    ExternalPaths, FocusHandle, FontWeight, KeyDownEvent, PathPromptOptions, ScrollHandle,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use s3_fly_core::{
    BucketConfig, NodeInfo, NodeState, ObjectMetadata, OrganismEvent, PollinatorPass,
    StorageVisibility, ViewerContext,
};
use s3_fly_swarm::{
    BrowseResponse, FolderSyncRule, GroupOverview, ObjectPreview, OrganismStatus, P2pStatus,
    SearchBucketHit, SearchFileHit, SearchFolderHit, SearchGroupHit, SearchResponse,
    V3EngineStatus, VaultInfo,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserMode {
    Everyday,
    Simple,
    Tech,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Buckets,
    Groups,
    Hive,
    Cortex,
    Immune,
    Api,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveInput {
    None,
    Search,
    NewFolder,
    NewSpace,
    GroupName,
    GroupPassphrase,
    GroupPeerHint,
    PollinatorName,
    VaultRecover,
    WebPasscode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupFormMode {
    Create,
    JoinPassphrase,
}

/// One selectable row of the flattened Ctrl+K search results, in the order
/// the modal displays them: visible files, folders, spaces, then groups.
#[derive(Debug, Clone)]
// The group payload is carried for display parity; activating a group only
// needs to switch tabs, as the mouse handler does.
#[allow(dead_code)]
enum SearchRow {
    File(SearchFileHit),
    Folder(SearchFolderHit),
    Bucket(SearchBucketHit),
    Group(SearchGroupHit),
}

/// Flatten `results` into display rows, mirroring `render_search_modal`:
/// visible files (`.shard` hits hidden in Everyday mode, max 12), folders
/// (max 6), spaces, then groups.
fn search_rows_for(results: &SearchResponse, everyday: bool) -> Vec<SearchRow> {
    let mut rows = Vec::new();
    rows.extend(
        results
            .files
            .iter()
            .filter(|f| !everyday || !f.name.ends_with(".shard"))
            .take(12)
            .map(|f| SearchRow::File(f.clone())),
    );
    rows.extend(
        results
            .folders
            .iter()
            .take(6)
            .map(|d| SearchRow::Folder(d.clone())),
    );
    rows.extend(results.buckets.iter().map(|b| SearchRow::Bucket(b.clone())));
    rows.extend(results.groups.iter().map(|g| SearchRow::Group(g.clone())));
    rows
}

/// Clamp a selection index after moving by `delta` within `len` rows
/// (no wraparound; an empty list always selects index 0).
fn clamped_search_index(current: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as i32 + delta).clamp(0, len as i32 - 1) as usize
}

#[derive(Debug, Clone)]
pub struct ActiveShareLink {
    pub key: String,
    pub download_url: String,
    pub preview_url: String,
    pub hive_name: Option<String>,
    pub hive_invite_uri: Option<String>,
}

pub struct S3FlyDesktopApp {
    pub core: DesktopCore,
    pub focus_handle: FocusHandle,
    pub mode: UserMode,
    pub active_tab: NavTab,
    pub selected_bucket: String,
    pub current_prefix: String,
    pub active_scope: StorageVisibility,
    pub active_pollinator_pass: Option<String>,
    pub pollinators: Vec<PollinatorPass>,
    pub input_pollinator_name: String,
    pub browse: Option<BrowseResponse>,
    pub selected_preview_key: Option<String>,
    pub selected_preview: Option<ObjectPreview>,
    pub show_bucket_settings: bool,
    pub show_new_folder: bool,
    pub show_new_space: bool,
    pub show_group_composer: bool,
    pub show_sim_controls: bool,
    pub show_identity_qr: bool,
    pub is_syncing_all: bool,
    pub new_space_vis: StorageVisibility,
    pub new_space_group_id: Option<String>,
    pub group_form_mode: GroupFormMode,
    pub search_open: bool,
    pub search_query: String,
    pub search_results: SearchResponse,
    pub search_selected_index: usize,
    pub search_scroll_handle: ScrollHandle,
    /// Flat index the scroll container was last scrolled to for keyboard
    /// navigation, so render only calls `scroll_to_item` when the selection
    /// actually changes instead of on every frame (which would fight
    /// mouse-wheel scrolling of the results list).
    pub search_scrolled_for: std::cell::Cell<Option<usize>>,
    pub active_input: ActiveInput,
    pub input_folder: String,
    pub input_space: String,
    pub input_group_name: String,
    pub input_group_pass: String,
    pub input_group_peer: String,
    pub input_vault_phrase: String,
    pub input_web_passcode: String,
    pub p2p_status: P2pStatus,
    pub vault_info: VaultInfo,
    pub web_passcode_enabled: bool,
    pub status: OrganismStatus,
    pub v3_status: V3EngineStatus,
    pub sim_peers: usize,
    pub sim_k: usize,
    pub sim_avail_pct: u32,
    pub sim_heterogeneous: bool,
    pub v3_lab_report: Option<s3_fly_sim::SimulationComparisonReport>,
    pub v3_shamir_shares: Vec<s3_fly_core::ShamirShare>,
    pub nodes: Vec<NodeInfo>,
    pub buckets: Vec<BucketConfig>,
    pub objects: Vec<ObjectMetadata>,
    pub groups: Vec<GroupOverview>,
    pub sync_folders: Vec<FolderSyncRule>,
    pub selected_topology_group_id: Option<String>,
    pub expanded_group_qr_id: Option<String>,
    pub pending_delete: Option<(String, String)>,
    pub events: Vec<OrganismEvent>,
    pub toast_message: String,
    pub toast_is_error: bool,
    pub share_link: Option<ActiveShareLink>,
    pub anim_start: Instant,
    pub burst_until: Option<Instant>,
}

impl S3FlyDesktopApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let core = DesktopCore::boot();
        let focus_handle = cx.focus_handle();
        let (status, nodes, buckets, events) = core.snapshot();
        let selected_bucket = buckets
            .first()
            .map(|b| b.name.clone())
            .unwrap_or_else(|| "my-hive".to_string());
        let objects = core.list_objects(&selected_bucket);
        let viewer = core.local_viewer();
        let browse = core.browse_bucket_scoped(
            &selected_bucket,
            "",
            StorageVisibility::Common,
            &viewer,
        );
        let search_results = core.search_all_for_viewer("", &viewer);
        let groups = core.list_groups();
        let initial_topology_group_id = groups
            .iter()
            .find(|g| g.group.buckets.iter().any(|b| b == &selected_bucket))
            .or_else(|| groups.first())
            .map(|g| g.group.id.clone());
        let pollinators = core.list_pollinators();
        let p2p_status = core.p2p_status();
        let vault_info = core.vault_info();
        let web_passcode_enabled = core.web_passcode_enabled();
        let sync_folders = core.list_sync_folders();
        let v3_status = core.hive.v3_status();

        let app = Self {
            core,
            focus_handle,
            mode: UserMode::Everyday,
            active_tab: NavTab::Buckets,
            selected_bucket,
            current_prefix: String::new(),
            active_scope: StorageVisibility::Common,
            active_pollinator_pass: None,
            pollinators,
            input_pollinator_name: String::new(),
            browse,
            selected_preview_key: None,
            selected_preview: None,
            show_bucket_settings: false,
            show_new_folder: false,
            show_new_space: false,
            show_group_composer: false,
            show_sim_controls: false,
            show_identity_qr: false,
            is_syncing_all: false,
            new_space_vis: StorageVisibility::Common,
            new_space_group_id: groups.first().map(|g| g.group.id.clone()),
            group_form_mode: GroupFormMode::Create,
            search_open: false,
            search_query: String::new(),
            search_results,
            search_selected_index: 0,
            search_scroll_handle: ScrollHandle::new(),
            search_scrolled_for: std::cell::Cell::new(None),
            active_input: ActiveInput::None,
            input_folder: String::new(),
            input_space: String::new(),
            input_group_name: String::new(),
            input_group_pass: String::new(),
            input_group_peer: String::new(),
            input_vault_phrase: String::new(),
            input_web_passcode: String::new(),
            p2p_status,
            vault_info,
            web_passcode_enabled,
            status,
            v3_status,
            sim_peers: 6,
            sim_k: 3,
            sim_avail_pct: 80,
            sim_heterogeneous: false,
            v3_lab_report: None,
            v3_shamir_shares: Vec::new(),
            nodes,
            buckets,
            objects,
            selected_topology_group_id: initial_topology_group_id,
            expanded_group_qr_id: None,
            pending_delete: None,
            groups,
            sync_folders,
            events,
            toast_message: String::new(),
            toast_is_error: false,
            share_link: None,
            anim_start: Instant::now(),
            burst_until: Some(Instant::now() + Duration::from_secs(3)),
        };

        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let res = entity.update(cx, |this, cx| {
                this.refresh();
                cx.notify();
            });
            if res.is_err() {
                break;
            }
        })
        .detach();

        app
    }

    pub fn is_tech(&self) -> bool {
        self.mode == UserMode::Tech
    }

    pub fn is_everyday(&self) -> bool {
        self.mode == UserMode::Everyday
    }

    pub fn set_mode(&mut self, mode: UserMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if (mode == UserMode::Everyday
            && !matches!(
                self.active_tab,
                NavTab::Buckets | NavTab::Groups | NavTab::Settings
            ))
            || (mode == UserMode::Simple
                && matches!(self.active_tab, NavTab::Immune | NavTab::Api))
        {
            self.active_tab = NavTab::Buckets;
        }
        let msg = match mode {
            UserMode::Everyday => "Everyday view — clean, distraction-free personal cloud drive",
            UserMode::Simple => "Standard view — family cloud with live 3D Hive & device telemetry",
            UserMode::Tech => "Pro Workbench — full S3 engineering, AI Cortex, Immune & API tools",
        };
        self.set_toast(msg, false);
        self.refresh();
        cx.notify();
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        let next = match self.mode {
            UserMode::Everyday => UserMode::Simple,
            UserMode::Simple => UserMode::Tech,
            UserMode::Tech => UserMode::Everyday,
        };
        self.set_mode(next, cx);
    }

    pub fn current_viewer(&self) -> ViewerContext {
        if let Some(pid) = &self.active_pollinator_pass {
            if let Some(v) = self.core.resolve_pollinator_viewer(pid) {
                return v;
            }
        }
        self.core.local_viewer()
    }

    pub fn is_pollinator_preview(&self) -> bool {
        self.current_viewer().role.is_pollinator()
    }

    pub fn refresh(&mut self) {
        let (status, nodes, buckets, events) = self.core.snapshot();
        self.status = status;
        self.nodes = nodes;
        self.buckets = buckets;
        if !self.buckets.iter().any(|b| b.name == self.selected_bucket) {
            if let Some(first) = self.buckets.first() {
                self.selected_bucket = first.name.clone();
                self.current_prefix.clear();
            }
        }
        // Clear stale revoked pollinator preview automatically
        if let Some(pid) = &self.active_pollinator_pass {
            if self.core.resolve_pollinator_viewer(pid).is_none() {
                self.active_pollinator_pass = None;
            }
        }
        let viewer = self.current_viewer();
        self.objects = self.core.list_objects(&self.selected_bucket);
        self.browse = self.core.browse_bucket_scoped(
            &self.selected_bucket,
            &self.current_prefix,
            self.active_scope,
            &viewer,
        );
        if self.search_open {
            self.search_results = self.core.search_all_for_viewer(&self.search_query, &viewer);
            self.clamp_search_selection();
        }
        self.groups = self.core.list_groups();
        if self
            .selected_topology_group_id
            .as_deref()
            .is_none_or(|id| !self.groups.iter().any(|g| g.group.id == id))
        {
            self.selected_topology_group_id = self.groups.first().map(|g| g.group.id.clone());
        }
        self.pollinators = self.core.list_pollinators();
        self.p2p_status = self.core.p2p_status();
        self.vault_info = self.core.vault_info();
        self.web_passcode_enabled = self.core.web_passcode_enabled();
        self.sync_folders = self.core.list_sync_folders();
        self.v3_status = self.core.hive.v3_status();
        self.events = events;
    }

    pub fn action_create_worm_snapshot(&mut self, cx: &mut Context<Self>) {
        let label = format!("WORM Backup {}", chrono::Utc::now().format("%H:%M:%S"));
        match self.core.hive.create_immutable_snapshot(label, None, 30) {
            Ok(s) => self.set_toast(
                format!(
                    "Locked 30-day WORM snapshot {} ({} objects, {} pinned shards)",
                    s.snapshot_id, s.object_count, s.pinned_shard_count
                ),
                false,
            ),
            Err(e) => self.set_toast(format!("Snapshot failed: {e}"), true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_restore_worm_snapshot(&mut self, id: String, cx: &mut Context<Self>) {
        match self.core.hive.restore_immutable_snapshot(&id) {
            Ok(cnt) => self.set_toast(format!("Restored {cnt} object(s) from WORM snapshot {id}"), false),
            Err(e) => self.set_toast(format!("Restore failed: {e}"), true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_split_shamir_shares(&mut self, cx: &mut Context<Self>) {
        let labels = vec![
            "Mac Studio".into(),
            "Partner Laptop".into(),
            "Home NAS Safe".into(),
        ];
        match self.core.hive.split_vault_threshold_shares(2, 3, labels) {
            Ok(shares) => {
                self.v3_shamir_shares = shares;
                self.set_toast("Generated 2-of-3 Shamir GF(2^8) threshold recovery shares", false);
            }
            Err(e) => self.set_toast(format!("Shamir split failed: {e}"), true),
        }
        cx.notify();
    }

    pub fn action_run_por_audit(&mut self, cx: &mut Context<Self>) {
        let hive = std::sync::Arc::clone(&self.core.hive);
        let rt = std::sync::Arc::clone(&self.core.rt);
        let report = rt.block_on(async move { hive.run_por_audit(24).await });
        self.set_toast(
            format!(
                "PoR audit: {}/{} shards verified ({} B wire proof, {} failed)",
                report.proofs_verified,
                report.shards_challenged,
                report.bytes_transferred_for_proofs,
                report.proofs_failed
            ),
            report.proofs_failed > 0,
        );
        self.refresh();
        cx.notify();
    }

    pub fn action_run_v3_sim_lab(&mut self, cx: &mut Context<Self>) {
        let cfg = s3_fly_sim::SimulationConfig::interactive_fast(42);
        let report = s3_fly_sim::run_deterministic_comparison(&cfg);
        self.v3_lab_report = Some(report);
        self.set_toast("Seed #42 deterministic 224-node comparison finished", false);
        cx.notify();
    }

    pub fn focus_input(&mut self, target: ActiveInput, window: &mut Window, cx: &mut Context<Self>) {
        self.active_input = target;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn active_buffer_mut(&mut self) -> Option<&mut String> {
        match self.active_input {
            ActiveInput::None => None,
            ActiveInput::Search => Some(&mut self.search_query),
            ActiveInput::NewFolder => Some(&mut self.input_folder),
            ActiveInput::NewSpace => Some(&mut self.input_space),
            ActiveInput::GroupName => Some(&mut self.input_group_name),
            ActiveInput::GroupPassphrase => Some(&mut self.input_group_pass),
            ActiveInput::GroupPeerHint => Some(&mut self.input_group_peer),
            ActiveInput::PollinatorName => Some(&mut self.input_pollinator_name),
            ActiveInput::VaultRecover => Some(&mut self.input_vault_phrase),
            ActiveInput::WebPasscode => Some(&mut self.input_web_passcode),
        }
    }

    pub fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        // Global Cmd+K / Ctrl+K shortcut opens/toggles Search Window anywhere!
        if (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("k") {
            if self.search_open {
                self.action_close_search(cx);
            } else {
                self.action_open_search(window, cx);
            }
            return;
        }

        if ks.key == "escape" {
            if self.search_open {
                self.action_close_search(cx);
            } else if self.show_new_folder || self.show_new_space {
                self.show_new_folder = false;
                self.show_new_space = false;
                self.active_input = ActiveInput::None;
                cx.notify();
            } else if self.selected_preview_key.is_some() {
                self.selected_preview_key = None;
                self.selected_preview = None;
                cx.notify();
            } else {
                self.active_input = ActiveInput::None;
                cx.notify();
            }
            return;
        }

        if self.active_input == ActiveInput::None {
            return;
        }

        // Cmd+V / Ctrl+V paste directly into active input field
        if (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("v") {
            if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let clean = clip.replace(['\r', '\n'], "");
                if let Some(buf) = self.active_buffer_mut() {
                    buf.push_str(&clean);
                }
                if self.active_input == ActiveInput::Search {
                    let viewer = self.current_viewer();
                    self.search_results =
                        self.core.search_all_for_viewer(&self.search_query, &viewer);
                    self.search_selected_index = 0;
                }
                cx.notify();
            }
            return;
        }

        // Cmd+C / Ctrl+C copy active field contents to clipboard
        if (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("c") {
            let copied = self.active_buffer_mut().map(|b| b.clone()).unwrap_or_default();
            if !copied.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(copied));
                self.set_toast("Copied field text", false);
                cx.notify();
            }
            return;
        }

        // Tab cycles across multi-field group form inputs
        if ks.key == "tab" {
            let next = match self.active_input {
                ActiveInput::GroupName => Some(ActiveInput::GroupPassphrase),
                ActiveInput::GroupPassphrase => {
                    if self.group_form_mode == GroupFormMode::JoinPassphrase {
                        Some(ActiveInput::GroupPeerHint)
                    } else {
                        Some(ActiveInput::GroupName)
                    }
                }
                ActiveInput::GroupPeerHint => Some(ActiveInput::GroupName),
                _ => None,
            };
            if let Some(target) = next {
                self.active_input = target;
                cx.notify();
            }
            return;
        }

        if ks.key == "backspace" {
            if let Some(buf) = self.active_buffer_mut() {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    buf.clear();
                } else {
                    buf.pop();
                }
            }
            if self.active_input == ActiveInput::Search {
                let viewer = self.current_viewer();
                self.search_results = self.core.search_all_for_viewer(&self.search_query, &viewer);
                self.search_selected_index = 0;
            }
            cx.notify();
            return;
        }

        if ks.key == "enter" {
            match self.active_input {
                ActiveInput::Search => {
                    if let Some(row) = self.selected_search_row() {
                        self.activate_search_row(row, cx);
                    }
                }
                ActiveInput::NewFolder => self.action_submit_new_folder(cx),
                ActiveInput::NewSpace => self.action_submit_new_space(cx),
                ActiveInput::GroupName
                | ActiveInput::GroupPassphrase
                | ActiveInput::GroupPeerHint => {
                    let _ = self.action_submit_group_form(cx);
                }
                ActiveInput::PollinatorName => self.action_submit_pollinator_pass(cx),
                ActiveInput::VaultRecover => self.action_submit_vault_recover(cx),
                ActiveInput::WebPasscode => self.action_submit_web_passcode(cx),
                ActiveInput::None => {}
            }
            return;
        }

        // Up/Down move the visible selection through flattened search rows.
        if self.active_input == ActiveInput::Search && (ks.key == "up" || ks.key == "down") {
            let delta = if ks.key == "down" { 1 } else { -1 };
            if self.move_search_selection(delta) {
                cx.notify();
            }
            return;
        }

        if !ks.modifiers.platform && !ks.modifiers.control {
            if let Some(ch) = &ks.key_char {
                if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                    if let Some(buf) = self.active_buffer_mut() {
                        buf.push_str(ch);
                    }
                    if self.active_input == ActiveInput::Search {
                        let viewer = self.current_viewer();
                        self.search_results =
                            self.core.search_all_for_viewer(&self.search_query, &viewer);
                        self.search_selected_index = 0;
                    }
                    cx.notify();
                }
            }
        }
    }

    fn search_rows(&self) -> Vec<SearchRow> {
        search_rows_for(&self.search_results, self.is_everyday())
    }

    fn selected_search_row(&self) -> Option<SearchRow> {
        self.search_rows()
            .into_iter()
            .nth(self.search_selected_index)
    }

    fn clamp_search_selection(&mut self) {
        let len = self.search_rows().len();
        self.search_selected_index = clamped_search_index(self.search_selected_index, 0, len);
    }

    fn move_search_selection(&mut self, delta: i32) -> bool {
        let next =
            clamped_search_index(self.search_selected_index, delta, self.search_rows().len());
        let changed = next != self.search_selected_index;
        self.search_selected_index = next;
        changed
    }

    fn activate_search_row(&mut self, row: SearchRow, cx: &mut Context<Self>) {
        match row {
            SearchRow::File(file) => {
                self.action_close_search(cx);
                self.active_scope = file.storage_scope;
                self.action_select_bucket(&file.bucket, &file.folder, cx);
                self.action_select_preview(&file.key, cx);
            }
            SearchRow::Folder(folder) => {
                self.action_close_search(cx);
                // Match the file-row behaviour: open in the hit's own scope
                // (its visibility is the objects' storage_scope), not always Common.
                self.active_scope = folder.visibility;
                self.action_select_bucket(&folder.bucket, &folder.prefix, cx);
            }
            SearchRow::Bucket(bucket) => {
                self.action_close_search(cx);
                self.action_select_bucket(&bucket.name, "", cx);
            }
            SearchRow::Group(group) => {
                self.action_close_search(cx);
                self.selected_topology_group_id = Some(group.id);
                self.active_tab = NavTab::Groups;
                self.refresh();
                cx.notify();
            }
        }
    }

    pub fn action_open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        let viewer = self.current_viewer();
        self.search_results = self.core.search_all_for_viewer(&self.search_query, &viewer);
        self.search_selected_index = 0;
        self.search_scrolled_for.set(None);
        self.focus_input(ActiveInput::Search, window, cx);
    }

    pub fn action_close_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = false;
        if self.active_input == ActiveInput::Search {
            self.active_input = ActiveInput::None;
        }
        cx.notify();
    }

    pub fn action_open_web_ui(&mut self, cx: &mut Context<Self>) {
        let url = self.core.open_web_ui();
        self.set_toast(format!("Opened Aero Hive 3D Web UI at {url}"), false);
        cx.notify();
    }

    pub fn group_id_for_bucket(&self, bucket: &str) -> Option<String> {
        if let Some(ov) = self
            .groups
            .iter()
            .find(|g| g.group.buckets.iter().any(|b| b == bucket))
        {
            return Some(ov.group.id.clone());
        }
        self.buckets
            .iter()
            .find(|b| b.name == bucket)
            .and_then(|b| b.owner_group_id.clone())
    }

    pub fn action_select_hive(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.selected_topology_group_id = Some(group_id.to_string());
        if let Some(ov) = self.groups.iter().find(|g| g.group.id == group_id) {
            if !ov.group.buckets.is_empty()
                && !ov.group.buckets.iter().any(|b| b == &self.selected_bucket)
            {
                self.selected_bucket = ov.group.buckets[0].clone();
                self.current_prefix.clear();
                self.selected_preview_key = None;
                self.selected_preview = None;
            }
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_select_bucket(&mut self, bucket: &str, prefix: &str, cx: &mut Context<Self>) {
        self.selected_bucket = bucket.to_string();
        self.current_prefix = prefix.to_string();
        if let Some(gid) = self.group_id_for_bucket(bucket) {
            self.selected_topology_group_id = Some(gid);
        }
        self.active_tab = NavTab::Buckets;
        self.selected_preview_key = None;
        self.selected_preview = None;
        self.refresh();
        cx.notify();
    }

    pub fn action_open_folder(&mut self, prefix: &str, cx: &mut Context<Self>) {
        self.current_prefix = prefix.to_string();
        self.selected_preview_key = None;
        self.selected_preview = None;
        self.refresh();
        cx.notify();
    }

    pub fn action_select_preview(&mut self, key: &str, cx: &mut Context<Self>) {
        self.selected_preview_key = Some(key.to_string());
        self.selected_preview = None;
        cx.notify();
        let viewer = self.current_viewer();
        let rx = self.core.spawn_preview_object(
            self.selected_bucket.clone(),
            key.to_string(),
            viewer,
        );
        let entity = cx.entity().downgrade();
        let target_key = key.to_string();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    if this.selected_preview_key.as_deref() == Some(target_key.as_str()) {
                        match res {
                            Ok(prev) => this.selected_preview = Some(prev),
                            Err(e) => this.set_toast(format!("Preview unavailable: {e}"), true),
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn action_submit_new_folder(&mut self, cx: &mut Context<Self>) {
        let name = self.input_folder.trim().to_string();
        if name.is_empty() {
            return;
        }
        let full = if self.current_prefix.is_empty() {
            name
        } else {
            format!("{}{}", self.current_prefix, name)
        };
        self.input_folder.clear();
        self.show_new_folder = false;
        self.active_input = ActiveInput::None;
        let viewer = self.current_viewer();
        let rx = self.core.spawn_create_folder(
            self.selected_bucket.clone(),
            full,
            self.active_scope,
            viewer,
        );
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn action_open_new_space_in_hive(
        &mut self,
        group_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_tab = NavTab::Buckets;
        self.show_new_space = true;
        self.new_space_group_id = group_id.or_else(|| self.groups.first().map(|g| g.group.id.clone()));
        if self.new_space_group_id.is_none() {
            self.new_space_vis = StorageVisibility::LocalOnly;
        } else if self.new_space_vis == StorageVisibility::LocalOnly {
            self.new_space_vis = StorageVisibility::Common;
        }
        self.focus_input(ActiveInput::NewSpace, window, cx);
    }

    pub fn action_set_group_quota(
        &mut self,
        group_id: &str,
        quota_bytes: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        match self.core.set_group_quota_bytes(group_id, quota_bytes) {
            Ok(ov) => {
                let label = match ov.storage.quota_bytes {
                    Some(b) => format_bytes(b),
                    None => "Unlimited".to_string(),
                };
                self.set_toast(
                    format!("Set storage cap for '{}' to {label}", ov.group.name),
                    false,
                );
            }
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_submit_new_space(&mut self, cx: &mut Context<Self>) {
        let raw = self.input_space.trim().to_string();
        if raw.is_empty() {
            self.set_toast("Enter a space name first", true);
            cx.notify();
            return;
        }
        let target_gid = if self.new_space_vis == StorageVisibility::LocalOnly {
            None
        } else {
            self.new_space_group_id.clone()
        };
        let hive_label = target_gid
            .as_deref()
            .and_then(|gid| self.groups.iter().find(|g| g.group.id == gid))
            .map(|g| g.group.name.clone());
        match self
            .core
            .create_bucket_with_visibility(&raw, self.new_space_vis, target_gid.as_deref())
        {
            Ok(name) => {
                self.selected_bucket = name.clone();
                self.current_prefix.clear();
                self.active_tab = NavTab::Buckets;
                self.input_space.clear();
                self.show_new_space = false;
                self.active_input = ActiveInput::None;
                let where_msg = hive_label
                    .map(|h| format!("in Hive '{h}'"))
                    .unwrap_or_else(|| "on This Mac only".to_string());
                self.set_toast(format!("Created '{name}' {where_msg}"), false);
            }
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_set_scope(&mut self, scope: StorageVisibility, cx: &mut Context<Self>) {
        self.active_scope = scope;
        self.current_prefix.clear();
        self.selected_preview_key = None;
        self.selected_preview = None;
        let label = match scope {
            StorageVisibility::Common => "Shared Drive",
            StorageVisibility::PrivateVault => "Private Lockbox",
            StorageVisibility::LocalOnly => "This Mac",
        };
        if self.is_pollinator_preview() && scope != StorageVisibility::Common {
            self.set_toast(
                "Guest mode: Private and local files are hidden.",
                true,
            );
        } else {
            self.set_toast(format!("Opened {label}"), false);
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_toggle_pollinator_preview(&mut self, cx: &mut Context<Self>) {
        if self.active_pollinator_pass.is_some() {
            self.active_pollinator_pass = None;
            self.set_toast("Returned to member view — full access to Common, Private & Local", false);
        } else {
            let pass_id = self
                .pollinators
                .iter()
                .find(|p| !p.revoked)
                .map(|p| p.pass_id.clone())
                .or_else(|| {
                    self.core
                        .issue_pollinator_pass("Guest Preview")
                        .ok()
                        .map(|p| p.pass_id)
                });
            if let Some(pid) = pass_id {
                self.active_pollinator_pass = Some(pid.clone());
                self.active_scope = StorageVisibility::Common;
                self.active_tab = NavTab::Buckets;
                self.set_toast(
                    format!("Previewing as Pollinator ({pid}) — Private & Local files are now hidden!"),
                    false,
                );
            }
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_preview_specific_pollinator(&mut self, pass_id: &str, cx: &mut Context<Self>) {
        self.active_pollinator_pass = Some(pass_id.to_string());
        self.active_scope = StorageVisibility::Common;
        self.active_tab = NavTab::Buckets;
        self.set_toast(
            format!("Previewing as Pollinator ({pass_id}) — only Common files visible!"),
            false,
        );
        self.refresh();
        cx.notify();
    }

    pub fn action_submit_pollinator_pass(&mut self, cx: &mut Context<Self>) {
        let name = self.input_pollinator_name.trim().to_string();
        if name.is_empty() {
            self.set_toast("Enter a visitor name (e.g. Alex) first", true);
            cx.notify();
            return;
        }
        match self.core.issue_pollinator_pass(&name) {
            Ok(pass) => {
                let base = self.p2p_status.lan_web_ui_url.trim_end_matches('/');
                let link = format!("{base}?pass={}", pass.pass_id);
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                self.input_pollinator_name.clear();
                self.active_input = ActiveInput::None;
                self.set_toast(
                    format!(
                        "Issued Pollinator Pass '{}' for {} & copied guest URL!",
                        pass.pass_id, pass.guest_name
                    ),
                    false,
                );
            }
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_revoke_pollinator(&mut self, pass_id: &str, cx: &mut Context<Self>) {
        match self.core.revoke_pollinator_pass(pass_id) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_youth_migration(&mut self, cx: &mut Context<Self>) {
        let rx = self.core.spawn_youth_migration();
        self.set_toast("Migrating shards off aging hardware -> newer high-weight devices...", false);
        cx.notify();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn action_hot_add_fresh_mac(&mut self, cx: &mut Context<Self>) {
        match self.core.hot_add_fresh_mac() {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_submit_group_form(&mut self, cx: &mut Context<Self>) -> bool {
        let name = self.input_group_name.trim().to_string();
        let pass = self.input_group_pass.trim().to_string();
        let peer = self.input_group_peer.trim().to_string();
        match self.group_form_mode {
            GroupFormMode::Create => {
                if name.is_empty() {
                    self.set_toast("Enter a Group Name to create", true);
                    cx.notify();
                    return false;
                }
                let pass_opt = if pass.is_empty() { None } else { Some(pass.as_str()) };
                let ok = match self.core.create_group_with_passphrase(&name, pass_opt) {
                    Ok(ov) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(ov.magnet_uri.clone()));
                        self.input_group_name.clear();
                        self.input_group_pass.clear();
                        self.active_input = ActiveInput::None;
                        self.set_toast(
                            format!(
                                "Created group '{}' and copied invite link",
                                ov.group.name
                            ),
                            false,
                        );
                        true
                    }
                    Err(e) => {
                        self.set_toast(e, true);
                        false
                    }
                };
                self.refresh();
                cx.notify();
                ok
            }
            GroupFormMode::JoinPassphrase => {
                if name.starts_with("s3fly://join?")
                    || name.starts_with("s3hive://join?")
                    || name.starts_with("magnet:?")
                {
                    let normalized = if name.starts_with("s3hive://") {
                        name.replacen("s3hive://", "s3fly://", 1)
                    } else {
                        name
                    };
                    let rx = self.core.spawn_join_group_magnet(normalized);
                    self.input_group_name.clear();
                    self.input_group_pass.clear();
                    self.input_group_peer.clear();
                    self.active_input = ActiveInput::None;
                    self.set_toast("Connecting via pasted invite link...", false);
                    cx.notify();
                    let entity = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if let Ok(res) = rx.await {
                            let _ = entity.update(cx, |this, cx| {
                                match res {
                                    Ok(msg) => this.set_toast(msg, false),
                                    Err(e) => this.set_toast(e, true),
                                }
                                this.refresh();
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                    return true;
                }
                if name.is_empty() || pass.is_empty() {
                    self.set_toast(
                        "Enter Group Name + Password, or paste an s3fly://join?... link",
                        true,
                    );
                    cx.notify();
                    return false;
                }
                let peer_opt = if peer.is_empty() { None } else { Some(peer) };
                let rx = self.core.spawn_join_group_passphrase(name, pass, peer_opt);
                self.input_group_name.clear();
                self.input_group_pass.clear();
                self.input_group_peer.clear();
                self.active_input = ActiveInput::None;
                self.set_toast("Joining Swarm Group via iroh NAT-P2P / LAN...", false);
                cx.notify();
                let entity = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    if let Ok(res) = rx.await {
                        let _ = entity.update(cx, |this, cx| {
                            match res {
                                Ok(msg) => this.set_toast(msg, false),
                                Err(e) => this.set_toast(e, true),
                            }
                            this.refresh();
                            cx.notify();
                        });
                    }
                })
                .detach();
                true
            }
        }
    }

    pub fn action_submit_vault_recover(&mut self, cx: &mut Context<Self>) {
        let phrase = self.input_vault_phrase.trim().to_string();
        if phrase.len() < 8 {
            self.set_toast(
                "Paste an s3fly://identity?... pairing link or your 16-word recovery phrase",
                true,
            );
            cx.notify();
            return;
        }
        match self.core.recover_vault(&phrase) {
            Ok(report) => {
                self.input_vault_phrase.clear();
                self.active_input = ActiveInput::None;
                let extra = if report.migrated_private_files > 0 {
                    format!(
                        " · migrated {} private file(s) with zero data loss",
                        report.migrated_private_files
                    )
                } else {
                    String::new()
                };
                self.set_toast(
                    format!(
                        "Linked to User '{}' ({}){extra}",
                        report.vault.display_name, report.vault.owner_id
                    ),
                    false,
                );
            }
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub fn action_submit_web_passcode(&mut self, cx: &mut Context<Self>) {
        let code = self.input_web_passcode.trim().to_string();
        if code.is_empty() {
            self.core.set_web_passcode(None);
            self.set_toast("Removed optional LAN Web UI passcode", false);
        } else {
            self.core.set_web_passcode(Some(&code));
            self.set_toast("LAN / iPhone Web UI passcode enabled", false);
        }
        self.input_web_passcode.clear();
        self.active_input = ActiveInput::None;
        self.refresh();
        cx.notify();
    }

    pub fn action_clear_web_passcode(&mut self, cx: &mut Context<Self>) {
        self.core.set_web_passcode(None);
        self.input_web_passcode.clear();
        self.set_toast("Removed LAN Web UI passcode", false);
        self.refresh();
        cx.notify();
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast_message = msg.into();
        self.toast_is_error = is_error;
        if !is_error {
            self.trigger_hive_burst();
        }
    }

    pub fn trigger_hive_burst(&mut self) {
        self.burst_until = Some(Instant::now() + Duration::from_millis(3500));
    }

    pub fn anim_time(&self) -> f32 {
        self.anim_start.elapsed().as_secs_f32()
    }

    pub fn burst_intensity(&self) -> f32 {
        if self.core.active_transfer().is_some() {
            return 0.85;
        }
        if self.core.active_syncs().iter().any(|s| s.stage != "synced") {
            return 0.72;
        }
        match self.burst_until {
            Some(until) => {
                let now = Instant::now();
                if until > now {
                    (until.duration_since(now).as_secs_f32() / 3.5).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            None => 0.0,
        }
    }

    pub fn active_topology_group(&self) -> Option<&GroupOverview> {
        self.selected_topology_group_id
            .as_deref()
            .and_then(|id| self.groups.iter().find(|g| g.group.id == id))
            .or_else(|| self.groups.first())
    }

    pub fn topology_nodes(&self) -> Vec<NodeInfo> {
        let Some(ov) = self.active_topology_group() else {
            return self.nodes.clone();
        };
        let local_id = &self.status.local_node_id;
        let mut out: Vec<NodeInfo> = ov
            .group
            .devices
            .values()
            .map(|dev| {
                if let Some(existing) = self.nodes.iter().find(|n| n.id == dev.device_id) {
                    let mut cloned = existing.clone();
                    if !dev.online {
                        cloned.state = NodeState::Dead;
                    }
                    return cloned;
                }
                let mut node = NodeInfo::new(
                    dev.device_id.clone(),
                    dev.addr.clone(),
                    if dev.transport.is_empty() {
                        "hive".to_string()
                    } else {
                        dev.transport.clone()
                    },
                );
                node.state = if dev.online {
                    NodeState::Alive
                } else {
                    NodeState::Dead
                };
                node.shard_count = dev.have_pieces.len();
                node.bytes_stored = dev.uploaded_bytes.saturating_add(dev.downloaded_bytes);
                node.device_profile = dev.device_profile.clone();
                if node.device_profile.model_name.trim().is_empty() && !dev.device_name.is_empty() {
                    node.device_profile.model_name = dev.device_name.clone();
                }
                node.iroh_node_id = dev.iroh_node_id.clone();
                node.is_virtual = false;
                node.pheromone_score = if dev.online { 0.92 } else { 0.10 };
                node.trust_score = 1.0;
                node.joined_at = dev.joined_at;
                node.last_heartbeat = dev.last_seen;
                node
            })
            .collect();

        for n in &self.nodes {
            if !out.iter().any(|existing| existing.id == n.id) {
                out.push(n.clone());
            }
        }

        out.sort_by(|a, b| {
            let a_local = a.id == *local_id;
            let b_local = b.id == *local_id;
            b_local
                .cmp(&a_local)
                .then_with(|| (b.state == NodeState::Alive).cmp(&(a.state == NodeState::Alive)))
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub fn hive_cells(&self) -> Vec<HiveCellSnapshot> {
        let nodes = self.topology_nodes();
        HiveCellSnapshot::from_nodes(&nodes, &self.status.local_node_id)
    }

    // =========================================================================
    // Non-Blocking File & Transfer Actions
    // =========================================================================

    pub(crate) fn action_pick_and_upload_files(&mut self, cx: &mut Context<Self>) {
        let bucket = self.selected_bucket.clone();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(SharedString::from(format!("Upload to {bucket}"))),
        });
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    this.action_upload_paths(paths, cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_upload_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let bucket = self.selected_bucket.clone();
        let prefix = self.current_prefix.clone();
        let scope = self.active_scope;
        let viewer = self.current_viewer();
        if viewer.role.is_pollinator() && scope != StorageVisibility::Common {
            self.set_toast("Pollinator visitors can only upload into Common shared spaces!", true);
            cx.notify();
            return;
        }
        let rx = self
            .core
            .spawn_upload_local_paths(bucket, prefix, paths, scope, viewer, self.is_tech());
        self.set_toast(
            format!(
                "Uploading into {} — hive bees distributing shards...",
                scope.short_label()
            ),
            false,
        );
        cx.notify();

        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(result) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match result {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_download_object(
        &mut self,
        bucket: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        let suggested = key.rsplit('/').next().unwrap_or(key).to_string();
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Downloads"))
            .unwrap_or_else(|_| PathBuf::from("."));

        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        let b = bucket.to_string();
        let k = key.to_string();
        let entity = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(dest))) = rx.await {
                let done_rx = entity
                    .update(cx, |this, cx| {
                        let rx = this.core.spawn_download_object(b.clone(), k.clone(), dest);
                        this.set_toast(format!("Downloading '{k}' in background..."), false);
                        cx.notify();
                        rx
                    })
                    .ok();

                if let Some(done_rx) = done_rx {
                    if let Ok(res) = done_rx.await {
                        let _ = entity.update(cx, |this, cx| {
                            match res {
                                Ok(msg) => this.set_toast(msg, false),
                                Err(e) => this.set_toast(e, true),
                            }
                            this.refresh();
                            cx.notify();
                        });
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn action_copy_presign(
        &mut self,
        bucket: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if self.active_scope != StorageVisibility::Common {
            self.set_toast(
                "Only Shared Drive files can be shared externally (Private Lockbox and Local files stay on your devices)",
                true,
            );
            cx.notify();
            return;
        }
        let (download_url, preview_url) = self.core.presign_object_links(bucket, key);
        let (hive_name, hive_invite_uri) = match self.core.hive_share_context(bucket) {
            Some((name, uri)) => (Some(name), Some(uri)),
            None => (None, None),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(download_url.clone()));
        let msg = if let Some(ref hn) = hive_name {
            format!("Copied 5-min Wi-Fi download link for '{key}' (or copy Hive invite for '{hn}')")
        } else {
            format!("Copied 5-min Wi-Fi download link for '{key}'")
        };
        self.share_link = Some(ActiveShareLink {
            key: key.to_string(),
            download_url,
            preview_url,
            hive_name,
            hive_invite_uri,
        });
        self.set_toast(msg, false);
        cx.notify();
    }

    pub(crate) fn action_sync_all_groups(&mut self, cx: &mut Context<Self>) {
        if self.is_syncing_all {
            return;
        }
        self.is_syncing_all = true;
        self.set_toast("Syncing all Hives across Wi-Fi & 5G+ P2P...", false);
        cx.notify();
        let rx = self.core.spawn_sync_all_groups();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    this.is_syncing_all = false;
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_copy_text(
        &mut self,
        text: String,
        feedback: &str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_toast(feedback, false);
        cx.notify();
    }

    pub(crate) fn action_upload_demo(&mut self, bucket: &str, cx: &mut Context<Self>) {
        let viewer = self.current_viewer();
        let rx = self
            .core
            .spawn_upload_demo(bucket.to_string(), self.active_scope, viewer);
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_verify_object(&mut self, bucket: &str, key: &str, cx: &mut Context<Self>) {
        let rx = self
            .core
            .spawn_verify_object(bucket.to_string(), key.to_string());
        self.set_toast(format!("Verifying '{key}' across hive shards..."), false);
        cx.notify();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_request_or_confirm_delete(
        &mut self,
        bucket: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending_delete
            .as_ref()
            .is_some_and(|(b, k)| b == bucket && k == key)
        {
            self.action_delete_object(bucket, key, cx);
        } else {
            self.pending_delete = Some((bucket.to_string(), key.to_string()));
            self.set_toast(format!("Click 'Confirm' to permanently delete '{key}'"), true);
            cx.notify();
        }
    }

    pub(crate) fn action_delete_object(&mut self, bucket: &str, key: &str, cx: &mut Context<Self>) {
        self.pending_delete = None;
        if self.selected_preview_key.as_deref() == Some(key) {
            self.selected_preview_key = None;
            self.selected_preview = None;
        }
        match self.core.delete_object(bucket, key) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_pick_and_add_sync_folder(&mut self, cx: &mut Context<Self>) {
        let bucket = self.selected_bucket.clone();
        let scope = if self.active_scope == StorageVisibility::LocalOnly {
            StorageVisibility::Common
        } else {
            self.active_scope
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(format!("Choose folder to sync with {bucket}"))),
        });
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = entity.update(cx, |this, cx| {
                        match this.core.add_sync_folder(path, &bucket, scope) {
                            Ok(rule) => {
                                let rid = rule.id.clone();
                                this.set_toast(
                                    format!("Added sync folder '{}'", rule.local_path.display()),
                                    false,
                                );
                                this.refresh();
                                this.action_run_sync_folder(rid, cx);
                            }
                            Err(e) => {
                                this.set_toast(e, true);
                                cx.notify();
                            }
                        }
                    });
                }
            }
        })
        .detach();
    }

    pub(crate) fn action_toggle_sync_folder(
        &mut self,
        rule_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        match self.core.toggle_sync_folder(rule_id, enabled) {
            Ok(rule) => self.set_toast(
                if rule.enabled {
                    "Resumed folder sync".to_string()
                } else {
                    "Paused folder sync".to_string()
                },
                false,
            ),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_run_sync_folder(&mut self, rule_id: String, cx: &mut Context<Self>) {
        let rx = self.core.spawn_sync_folder(rule_id);
        self.set_toast("Syncing folder with Hive...", false);
        cx.notify();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_remove_sync_folder(&mut self, rule_id: &str, cx: &mut Context<Self>) {
        match self.core.remove_sync_folder(rule_id) {
            Ok(()) => self.set_toast("Removed sync folder rule (local files untouched)", false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_toggle_versioning(&mut self, bucket: &str, cx: &mut Context<Self>) {
        match self.core.toggle_versioning(bucket) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_toggle_encryption(&mut self, bucket: &str, cx: &mut Context<Self>) {
        match self.core.toggle_encryption(bucket) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_toggle_node(
        &mut self,
        node_id: &str,
        current: NodeState,
        cx: &mut Context<Self>,
    ) {
        match self.core.toggle_node_state(node_id, current) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_revive_all_and_heal(&mut self, cx: &mut Context<Self>) {
        match self.core.revive_all_offline_nodes() {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        self.action_heal_swarm(cx);
    }

    pub(crate) fn action_inject_bit_rot(&mut self, cx: &mut Context<Self>) {
        match self.core.inject_bit_rot() {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(e, true),
        }
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_heal_swarm(&mut self, cx: &mut Context<Self>) {
        let rx = self.core.spawn_heal_swarm(self.is_tech());
        self.set_toast("Running hive health & self-repair sweep...", false);
        cx.notify();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_evolve_cortex(&mut self, cx: &mut Context<Self>) {
        let msg = self.core.evolve_cortex();
        self.set_toast(msg, false);
        self.refresh();
        cx.notify();
    }

    pub(crate) fn action_simulate_ransomware(&mut self, bucket: &str, cx: &mut Context<Self>) {
        let msg = self.core.simulate_ransomware_burst(bucket);
        self.set_toast(msg, false);
        self.refresh();
        cx.notify();
    }

    // =========================================================================
    // BitTorrent Swarm Group Actions
    // =========================================================================

    pub(crate) fn action_join_group_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let clip_text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let trimmed = clip_text.trim().to_string();
        if !trimmed.starts_with("s3fly://join?") && !trimmed.starts_with("magnet:?") {
            self.set_toast(
                "Copy a 's3fly://join?...' group invite link from another device first, then click Join",
                true,
            );
            cx.notify();
            return;
        }
        let rx = self.core.spawn_join_group_magnet(trimmed);
        self.set_toast("Connecting to group peers & pulling BitTorrent metadata...", false);
        cx.notify();
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn action_sync_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let rx = self.core.spawn_sync_group(group_id.to_string());
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(res) = rx.await {
                let _ = entity.update(cx, |this, cx| {
                    match res {
                        Ok(msg) => this.set_toast(msg, false),
                        Err(e) => this.set_toast(e, true),
                    }
                    this.refresh();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // =========================================================================
    // Apple HIG Daylight Top Bar & macOS Finder Sidebar (Everyday Mode)
    // =========================================================================

    fn render_everyday_top_chrome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Quiet Apple-style 3-way view segmented control
        let mut mode_seg = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded_full()
            .bg(rgb(LIGHT_WELL))
            .flex_shrink_0();
        for (m, lbl, id) in [
            (UserMode::Everyday, "Everyday", "ev-seg-everyday"),
            (UserMode::Simple, "Standard", "ev-seg-standard"),
            (UserMode::Tech, "Pro", "ev-seg-pro"),
        ] {
            let act = self.mode == m;
            mode_seg = mode_seg.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .px(px(11.0))
                    .py(px(5.0))
                    .rounded_full()
                    .bg(if act {
                        rgb(LIGHT_CARD)
                    } else {
                        rgb(LIGHT_WELL)
                    })
                    .hover(|s| s.text_color(rgb(LIGHT_INK_PRIMARY)))
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(if act {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if act {
                        LIGHT_INK_PRIMARY
                    } else {
                        LIGHT_INK_MUTED
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_mode(m, cx);
                    }))
                    .child(lbl),
            );
        }

        // Centered responsive Apple/Google Spotlight Search Pill
        let spotlight = div()
            .id("ev-spotlight-search")
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .max_w(px(360.0))
            .px_4()
            .py(px(8.0))
            .rounded_full()
            .bg(rgb(LIGHT_WELL))
            .hover(|s| s.bg(rgb(LIGHT_HOVER)).border_color(rgba(LIGHT_RIM)))
            .border_1()
            .border_color(rgba(0x00000000))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .on_click(cx.listener(|this, _, window, cx| {
                this.action_open_search(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(LIGHT_INK_MUTED))
                    .child("Search files, photos, and folders…"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .bg(rgb(LIGHT_CARD))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .text_xs()
                    .text_color(rgb(LIGHT_INK_MUTED))
                    .child("⌘K"),
            );

        let right = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .child(
                div()
                    .id("ev-top-sync")
                    .cursor_pointer()
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded_full()
                    .bg(rgb(LIGHT_WELL))
                    .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(rgb(if self.is_syncing_all {
                        APPLE_BLUE
                    } else {
                        LIGHT_INK_PRIMARY
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_sync_all_groups(cx);
                    }))
                    .child(if self.is_syncing_all {
                        "Syncing..."
                    } else {
                        "Sync"
                    }),
            )
            .child(mode_seg)
            .child(
                div()
                    .id("ev-top-upload")
                    .cursor_pointer()
                    .px(px(16.0))
                    .py(px(7.0))
                    .rounded_full()
                    .bg(rgb(APPLE_BLUE))
                    .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(rgb(0xffffff))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_pick_and_upload_files(cx);
                    }))
                    .child("+ Upload"),
            );

        div()
            .w_full()
            .h(px(58.0))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(LIGHT_SIDEBAR))
            .border_b_1()
            .border_color(rgba(LIGHT_RIM_SUBTLE))
            .pl(px(82.0)) // Clearance for macOS traffic lights
            .pr_5()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(render_3d_hive_cube(self.anim_time()))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(LIGHT_INK_PRIMARY))
                            .child("S3-Hive"),
                    ),
            )
            .child(spotlight)
            .child(right)
    }

    fn render_everyday_left_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let viewer = self.current_viewer();
        let common_cnt = self.browse.as_ref().map(|b| b.common_count).unwrap_or(0);
        let priv_cnt = self.browse.as_ref().map(|b| b.private_count).unwrap_or(0);
        let local_cnt = self.browse.as_ref().map(|b| b.local_count).unwrap_or(0);

        let nav_item = |id: &'static str,
                        label: &'static str,
                        count_str: Option<String>,
                        active: bool,
                        accent_rgb: u32| {
            let mut row = div()
                .id(id)
                .cursor_pointer()
                .w_full()
                .px_3()
                .py(px(8.0))
                .rounded(px(10.0))
                .bg(if active {
                    rgba(APPLE_BLUE_TINT)
                } else {
                    rgba(0x00000000)
                })
                .hover(|s| {
                    if active {
                        s.bg(rgba(APPLE_BLUE_TINT))
                    } else {
                        s.bg(rgb(LIGHT_WELL))
                    }
                })
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(rgb(if active { APPLE_BLUE } else { accent_rgb })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(if active {
                                    APPLE_BLUE
                                } else {
                                    LIGHT_INK_PRIMARY
                                }))
                                .child(label),
                        ),
                );
            if let Some(c) = count_str {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(if active {
                            APPLE_BLUE
                        } else {
                            LIGHT_INK_MUTED
                        }))
                        .child(c),
                );
            }
            row
        };

        let mut primary_nav = div().w_full().flex().flex_col().gap(px(2.0));
        if !self.is_pollinator_preview() {
            primary_nav = primary_nav
                .child(
                    nav_item(
                        "ev-nav-shared",
                        "Shared Drive",
                        Some(format!("{common_cnt}")),
                        self.active_tab == NavTab::Buckets
                            && self.active_scope == StorageVisibility::Common,
                        APPLE_GREEN_DOT,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Buckets;
                        this.action_set_scope(StorageVisibility::Common, cx);
                    })),
                )
                .child(
                    nav_item(
                        "ev-nav-private",
                        "Private Lockbox",
                        Some(format!("{priv_cnt}")),
                        self.active_tab == NavTab::Buckets
                            && self.active_scope == StorageVisibility::PrivateVault,
                        APPLE_VIOLET,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Buckets;
                        this.action_set_scope(StorageVisibility::PrivateVault, cx);
                    })),
                )
                .child(
                    nav_item(
                        "ev-nav-local",
                        "This Mac",
                        Some(format!("{local_cnt}")),
                        self.active_tab == NavTab::Buckets
                            && self.active_scope == StorageVisibility::LocalOnly,
                        APPLE_CYAN,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Buckets;
                        this.action_set_scope(StorageVisibility::LocalOnly, cx);
                    })),
                )
                .child(
                    nav_item(
                        "ev-nav-sharing",
                        "Family & Sharing",
                        None,
                        self.active_tab == NavTab::Groups,
                        APPLE_AMBER_DOT,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Groups;
                        this.refresh();
                        cx.notify();
                    })),
                )
                .child(
                    nav_item(
                        "ev-nav-safety",
                        "Backup & Safety",
                        None,
                        self.active_tab == NavTab::Settings,
                        APPLE_GREEN_DOT,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Settings;
                        this.refresh();
                        cx.notify();
                    })),
                );
        }

        // Clean Title-Case Spaces list
        // Unified HIVES & SPACES tree (no confusing separate bucket vs. hive lists!)
        let mut spaces_list = div().w_full().flex().flex_col().gap(px(6.0));
        let mut rendered_buckets: std::collections::HashSet<String> =
            std::collections::HashSet::new();

        for (gidx, ov) in self.groups.iter().enumerate() {
            let gid_add = ov.group.id.clone();
            let gid_click = ov.group.id.clone();
            let hive_active =
                self.selected_topology_group_id.as_deref() == Some(ov.group.id.as_str());
            let dev_count = ov.group.devices.len();
            let mut grp_col = div().w_full().flex().flex_col().gap(px(2.0)).child(
                div()
                    .w_full()
                    .px_2()
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .bg(if hive_active {
                        rgba(APPLE_AMBER_TINT)
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-hive-hdr-{gidx}")))
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_select_hive(&gid_click, cx);
                            }))
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(if hive_active {
                                        APPLE_AMBER
                                    } else {
                                        APPLE_AMBER_DOT
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if hive_active {
                                        APPLE_AMBER
                                    } else {
                                        LIGHT_INK_PRIMARY
                                    }))
                                    .child(ov.group.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_MUTED))
                                    .child(format!("{dev_count}d")),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-hive-plus-{gidx}")))
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(5.0))
                            .hover(|s| s.bg(rgb(LIGHT_WELL)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(APPLE_BLUE))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.action_open_new_space_in_hive(Some(gid_add.clone()), window, cx);
                            }))
                            .child("+"),
                    ),
            );

            for (bidx, bname_ref) in ov.group.buckets.iter().enumerate() {
                rendered_buckets.insert(bname_ref.clone());
                let active =
                    self.active_tab == NavTab::Buckets && self.selected_bucket == *bname_ref;
                let bname = bname_ref.clone();
                let pretty = humanize_space_name(bname_ref);
                let count = self.core.object_count_for_viewer(bname_ref, &viewer);
                grp_col = grp_col.child(
                    div()
                        .id(SharedString::from(format!("ev-hsp-{gidx}-{bidx}")))
                        .cursor_pointer()
                        .w_full()
                        .pl(px(22.0))
                        .pr_3()
                        .py(px(6.0))
                        .rounded(px(9.0))
                        .bg(if active {
                            rgb(LIGHT_WELL)
                        } else {
                            rgb(LIGHT_SIDEBAR)
                        })
                        .hover(|s| s.bg(rgb(LIGHT_WELL)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_bucket(&bname, "", cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if active {
                                    LIGHT_INK_PRIMARY
                                } else {
                                    LIGHT_INK_SECONDARY
                                }))
                                .child(pretty),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child(format!("{count}")),
                        ),
                );
            }
            spaces_list = spaces_list.child(grp_col);
        }

        // Any local/unattached spaces cleanly grouped at the bottom
        let local_only_buckets: Vec<&BucketConfig> = self
            .buckets
            .iter()
            .filter(|b| !rendered_buckets.contains(&b.name))
            .collect();
        if !local_only_buckets.is_empty() {
            let mut loc_col = div().w_full().flex().flex_col().gap(px(2.0)).child(
                div()
                    .w_full()
                    .px_2()
                    .pt_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(LIGHT_INK_MUTED))
                    .child("THIS MAC ONLY"),
            );
            for (idx, b) in local_only_buckets.iter().enumerate() {
                let active = self.active_tab == NavTab::Buckets && self.selected_bucket == b.name;
                let bname = b.name.clone();
                let pretty = humanize_space_name(&b.name);
                let count = self.core.object_count_for_viewer(&b.name, &viewer);
                loc_col = loc_col.child(
                    div()
                        .id(SharedString::from(format!("ev-loc-sp-{idx}")))
                        .cursor_pointer()
                        .w_full()
                        .pl(px(16.0))
                        .pr_3()
                        .py(px(6.0))
                        .rounded(px(9.0))
                        .bg(if active {
                            rgb(LIGHT_WELL)
                        } else {
                            rgb(LIGHT_SIDEBAR)
                        })
                        .hover(|s| s.bg(rgb(LIGHT_WELL)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_bucket(&bname, "", cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if active {
                                    LIGHT_INK_PRIMARY
                                } else {
                                    LIGHT_INK_SECONDARY
                                }))
                                .child(pretty),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child(format!("{count}")),
                        ),
                );
            }
            spaces_list = spaces_list.child(loc_col);
        }

        // Bottom Apple Protection Pill
        let offline = self.status.total_nodes.saturating_sub(self.status.alive_nodes);
        let healthy = offline == 0 && self.status.alive_nodes > 0;
        let bottom_pill = div()
            .id("ev-rail-protection")
            .cursor_pointer()
            .m_3()
            .p_3()
            .rounded(px(14.0))
            .bg(rgb(LIGHT_CARD))
            .hover(|s| s.bg(rgb(LIGHT_HOVER)))
            .border_1()
            .border_color(rgba(LIGHT_RIM_SUBTLE))
            .shadow(light_card_shadows())
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .flex_shrink_0()
            .on_click(cx.listener(|this, _, _, cx| {
                this.active_tab = NavTab::Settings;
                this.refresh();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(9.0))
                    .flex_shrink_0()
                    .bg(rgba(if healthy {
                        APPLE_GREEN_TINT
                    } else {
                        APPLE_AMBER_TINT
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(if healthy { APPLE_GREEN } else { APPLE_AMBER }))
                    .child(if healthy { "✓" } else { "!" }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(LIGHT_INK_PRIMARY))
                            .child(if healthy {
                                "All Files Protected"
                            } else {
                                "Devices Offline"
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_MUTED))
                            .child(format!(
                                "{} device{} online",
                                self.status.alive_nodes,
                                if self.status.alive_nodes == 1 { "" } else { "s" }
                            )),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .justify_between()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(LIGHT_SIDEBAR))
            .border_r_1()
            .border_color(rgba(LIGHT_RIM_SUBTLE))
            .child(
                div()
                    .id("ev-left-rail-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .gap_4()
                    .child(primary_nav)
                    .child(div().w_full().h(px(1.0)).bg(rgba(LIGHT_RIM_SUBTLE)))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .gap_1()
                            .child(
                                div()
                                    .w_full()
                                    .px_2()
                                    .pb_1()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(LIGHT_INK_MUTED))
                                            .child("HIVES & SPACES"),
                                    )
                                    .child(
                                        div()
                                            .id("ev-rail-new-space")
                                            .cursor_pointer()
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded(px(6.0))
                                            .hover(|s| s.bg(rgb(LIGHT_WELL)))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(APPLE_BLUE))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.active_tab = NavTab::Buckets;
                                                this.show_new_space = !this.show_new_space;
                                                if this.show_new_space {
                                                    this.focus_input(
                                                        ActiveInput::NewSpace,
                                                        window,
                                                        cx,
                                                    );
                                                } else {
                                                    cx.notify();
                                                }
                                            }))
                                            .child("+ New"),
                                    ),
                            )
                            .child(spaces_list),
                    ),
            )
            .child(bottom_pill)
    }

    // =========================================================================
    // Unified Apple HIG / Linear Top Bar (Standard & Pro Modes — Calm & Balanced)
    // =========================================================================

    fn render_top_chrome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Centered responsive Apple Spotlight Search Pill
        let spotlight = div()
            .id("top-search-trigger")
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .max_w(px(340.0))
            .px_4()
            .py(px(7.0))
            .rounded_full()
            .bg(rgb(SURFACE_WELL))
            .hover(|s| s.bg(rgb(SURFACE_ELEVATED)).border_color(rgba(RIM_MEDIUM)))
            .border_1()
            .border_color(rgba(0x00000000))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .on_click(cx.listener(|this, _, window, cx| {
                this.action_open_search(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(INK_MUTED))
                    .child("Search files, spaces, or hives..."),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .bg(rgb(SURFACE_CARD))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .text_xs()
                    .text_color(rgb(INK_MUTED))
                    .child("⌘K"),
            );

        // Clean 3-Way Segmented Mode Switcher (Everyday | Standard | Pro)
        let mut mode_seg = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded_full()
            .bg(rgb(SURFACE_WELL))
            .flex_shrink_0();
        for (m, lbl, id) in [
            (UserMode::Everyday, "Everyday", "seg-mode-everyday"),
            (UserMode::Simple, "Standard", "seg-mode-standard"),
            (UserMode::Tech, "Pro", "seg-mode-pro"),
        ] {
            let act = self.mode == m;
            mode_seg = mode_seg.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .px(px(11.0))
                    .py(px(5.0))
                    .rounded_full()
                    .bg(if act {
                        rgb(SURFACE_CARD)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| s.text_color(rgb(INK_PRIMARY)))
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(if act {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if act { INK_PRIMARY } else { INK_MUTED }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_mode(m, cx);
                    }))
                    .child(lbl),
            );
        }

        // Right cluster: Sync + Quiet Web UI + Optional Guest indicator + Mode Switcher + Primary CTA
        let mut right = div().flex().flex_row().items_center().gap_2().flex_shrink_0();

        right = right
            .child(
                div()
                    .id("top-sync-all")
                    .cursor_pointer()
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded_full()
                    .bg(rgb(SURFACE_WELL))
                    .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if self.is_syncing_all {
                        ACCENT_BLUE
                    } else {
                        INK_PRIMARY
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_sync_all_groups(cx);
                    }))
                    .child(if self.is_syncing_all {
                        "Syncing..."
                    } else {
                        "Sync"
                    }),
            )
            .child(
                div()
                    .id("top-open-web-ui")
                    .cursor_pointer()
                    .px(px(11.0))
                    .py(px(6.0))
                    .rounded_full()
                    .bg(rgb(SURFACE_WELL))
                    .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK_SECONDARY))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_open_web_ui(cx);
                    }))
                    .child("Web"),
            );

        if self.is_pollinator_preview() {
            right = right.child(
                div()
                    .id("top-pollinator-pill")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_toggle_pollinator_preview(cx);
                    }))
                    .child(soft_chip("Guest View · Exit", TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN)),
            );
        }

        right = right.child(mode_seg);

        match self.active_tab {
            NavTab::Buckets => {
                right = right.child(
                    div()
                        .id("top-upload-cta")
                        .cursor_pointer()
                        .px(px(15.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.action_pick_and_upload_files(cx);
                        }))
                        .child("+ Upload"),
                );
            }
            NavTab::Groups => {
                right = right.child(
                    div()
                        .id("top-new-group-cta")
                        .cursor_pointer()
                        .px(px(15.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_group_composer = !this.show_group_composer;
                            if this.show_group_composer {
                                this.focus_input(ActiveInput::GroupName, window, cx);
                            } else {
                                cx.notify();
                            }
                        }))
                        .child(if self.show_group_composer {
                            "Done"
                        } else {
                            "+ New / Join Hive"
                        }),
                );
            }
            NavTab::Hive => {
                right = right.child(
                    div()
                        .id("top-heal-cta")
                        .cursor_pointer()
                        .px(px(15.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.action_heal_swarm(cx);
                        }))
                        .child("Verify & Heal"),
                );
            }
            NavTab::Cortex => {
                right = right.child(
                    div()
                        .id("top-evolve-cta")
                        .cursor_pointer()
                        .px(px(15.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.action_evolve_cortex(cx);
                        }))
                        .child("Run Optimizer"),
                );
            }
            _ => {
                right = right.child(
                    div()
                        .id("top-upload-fallback")
                        .cursor_pointer()
                        .px(px(15.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.action_pick_and_upload_files(cx);
                        }))
                        .child("+ Upload"),
                );
            }
        }

        div()
            .relative()
            .w_full()
            .h(px(58.0))
            .flex_shrink_0()
            .bg(rgb(SURFACE_RAIL))
            .border_b_1()
            .border_color(rgba(RIM_SUBTLE))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .size_full()
                    .pl(px(82.0)) // Clearance for native macOS traffic lights
                    .pr_5()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(render_3d_hive_cube(self.anim_time()))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("S3-Hive"),
                            ),
                    )
                    .child(spotlight)
                    .child(right),
            )
    }

    // =========================================================================
    // MongoDB Compass × JetBrains Toolbox Left Rail (Spaces, Groups & Alert Card)
    // =========================================================================

    fn render_left_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let viewer = self.current_viewer();
        // Unified HIVES & SPACES tree (no separate S3 Buckets vs Swarm Groups split!)
        let mut unified_tree = div().flex().flex_col().gap(px(8.0));
        let mut seen_buckets: std::collections::HashSet<String> = std::collections::HashSet::new();

        for (gidx, ov) in self.groups.iter().enumerate() {
            let gid_add = ov.group.id.clone();
            let gid_click = ov.group.id.clone();
            let hive_active =
                self.selected_topology_group_id.as_deref() == Some(ov.group.id.as_str());
            let used_lbl = format_bytes(ov.storage.total_local_bytes);
            let mut hive_sec = div().flex().flex_col().gap(px(2.0)).child(
                div()
                    .px_2()
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .bg(if hive_active {
                        rgba(TINT_GOLD_BG)
                    } else {
                        rgba(0x00000000)
                    })
                    .border_1()
                    .border_color(if hive_active {
                        rgba(TINT_GOLD_BD)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("rail-hive-{gidx}")))
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_select_hive(&gid_click, cx);
                            }))
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_HONEY))
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if hive_active {
                                        ACCENT_HONEY
                                    } else {
                                        INK_PRIMARY
                                    }))
                                    .child(ov.group.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(INK_MUTED))
                                    .flex_shrink_0()
                                    .child(format!("{}d · {used_lbl}", ov.group.devices.len())),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("rail-hive-plus-{gidx}")))
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(5.0))
                            .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_BLUE))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.action_open_new_space_in_hive(Some(gid_add.clone()), window, cx);
                            }))
                            .child("+"),
                    ),
            );

            for (bidx, bname_ref) in ov.group.buckets.iter().enumerate() {
                seen_buckets.insert(bname_ref.clone());
                let active =
                    self.active_tab == NavTab::Buckets && self.selected_bucket == *bname_ref;
                let bname = bname_ref.clone();
                let count = self.core.object_count_for_viewer(bname_ref, &viewer);
                let vis = self
                    .buckets
                    .iter()
                    .find(|b| &b.name == bname_ref)
                    .map(|b| b.visibility)
                    .unwrap_or(StorageVisibility::Common);
                hive_sec = hive_sec.child(
                    div()
                        .id(SharedString::from(format!("rail-hsp-{gidx}-{bidx}")))
                        .cursor_pointer()
                        .pl(px(20.0))
                        .pr_3()
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(if active {
                            rgba(TINT_BLUE_BG)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                        .border_1()
                        .border_color(if active {
                            rgba(TINT_BLUE_BD)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_bucket(&bname, "", cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded(px(2.0))
                                        .bg(rgb(match vis {
                                            StorageVisibility::PrivateVault => ACCENT_VIOLET,
                                            StorageVisibility::LocalOnly => INK_MUTED,
                                            StorageVisibility::Common => {
                                                if active { ACCENT_BLUE } else { ACCENT_EMERALD }
                                            }
                                        }))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if active { INK_PRIMARY } else { INK_SECONDARY }))
                                        .child(if self.is_tech() {
                                            bname_ref.clone()
                                        } else {
                                            humanize_space_name(bname_ref)
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_MUTED))
                                .flex_shrink_0()
                                .child(format!("{count}")),
                        ),
                );
            }
            unified_tree = unified_tree.child(hive_sec);
        }

        let unattached: Vec<&BucketConfig> = self
            .buckets
            .iter()
            .filter(|b| !seen_buckets.contains(&b.name))
            .collect();
        if !unattached.is_empty() {
            let mut loc_sec = div().flex().flex_col().gap(px(2.0)).child(
                div()
                    .px_2()
                    .pt_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child("THIS MAC ONLY"),
            );
            for (idx, b) in unattached.iter().enumerate() {
                let active = self.active_tab == NavTab::Buckets && self.selected_bucket == b.name;
                let bname = b.name.clone();
                let count = self.core.object_count_for_viewer(&b.name, &viewer);
                loc_sec = loc_sec.child(
                    div()
                        .id(SharedString::from(format!("rail-loc-{idx}")))
                        .cursor_pointer()
                        .pl(px(16.0))
                        .pr_3()
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(if active { rgba(TINT_BLUE_BG) } else { rgba(0x00000000) })
                        .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_bucket(&bname, "", cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(if active { INK_PRIMARY } else { INK_SECONDARY }))
                                .child(if self.is_tech() {
                                    b.name.clone()
                                } else {
                                    humanize_space_name(&b.name)
                                }),
                        )
                        .child(div().text_xs().text_color(rgb(INK_MUTED)).child(format!("{count}"))),
                );
            }
            unified_tree = unified_tree.child(loc_sec);
        }

        // Bottom status card (calm plain English in Everyday; full telemetry in Standard/Pro)
        let ev = self.is_everyday();
        let offline = self.status.total_nodes.saturating_sub(self.status.alive_nodes);
        let eff_nines = if self.status.durability.effective_durability_nines > 0.0 {
            self.status.durability.effective_durability_nines
        } else {
            self.status.durability.durability_nines
        };
        let bottom_card = if ev {
            let warn = offline > 0 || self.status.durability.quorum_warning.is_some();
            div()
                .id("ev-rail-backup-card")
                .cursor_pointer()
                .m_3()
                .p_3()
                .rounded(px(11.0))
                .bg(rgb(SURFACE_CARD))
                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                .border_1()
                .border_color(rgba(RIM_SUBTLE))
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Settings;
                    this.refresh();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(rgb(if warn { ACCENT_HONEY } else { ACCENT_EMERALD })),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child(if warn {
                                    "Backup Attention"
                                } else {
                                    "All Files Backed Up"
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_MUTED))
                                .child(format!(
                                    "Safe across {} device{}",
                                    self.status.alive_nodes,
                                    if self.status.alive_nodes == 1 { "" } else { "s" }
                                )),
                        ),
                )
                .flex_shrink_0()
                .into_any_element()
        } else if offline > 0 {
            div()
                .m_3()
                .p_3()
                .rounded(px(12.0))
                .bg(rgba(TINT_GOLD_BG))
                .border_1()
                .border_color(rgba(TINT_GOLD_BD))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_HONEY))
                        .child(format!("{offline} hive cell(s) offline")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(INK_SECONDARY))
                        .child("Your files remain protected. Restore full redundancy:"),
                )
                .child(
                    div()
                        .id("rail-revive-all")
                        .cursor_pointer()
                        .px_3()
                        .py(px(6.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .flex()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.action_revive_all_and_heal(cx);
                        }))
                        .child("Revive & Heal All"),
                )
                .flex_shrink_0()
                .into_any_element()
        } else {
            div()
                .m_3()
                .p_3()
                .rounded(px(14.0))
                .bg(rgb(SURFACE_CARD))
                .border_1()
                .border_color(rgba(RIM_SUBTLE))
                .shadow(light_card_shadows())
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(ACCENT_EMERALD)))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!(
                                            "{}/{} Online",
                                            self.status.alive_nodes, self.status.total_nodes
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_EMERALD))
                                .child(format!("{eff_nines:.1}×9")),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(if self.p2p_status.iroh_online {
                            ACCENT_CYAN
                        } else {
                            INK_MUTED
                        }))
                        .child(if self.p2p_status.iroh_online {
                            "iroh P2P · Web UI Ready".to_string()
                        } else if self.is_tech() {
                            format!(
                                "{} · {}",
                                self.status.durability.profile.label(),
                                self.core.endpoint_url.trim_start_matches("http://")
                            )
                        } else {
                            "Encrypted · Self-Healing".to_string()
                        }),
                )
                .flex_shrink_0()
                .into_any_element()
        };

        let mut rail_scroll = div()
            .id("left-rail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_4();

        // Clean Apple/Linear Primary Sidebar Navigation (Standard & Pro)
        let rail_nav_btn = |id: &'static str,
                            label: &'static str,
                            dot_rgb: u32,
                            badge: Option<String>,
                            active: bool| {
            let mut row = div()
                .id(id)
                .cursor_pointer()
                .w_full()
                .px_3()
                .py(px(7.5))
                .rounded(px(9.0))
                .bg(if active {
                    rgba(APPLE_BLUE_TINT)
                } else {
                    rgba(0x00000000)
                })
                .hover(|s| {
                    if active {
                        s.bg(rgba(APPLE_BLUE_TINT))
                    } else {
                        s.bg(rgb(SURFACE_WELL))
                    }
                })
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(7.5))
                                .h(px(7.5))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(rgb(if active { ACCENT_BLUE } else { dot_rgb })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(if active { ACCENT_BLUE } else { INK_PRIMARY }))
                                .child(label),
                        ),
                );
            if let Some(b) = badge {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(if active { ACCENT_BLUE } else { INK_MUTED }))
                        .child(b),
                );
            }
            row
        };

        let mut workspace_nav = div()
            .w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(2.0))
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child("WORKSPACE"),
            )
            .child(
                rail_nav_btn(
                    "nav-tab-files",
                    "Files",
                    ACCENT_BLUE,
                    None,
                    self.active_tab == NavTab::Buckets,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Buckets;
                    this.refresh();
                    cx.notify();
                })),
            )
            .child(
                rail_nav_btn(
                    "nav-tab-groups",
                    "Hives & Storage",
                    ACCENT_HONEY,
                    Some(format!("{}", self.groups.len())),
                    self.active_tab == NavTab::Groups,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Groups;
                    this.refresh();
                    cx.notify();
                })),
            )
            .child(
                rail_nav_btn(
                    "nav-tab-hive",
                    if self.is_tech() {
                        "Topology 3D"
                    } else {
                        "Hive Map"
                    },
                    ACCENT_EMERALD,
                    Some(format!("{}", self.status.alive_nodes)),
                    self.active_tab == NavTab::Hive,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Hive;
                    this.refresh();
                    cx.notify();
                })),
            )
            .child(
                rail_nav_btn(
                    "nav-tab-settings",
                    "Backup & Safety",
                    ACCENT_CYAN,
                    None,
                    self.active_tab == NavTab::Settings,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Settings;
                    this.refresh();
                    cx.notify();
                })),
            );

        if !self.is_tech() {
            workspace_nav = workspace_nav.child(
                rail_nav_btn(
                    "nav-tab-lab-std",
                    "Durability Lab",
                    ACCENT_VIOLET,
                    None,
                    self.active_tab == NavTab::Cortex,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Cortex;
                    this.refresh();
                    cx.notify();
                })),
            );
        }

        rail_scroll = rail_scroll.child(workspace_nav);

        if self.is_tech() {
            let eng_nav = div()
                .w_full()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(2.0))
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .child("ENGINEERING"),
                )
                .child(
                    rail_nav_btn(
                        "nav-tab-cortex",
                        "Lab & SLA",
                        ACCENT_VIOLET,
                        None,
                        self.active_tab == NavTab::Cortex,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Cortex;
                        this.refresh();
                        cx.notify();
                    })),
                )
                .child(
                    rail_nav_btn(
                        "nav-tab-immune",
                        "Immune Defense",
                        ACCENT_ROSE,
                        None,
                        self.active_tab == NavTab::Immune,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Immune;
                        this.refresh();
                        cx.notify();
                    })),
                )
                .child(
                    rail_nav_btn(
                        "nav-tab-api",
                        "S3 & CLI API",
                        INK_SECONDARY,
                        None,
                        self.active_tab == NavTab::Api,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = NavTab::Api;
                        this.refresh();
                        cx.notify();
                    })),
                );
            rail_scroll = rail_scroll
                .child(div().w_full().h(px(1.0)).bg(rgba(RIM_SUBTLE)))
                .child(eng_nav);
        }

        rail_scroll = rail_scroll.child(div().w_full().h(px(1.0)).bg(rgba(RIM_SUBTLE)));

        rail_scroll = rail_scroll.child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_MUTED))
                                .child("HIVES & SPACES"),
                        )
                        .child(
                            div()
                                .id("rail-new-space")
                                .cursor_pointer()
                                .px_2()
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_BLUE))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.action_open_new_space_in_hive(
                                        this.new_space_group_id.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("+ Space"),
                        ),
                )
                .child(unified_tree),
        );

        div()
            .flex()
            .flex_col()
            .justify_between()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(SURFACE_RAIL))
            .border_r_1()
            .border_color(rgba(RIM_SUBTLE))
            .child(rail_scroll)
            .child(bottom_card)
    }

    /// Compact non-blocking live transfer & shard burst-sync dock shown across all non-Files views
    /// so drag-and-drop uploads, downloads, and background shard pushes always surface live feedback.
    fn render_global_transfer_dock(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.active_tab == NavTab::Buckets {
            return None;
        }
        let transfer = self.core.active_transfer();
        let in_flight_sync = self
            .core
            .active_syncs()
            .into_iter()
            .find(|s| s.stage != "synced");

        let (title, detail, pct, accent) = if let Some(tp) = transfer {
            (
                tp.title,
                tp.detail,
                tp.fraction.clamp(0.0, 1.0),
                ACCENT_BLUE,
            )
        } else if let Some(sp) = in_flight_sync {
            let stage_lbl = if sp.stage == "rebalancing" {
                "Optimizing durability placement...".to_string()
            } else {
                format!(
                    "Burst-syncing {}/{} shards across Hive",
                    sp.shards_pushed, sp.shards_total
                )
            };
            (
                sp.key,
                stage_lbl,
                f64::from(sp.fraction.clamp(0.0, 1.0)),
                ACCENT_CYAN,
            )
        } else {
            return None;
        };

        Some(
            div()
                .id("global-transfer-dock")
                .cursor_pointer()
                .flex_shrink_0()
                .px_6()
                .py_3()
                .bg(rgb(SURFACE_CARD))
                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                .border_t_1()
                .border_color(rgba(TINT_BLUE_BD))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Buckets;
                    this.refresh();
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("{title} · {detail}")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(accent))
                                        .whitespace_nowrap()
                                        .child(format!("{:.0}%", pct * 100.0)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_MUTED))
                                        .whitespace_nowrap()
                                        .child("View in Files →"),
                                ),
                        ),
                )
                .child(progress_meter(pct, accent))
                .into_any_element(),
        )
    }

    fn render_status_bar(&self) -> impl IntoElement {
        let live_transfer_lbl = if let Some(tp) = self.core.active_transfer() {
            Some(format!("Transfer {:.0}%", tp.fraction.clamp(0.0, 1.0) * 100.0))
        } else {
            let active_cnt = self
                .core
                .active_syncs()
                .iter()
                .filter(|s| s.stage != "synced")
                .count();
            if active_cnt > 0 {
                Some(format!("Syncing {active_cnt} object(s)"))
            } else {
                None
            }
        };

        let mut right_meta = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .flex_shrink_0();
        if let Some(lbl) = live_transfer_lbl {
            right_meta = right_meta.child(soft_chip(lbl, TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE));
        }
        right_meta = right_meta.child(
            div()
                .text_xs()
                .text_color(rgb(INK_MUTED))
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(if self.is_everyday() {
                    format!(
                        "Encrypted & backed up across {} device{}",
                        self.status.alive_nodes,
                        if self.status.alive_nodes == 1 { "" } else { "s" }
                    )
                } else if self.is_tech() {
                    format!(
                        "p99 {:.2}ms  ·  {} heals  ·  Metal 3D",
                        self.status.latency.p99_ms, self.status.total_heals
                    )
                } else {
                    "S3-Hive  ·  Encrypted & Self-Healing".to_string()
                }),
        );

        div()
            .h(px(32.0))
            .flex_shrink_0()
            .px_6()
            .bg(rgb(SURFACE_RAIL))
            .border_t_1()
            .border_color(rgba(RIM_SUBTLE))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(if self.toast_is_error {
                                ACCENT_ROSE
                            } else {
                                ACCENT_EMERALD
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(if self.toast_is_error {
                                ACCENT_ROSE
                            } else {
                                INK_SECONDARY
                            }))
                            .child(self.toast_message.clone()),
                    ),
            )
            .child(right_meta)
    }

    /// Floating Cmd+K Global Search Window Overlay (searches readable Files, Folders, Spaces & Groups!)
    fn render_search_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let blink = ((self.anim_time() * 2.2) as i32) % 2 == 0;
        let query_display = if self.search_query.is_empty() {
            if blink {
                "|".to_string()
            } else {
                "Type to search files, folders, spaces, or Swarm Groups...".to_string()
            }
        } else if blink {
            format!("{}|", self.search_query)
        } else {
            self.search_query.clone()
        };

        let mut results = div()
            .id("search-results-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.search_scroll_handle)
            .p_3()
            .gap_2();

        // Flattened row index (for selection) and direct-child index of the
        // scroll container (headers included, for scroll_to_item).
        let mut flat_index = 0usize;
        let mut child_index = 0usize;

        // Only scroll when the keyboard selection changed since the last
        // render; re-rendering (e.g. the cursor blink) must not snap the
        // list back after the user scrolls it with the mouse.
        let should_scroll = self.search_scrolled_for.get() != Some(self.search_selected_index);
        if should_scroll {
            self.search_scrolled_for.set(Some(self.search_selected_index));
        }

        let sr = &self.search_results;
        let ev = self.is_everyday();
        let visible_files: Vec<_> = sr
            .files
            .iter()
            .filter(|f| !ev || !f.name.ends_with(".shard"))
            .collect();
        let has_any = !visible_files.is_empty()
            || !sr.folders.is_empty()
            || !sr.buckets.is_empty()
            || !sr.groups.is_empty();

        if !visible_files.is_empty() {
            results = results.child(
                div()
                    .px_2()
                    .py_1()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child(format!("FILES ({})", visible_files.len())),
            );
            child_index += 1;
            for (idx, f) in visible_files.iter().take(12).enumerate() {
                let b = f.bucket.clone();
                let folder = f.folder.clone();
                let key = f.key.clone();
                let f_scope = f.storage_scope;
                let is_selected = flat_index == self.search_selected_index;
                if is_selected && should_scroll {
                    self.search_scroll_handle.scroll_to_item(child_index);
                }
                let (v_lbl, v_bg, v_bd, v_ink) = match f.storage_scope {
                    StorageVisibility::PrivateVault => {
                        ("Private", TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET)
                    }
                    StorageVisibility::LocalOnly => ("Local", TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN),
                    StorageVisibility::Common => {
                        ("Common", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                    }
                };
                let (ft_lbl, ft_bg, ft_ink) = light_file_style(&f.name);
                let loc = if ev {
                    if f.folder.is_empty() {
                        humanize_space_name(&f.bucket)
                    } else {
                        format!("{}/{}", humanize_space_name(&f.bucket), f.folder)
                    }
                } else {
                    format!("{}/{}", f.bucket, f.folder)
                };
                results = results.child(
                    div()
                        .id(SharedString::from(format!("sr-file-{idx}")))
                        .cursor_pointer()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .rounded(px(11.0))
                        .bg(rgba(if is_selected { TINT_BLUE_BG } else { 0 }))
                        .hover(|s| s.bg(rgba(TINT_BLUE_BG)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_close_search(cx);
                            this.active_scope = f_scope;
                            this.action_select_bucket(&b, &folder, cx);
                            this.action_select_preview(&key, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .flex_1()
                                .min_w_0()
                                .child(light_icon_tile(ft_lbl, ft_bg, ft_ink))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child(f.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(INK_MUTED))
                                                .child(loc),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .child(soft_chip(v_lbl, v_bg, v_bd, v_ink))
                                .child(
                                    div()
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(rgb(INK_MUTED))
                                        .child(format_bytes(f.size)),
                                ),
                        ),
                );
                flat_index += 1;
                child_index += 1;
            }
        }

        if !sr.folders.is_empty() {
            results = results.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child(format!("FOLDERS ({})", sr.folders.len())),
            );
            child_index += 1;
            for (idx, d) in sr.folders.iter().take(6).enumerate() {
                let b = d.bucket.clone();
                let p = d.prefix.clone();
                let fvis = d.visibility;
                let is_selected = flat_index == self.search_selected_index;
                if is_selected && should_scroll {
                    self.search_scroll_handle.scroll_to_item(child_index);
                }
                results = results.child(
                    div()
                        .id(SharedString::from(format!("sr-dir-{idx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .rounded(px(9.0))
                        .bg(rgba(if is_selected { TINT_GOLD_BG } else { 0 }))
                        .hover(|s| s.bg(rgba(TINT_GOLD_BG)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_close_search(cx);
                            this.active_scope = fvis;
                            this.action_select_bucket(&b, &p, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(ACCENT_HONEY))
                                        .child(format!("{}/", d.name)),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(INK_MUTED))
                                        .child(format!("{}/{}", d.bucket, d.prefix)),
                                ),
                        )
                        .child(neutral_chip(format!("{} files", d.file_count))),
                );
                flat_index += 1;
                child_index += 1;
            }
        }

        if !sr.buckets.is_empty() {
            results = results.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child(format!("SPACES ({})", sr.buckets.len())),
            );
            child_index += 1;
            for (idx, b) in sr.buckets.iter().enumerate() {
                let bname = b.name.clone();
                let is_selected = flat_index == self.search_selected_index;
                if is_selected && should_scroll {
                    self.search_scroll_handle.scroll_to_item(child_index);
                }
                results = results.child(
                    div()
                        .id(SharedString::from(format!("sr-bkt-{idx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .rounded(px(9.0))
                        .bg(rgba(if is_selected { TINT_BLUE_BG } else { 0 }))
                        .hover(|s| s.bg(rgba(TINT_BLUE_BG)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_close_search(cx);
                            this.action_select_bucket(&bname, "", cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child(b.name.clone()),
                        )
                        .child(neutral_chip(format!(
                            "{} · {} files",
                            b.visibility.short_label(),
                            b.object_count
                        ))),
                );
                flat_index += 1;
                child_index += 1;
            }
        }

        if !sr.groups.is_empty() {
            results = results.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK_MUTED))
                    .child(format!("SWARM GROUPS ({})", sr.groups.len())),
            );
            child_index += 1;
            for (idx, g) in sr.groups.iter().enumerate() {
                let gid_hit = g.id.clone();
                let is_selected = flat_index == self.search_selected_index;
                if is_selected && should_scroll {
                    self.search_scroll_handle.scroll_to_item(child_index);
                }
                results = results.child(
                    div()
                        .id(SharedString::from(format!("sr-grp-{idx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .rounded(px(9.0))
                        .bg(rgba(if is_selected { TINT_GOLD_BG } else { 0 }))
                        .hover(|s| s.bg(rgba(TINT_GOLD_BG)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_close_search(cx);
                            this.selected_topology_group_id = Some(gid_hit.clone());
                            this.active_tab = NavTab::Groups;
                            this.refresh();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child(g.name.clone()),
                        )
                        .child(soft_chip(
                            format!("{} devices", g.device_count),
                            TINT_GOLD_BG,
                            TINT_GOLD_BD,
                            ACCENT_HONEY,
                        )),
                );
                flat_index += 1;
                child_index += 1;
            }
        }

        if !has_any {
            results = results.child(
                div()
                    .py_8()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(INK_MUTED))
                    .child("No matching files, folders, spaces, or groups found."),
            );
        }

        div()
            .id("search-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x1d1d1f5c))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(74.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.action_close_search(cx);
            }))
            .child(
                div()
                    .id("search-modal-card")
                    .w(px(640.0))
                    .max_h(px(560.0))
                    .rounded(px(18.0))
                    .bg(rgb(SURFACE_CARD))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .shadow(float_shadows())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.focus_input(ActiveInput::Search, window, cx);
                    }))
                    // Search Input Row
                    .child(
                        div()
                            .px_5()
                            .py_4()
                            .flex_shrink_0()
                            .bg(rgb(SURFACE_CARD))
                            .border_b_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_base()
                                    .text_color(rgb(if self.search_query.is_empty() {
                                        INK_MUTED
                                    } else {
                                        INK_PRIMARY
                                    }))
                                    .child(query_display),
                            )
                            .child(
                                div()
                                    .id("search-close-btn")
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(INK_MUTED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_close_search(cx);
                                    }))
                                    .child("ESC"),
                            ),
                    )
                    .child(results)
                    .child(
                        div()
                            .px_4()
                            .py_2()
                            .flex_shrink_0()
                            .bg(rgb(SURFACE_WELL))
                            .border_t_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(INK_MUTED))
                            .child("↑↓ navigate · Enter: open selected match · Zero-knowledge peer vaults stay private")
                            .child("Cmd+K"),
                    ),
            )
    }
}

impl Render for S3FlyDesktopApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        cx.on_next_frame(window, |_, _, cx| {
            cx.notify();
        });

        let ev = self.is_everyday();
        let inner_content = div()
            .w_full()
            .max_w(px(1240.0))
            .mx_auto()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .pb_10();
        let inner_content = if ev {
            match self.active_tab {
                NavTab::Groups => inner_content.child(self.render_everyday_sharing_view(cx)),
                NavTab::Settings => inner_content.child(self.render_everyday_safety_view(cx)),
                _ => inner_content.child(self.render_everyday_files_view(cx)),
            }
        } else {
            match self.active_tab {
                NavTab::Buckets => inner_content.child(self.render_buckets_view(cx)),
                NavTab::Groups => inner_content.child(self.render_groups_view(cx)),
                NavTab::Hive => inner_content.child(self.render_hive_view(cx)),
                NavTab::Cortex => inner_content.child(self.render_cortex_view(cx)),
                NavTab::Immune => inner_content.child(self.render_immune_view(cx)),
                NavTab::Api => inner_content.child(self.render_api_view(cx)),
                NavTab::Settings => inner_content.child(self.render_settings_view(cx)),
            }
        };

        let stage = div()
            .id(SharedString::from(format!(
                "main-stage-scroll-{:?}-{:?}",
                self.mode, self.active_tab
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_7()
            .child(inner_content);

        let mut main_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(stage);
        if let Some(dock) = self.render_global_transfer_dock(cx) {
            main_col = main_col.child(dock);
        }
        if self.is_tech() {
            main_col = main_col.child(self.render_status_bar());
        } else if !self.toast_message.is_empty() {
            let toast_bg = if self.toast_is_error {
                rgba(if ev { APPLE_RED_TINT } else { TINT_RED_BG })
            } else {
                rgb(if ev { LIGHT_CARD } else { SURFACE_CARD })
            };
            let toast_fg = if self.toast_is_error {
                if ev { APPLE_RED } else { ACCENT_ROSE }
            } else if ev {
                LIGHT_INK_PRIMARY
            } else {
                INK_PRIMARY
            };
            let toast_dot = if self.toast_is_error {
                if ev { APPLE_RED } else { ACCENT_ROSE }
            } else if ev {
                APPLE_GREEN
            } else {
                ACCENT_EMERALD
            };
            let toast_bd = if self.toast_is_error {
                rgba(TINT_RED_BD)
            } else {
                rgba(if ev { LIGHT_RIM } else { RIM_SUBTLE })
            };
            main_col = main_col.child(
                div()
                    .flex_shrink_0()
                    .px_6()
                    .py_2()
                    .bg(toast_bg)
                    .border_t_1()
                    .border_color(toast_bd)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(toast_dot)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(toast_fg))
                                    .child(self.toast_message.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("toast-dismiss")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(toast_fg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toast_message.clear();
                                cx.notify();
                            }))
                            .child("Dismiss"),
                    ),
            );
        }

        let top_el = if ev {
            self.render_everyday_top_chrome(cx).into_any_element()
        } else {
            self.render_top_chrome(cx).into_any_element()
        };
        let rail_el = if ev {
            self.render_everyday_left_rail(cx).into_any_element()
        } else {
            self.render_left_rail(cx).into_any_element()
        };

        let mut root = div()
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(if ev { LIGHT_CANVAS } else { SURFACE_CANVAS }))
            .text_color(rgb(if ev { LIGHT_INK_PRIMARY } else { INK_PRIMARY }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.action_upload_paths(paths.paths().to_vec(), cx);
            }))
            .child(top_el)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(rail_el)
                    .child(main_col),
            );

        if self.search_open {
            root = root.child(self.render_search_modal(cx));
        }

        root
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    Application::new().run(|cx: &mut App| {
        cx.activate(true);
        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        #[cfg(target_os = "macos")]
        let titlebar = Some(TitlebarOptions {
            title: Some(SharedString::from("S3-Hive")),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.0), px(22.0))),
        });
        #[cfg(not(target_os = "macos"))]
        let titlebar = Some(TitlebarOptions {
            title: Some(SharedString::from("S3-Hive")),
            appears_transparent: false,
            traffic_light_position: None,
        });
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar,
                ..Default::default()
            },
            |_, cx| cx.new(S3FlyDesktopApp::new),
        )
        .expect("failed to open S3-Fly GPUI window");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_hit(name: &str) -> SearchFileHit {
        SearchFileHit {
            bucket: "bucket".to_string(),
            key: name.to_string(),
            name: name.to_string(),
            folder: String::new(),
            size: 1,
            visibility: StorageVisibility::Common,
            storage_scope: StorageVisibility::Common,
            uploaded_by_name: String::new(),
            uploaded_from_device: String::new(),
            created_at: chrono::Utc::now(),
            score: 0,
        }
    }

    fn folder_hit(name: &str) -> SearchFolderHit {
        SearchFolderHit {
            bucket: "bucket".to_string(),
            prefix: name.to_string(),
            name: name.to_string(),
            file_count: 1,
            visibility: StorageVisibility::Common,
        }
    }

    fn bucket_hit(name: &str) -> SearchBucketHit {
        SearchBucketHit {
            name: name.to_string(),
            visibility: StorageVisibility::Common,
            object_count: 1,
        }
    }

    fn group_hit(name: &str) -> SearchGroupHit {
        SearchGroupHit {
            id: format!("id-{name}"),
            name: name.to_string(),
            device_count: 1,
            buckets: Vec::new(),
        }
    }

    fn response() -> SearchResponse {
        SearchResponse {
            query: "demo".to_string(),
            files: (0..13)
                .map(|i| file_hit(&format!("file-{i}.txt")))
                .collect(),
            folders: (0..7).map(|i| folder_hit(&format!("folder-{i}"))).collect(),
            buckets: vec![bucket_hit("space-a"), bucket_hit("space-b")],
            groups: vec![group_hit("group-a")],
        }
    }

    #[test]
    fn search_rows_flatten_groups_in_display_order_within_render_limits() {
        let rows = search_rows_for(&response(), false);
        assert_eq!(rows.len(), 12 + 6 + 2 + 1);
        assert!(matches!(rows[0], SearchRow::File(ref f) if f.name == "file-0.txt"));
        assert!(matches!(rows[11], SearchRow::File(ref f) if f.name == "file-11.txt"));
        assert!(matches!(rows[12], SearchRow::Folder(ref d) if d.name == "folder-0"));
        assert!(matches!(rows[17], SearchRow::Folder(ref d) if d.name == "folder-5"));
        assert!(matches!(rows[18], SearchRow::Bucket(ref b) if b.name == "space-a"));
        assert!(matches!(rows[20], SearchRow::Group(ref g) if g.name == "group-a"));
    }

    #[test]
    fn search_rows_hide_shard_files_in_everyday_mode() {
        let mut resp = response();
        resp.files.insert(0, file_hit("hidden.shard"));

        let everyday = search_rows_for(&resp, true);
        assert!(
            everyday
                .iter()
                .all(|r| !matches!(r, SearchRow::File(f) if f.name == "hidden.shard"))
        );
        assert!(matches!(everyday[0], SearchRow::File(ref f) if f.name == "file-0.txt"));
        assert_eq!(
            everyday
                .iter()
                .filter(|r| matches!(r, SearchRow::File(_)))
                .count(),
            12
        );

        let tech = search_rows_for(&resp, false);
        assert!(matches!(tech[0], SearchRow::File(ref f) if f.name == "hidden.shard"));
    }

    #[test]
    fn clamped_search_index_stays_within_bounds() {
        assert_eq!(clamped_search_index(0, -1, 3), 0);
        assert_eq!(clamped_search_index(0, 1, 3), 1);
        assert_eq!(clamped_search_index(2, 1, 3), 2);
        // A stale index from a previous (longer) result list clamps back in.
        assert_eq!(clamped_search_index(9, 1, 3), 2);
        assert_eq!(clamped_search_index(9, 0, 0), 0);
        assert_eq!(clamped_search_index(0, 1, 0), 0);
    }
}
