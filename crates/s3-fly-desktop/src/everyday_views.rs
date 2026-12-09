use crate::theme::*;
use crate::{ActiveInput, GroupFormMode, NavTab, S3FlyDesktopApp, UserMode};
use gpui::{
    div, prelude::*, px, rgb, rgba, Context, ExternalPaths, FontWeight, IntoElement, SharedString,
};
use s3_fly_core::{NodeState, StorageVisibility};

impl S3FlyDesktopApp {
    /// Apple HIG Daylight input field with crisp system-blue focus ring.
    pub(crate) fn render_light_input_field(
        &self,
        id: &'static str,
        target: ActiveInput,
        value: &str,
        placeholder: &str,
        masked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_input == target;
        let blink = ((self.anim_time() * 2.2) as i32) % 2 == 0;
        let shown = if value.is_empty() {
            if focused && blink {
                "|".to_string()
            } else {
                placeholder.to_string()
            }
        } else {
            let text = if masked {
                "•".repeat(value.chars().count())
            } else {
                value.to_string()
            };
            if focused && blink {
                format!("{text}|")
            } else {
                text
            }
        };

        div()
            .id(id)
            .cursor_pointer()
            .flex_1()
            .min_w_0()
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(10.0))
            .bg(rgb(if focused { LIGHT_CARD } else { LIGHT_WELL }))
            .border_1()
            .border_color(if focused {
                rgb(APPLE_BLUE).into()
            } else {
                rgba(LIGHT_RIM_SUBTLE)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_input(target, window, cx);
            }))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if value.is_empty() && !focused {
                        LIGHT_INK_MUTED
                    } else {
                        LIGHT_INK_PRIMARY
                    }))
                    .child(shown),
            )
    }

    /// Everyday View 1: Apple iCloud Drive × Google Drive Daylight File Browser.
    pub(crate) fn render_everyday_files_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bucket_name = self.selected_bucket.clone();
        let pretty_name = humanize_space_name(&bucket_name);
        let active_scope = self.active_scope;
        let is_pol = self.is_pollinator_preview();

        let total_files = self.browse.as_ref().map(|b| b.total_files).unwrap_or(0);
        let total_bytes = self.browse.as_ref().map(|b| b.total_bytes).unwrap_or(0);
        let vault_locked = self.browse.as_ref().map(|b| b.vault_locked).unwrap_or(false);

        let (lane_label, lane_sub) = match active_scope {
            StorageVisibility::Common => (
                "Shared Drive",
                format!(
                    "{total_files} item{} · {} · Shared with family and backed up automatically",
                    if total_files == 1 { "" } else { "s" },
                    format_bytes(total_bytes)
                ),
            ),
            StorageVisibility::PrivateVault => (
                "Private Lockbox",
                format!(
                    "{total_files} item{} · {} · Encrypted privately — only you can open these files",
                    if total_files == 1 { "" } else { "s" },
                    format_bytes(total_bytes)
                ),
            ),
            StorageVisibility::LocalOnly => (
                "This Mac",
                format!(
                    "{total_files} item{} · {} · Stored only on this computer",
                    if total_files == 1 { "" } else { "s" },
                    format_bytes(total_bytes)
                ),
            ),
        };

        let can_upload = !is_pol
            || (self.current_viewer().can_upload_common
                && active_scope == StorageVisibility::Common);

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_6()
            .w_full()
            .max_w(px(1020.0))
            .mx_auto();

        // 1. Clean Apple-style Page Title + Quiet Actions
        let mut header_actions = div().flex().flex_row().items_center().gap_2().flex_shrink_0();
        if can_upload {
            header_actions = header_actions.child(
                div()
                    .id("ev-new-folder-btn")
                    .cursor_pointer()
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded_full()
                    .bg(rgb(LIGHT_CARD))
                    .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM))
                    .shadow(light_card_shadows())
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(rgb(LIGHT_INK_PRIMARY))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_new_folder = !this.show_new_folder;
                        if this.show_new_folder {
                            this.focus_input(ActiveInput::NewFolder, window, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .child("+ New Folder"),
            );
        }
        if is_pol {
            header_actions = header_actions.child(
                div()
                    .id("ev-exit-guest")
                    .cursor_pointer()
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded_full()
                    .bg(rgba(APPLE_AMBER_TINT))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(rgb(APPLE_AMBER))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_toggle_pollinator_preview(cx);
                    }))
                    .child("Exit Guest View"),
            );
        }

        page = page.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .whitespace_nowrap()
                                        .child(pretty_name),
                                )
                                .child(light_pill(
                                    lane_label,
                                    match active_scope {
                                        StorageVisibility::Common => APPLE_GREEN_TINT,
                                        StorageVisibility::PrivateVault => APPLE_VIOLET_TINT,
                                        StorageVisibility::LocalOnly => APPLE_BLUE_TINT,
                                    },
                                    match active_scope {
                                        StorageVisibility::Common => APPLE_GREEN,
                                        StorageVisibility::PrivateVault => APPLE_VIOLET,
                                        StorageVisibility::LocalOnly => APPLE_BLUE,
                                    },
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .child(lane_sub),
                        ),
                )
                .child(header_actions),
        );

        // Inline New Folder Sheet
        if self.show_new_folder {
            page = page.child(
                light_sheet().p_4().child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(self.render_light_input_field(
                            "ev-new-folder-input",
                            ActiveInput::NewFolder,
                            &self.input_folder,
                            "New folder name (e.g. Summer Photos)…",
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .id("ev-create-folder-confirm")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px_4()
                                .py(px(9.0))
                                .rounded_full()
                                .bg(rgb(APPLE_BLUE))
                                .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_submit_new_folder(cx);
                                }))
                                .child("Create Folder"),
                        )
                        .child(
                            div()
                                .id("ev-create-folder-cancel")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px_3()
                                .py(px(9.0))
                                .rounded_full()
                                .bg(rgb(LIGHT_WELL))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_new_folder = false;
                                    this.active_input = ActiveInput::None;
                                    cx.notify();
                                }))
                                .child("Cancel"),
                        ),
                ),
            );
        }

        // Inline New Space Sheet
        if self.show_new_space {
            let mut hive_picker = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(LIGHT_INK_MUTED))
                        .child("Belongs to Hive:"),
                );
            for (hidx, ov) in self.groups.iter().enumerate() {
                let gid = ov.group.id.clone();
                let selected = self.new_space_vis != StorageVisibility::LocalOnly
                    && self.new_space_group_id.as_deref() == Some(gid.as_str());
                hive_picker = hive_picker.child(
                    div()
                        .id(SharedString::from(format!("ev-ns-hive-{hidx}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.new_space_group_id = Some(gid.clone());
                            if this.new_space_vis == StorageVisibility::LocalOnly {
                                this.new_space_vis = StorageVisibility::Common;
                            }
                            cx.notify();
                        }))
                        .child(if selected {
                            light_pill(ov.group.name.clone(), APPLE_BLUE_TINT, APPLE_BLUE)
                        } else {
                            light_pill(ov.group.name.clone(), LIGHT_WELL, LIGHT_INK_SECONDARY)
                        }),
                );
            }
            let local_sel = self.new_space_vis == StorageVisibility::LocalOnly
                || self.new_space_group_id.is_none();
            hive_picker = hive_picker.child(
                div()
                    .id("ev-ns-hive-local")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_space_group_id = None;
                        this.new_space_vis = StorageVisibility::LocalOnly;
                        cx.notify();
                    }))
                    .child(if local_sel {
                        light_pill("This Mac Only", APPLE_BLUE_TINT, APPLE_BLUE)
                    } else {
                        light_pill("This Mac Only", LIGHT_WELL, LIGHT_INK_SECONDARY)
                    }),
            );

            page = page.child(
                light_sheet()
                    .p_4()
                    .gap_3()
                    .child(hive_picker)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(self.render_light_input_field(
                                "ev-new-space-input",
                                ActiveInput::NewSpace,
                                &self.input_space,
                                "New space name (e.g. Photos, Backups, Work)…",
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("ev-create-space-confirm")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px_4()
                                    .py(px(9.0))
                                    .rounded_full()
                                    .bg(rgb(APPLE_BLUE))
                                    .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_submit_new_space(cx);
                                    }))
                                    .child("Create"),
                            )
                            .child(
                                div()
                                    .id("ev-create-space-cancel")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px_3()
                                    .py(px(9.0))
                                    .rounded_full()
                                    .bg(rgb(LIGHT_WELL))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_new_space = false;
                                        this.active_input = ActiveInput::None;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            ),
                    ),
            );
        }

        // 2. Soft Pale-Blue Apple Drop Strip
        if can_upload {
            page = page.child(
                div()
                    .id("ev-upload-dropzone")
                    .cursor_pointer()
                    .w_full()
                    .px_5()
                    .py_4()
                    .rounded(px(14.0))
                    .bg(rgb(LIGHT_DROP_BG))
                    .hover(|s| s.border_color(rgb(APPLE_BLUE)))
                    .border_1()
                    .border_color(rgba(LIGHT_DROP_BD))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.action_upload_paths(paths.paths().to_vec(), cx);
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_pick_and_upload_files(cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child(format!("Drop files here to save to {lane_label}")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Automatically encrypted and backed up across your devices."),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(14.0))
                            .py(px(7.0))
                            .rounded_full()
                            .bg(rgb(LIGHT_CARD))
                            .border_1()
                            .border_color(rgba(LIGHT_RIM))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(rgb(APPLE_BLUE))
                            .child("Browse Finder"),
                    ),
            );
        }

        // Active transfer progress bar
        if let Some(tr) = self.core.active_transfer() {
            let pct = tr.fraction.clamp(0.0, 1.0);
            page = page.child(
                light_sheet()
                    .p_4()
                    .gap_2()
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
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child(format!("{} — {}", tr.title, tr.detail)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(APPLE_BLUE))
                                    .child(format!("{:.0}%", pct * 100.0)),
                            ),
                    )
                    .child(light_progress_meter(pct, APPLE_BLUE)),
            );
        }

        // Live Background Burst-Sync Progress Strip (shows instant parallel shard push after upload!)
        let active_syncs = self.core.active_syncs();
        if !active_syncs.is_empty() {
            let mut sync_card = light_sheet().p_4().gap_3();
            for (sidx, sp) in active_syncs.iter().take(4).enumerate() {
                let stage_lbl = match sp.stage.as_str() {
                    "synced" => "Protected across Hive".to_string(),
                    "rebalancing" => "Optimizing durability placement...".to_string(),
                    _ => format!(
                        "Burst-syncing to Hive ({}/{} shards)...",
                        sp.shards_pushed, sp.shards_total
                    ),
                };
                let bar_color = if sp.stage == "synced" {
                    APPLE_GREEN
                } else {
                    APPLE_BLUE
                };
                sync_card = sync_card.child(
                    div()
                        .id(SharedString::from(format!("ev-sync-row-{sidx}")))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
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
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child(format!("{} · {stage_lbl}", sp.key)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(bar_color))
                                        .child(format!("{:.0}%", sp.fraction * 100.0)),
                                ),
                        )
                        .child(light_progress_meter(
                            f64::from(sp.fraction.clamp(0.0, 1.0)),
                            bar_color,
                        )),
                );
            }
            page = page.child(sync_card);
        }

        // Active Share Link Sheet (Hive-native access over 5G+/Wi-Fi + direct LAN download, NEVER localhost!)
        if let Some(share) = &self.share_link {
            let dl_copy = share.download_url.clone();
            let hive_inv = share.hive_invite_uri.clone();
            let hive_note = match &share.hive_name {
                Some(hn) => format!(
                    "Anyone in '{hn}' opens this file automatically by joining with Hive Name + Passcode (works over 5G+ & Wi-Fi)."
                ),
                None => "Direct 5-minute Wi-Fi download link (works from phones and laptops on your network).".to_string(),
            };
            let mut share_actions = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0();
            if let Some(inv_uri) = hive_inv {
                share_actions = share_actions.child(
                    div()
                        .id("ev-copy-hive-invite")
                        .cursor_pointer()
                        .px_3()
                        .py(px(6.0))
                        .rounded_full()
                        .bg(rgb(APPLE_BLUE))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_text(
                                inv_uri.clone(),
                                "Hive invite link copied (works over 5G+ & Wi-Fi)",
                                cx,
                            );
                        }))
                        .child("Copy Hive Invite"),
                );
            }
            share_actions = share_actions
                .child(
                    div()
                        .id("ev-copy-share")
                        .cursor_pointer()
                        .px_3()
                        .py(px(6.0))
                        .rounded_full()
                        .bg(if share.hive_invite_uri.is_some() {
                            rgb(LIGHT_WELL)
                        } else {
                            rgb(APPLE_BLUE)
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(rgb(if share.hive_invite_uri.is_some() {
                            LIGHT_INK_PRIMARY
                        } else {
                            0xffffff
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_text(
                                dl_copy.clone(),
                                "Direct Wi-Fi download link copied",
                                cx,
                            );
                        }))
                        .child("Copy Wi-Fi Link (5m)"),
                )
                .child(
                    div()
                        .id("ev-close-share")
                        .cursor_pointer()
                        .px_3()
                        .py(px(6.0))
                        .rounded_full()
                        .bg(rgb(LIGHT_WELL))
                        .text_xs()
                        .whitespace_nowrap()
                        .text_color(rgb(LIGHT_INK_SECONDARY))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.share_link = None;
                            cx.notify();
                        }))
                        .child("Done"),
                );

            page = page.child(
                light_sheet()
                    .p_4()
                    .gap_3()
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
                                    .child(light_pill(
                                        if share.hive_name.is_some() {
                                            "Hive Share Ready"
                                        } else {
                                            "Wi-Fi Link Ready (5 min)"
                                        },
                                        APPLE_BLUE_TINT,
                                        APPLE_BLUE,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .child(share.key.clone()),
                                    ),
                            )
                            .child(share_actions),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_SECONDARY))
                            .child(hive_note),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.0))
                            .bg(rgb(LIGHT_WELL))
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_SECONDARY))
                            .truncate()
                            .child(
                                share
                                    .hive_invite_uri
                                    .clone()
                                    .unwrap_or_else(|| share.download_url.clone()),
                            ),
                    ),
            );
        }

        let folders = self
            .browse
            .as_ref()
            .map(|b| b.folders.clone())
            .unwrap_or_default();
        let files = self
            .browse
            .as_ref()
            .map(|b| b.files.clone())
            .unwrap_or_default();

        // 3. Google Drive / iCloud-style Visual Folder Cards Row
        if !vault_locked && !folders.is_empty() {
            let mut folder_grid = div().w_full().flex().flex_row().flex_wrap().gap_3();
            for (idx, f) in folders.iter().enumerate() {
                let pfx = f.prefix.clone();
                folder_grid = folder_grid.child(
                    div()
                        .id(SharedString::from(format!("ev-dir-{idx}")))
                        .cursor_pointer()
                        .w(px(210.0))
                        .px_4()
                        .py_3()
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_open_folder(&pfx, cx);
                        }))
                        .child(light_icon_tile("DIR", APPLE_BLUE_TINT, APPLE_BLUE))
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
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child(f.name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_MUTED))
                                        .child(format!(
                                            "{} item{}",
                                            f.file_count,
                                            if f.file_count == 1 { "" } else { "s" }
                                        )),
                                ),
                        ),
                );
            }
            page = page.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(LIGHT_INK_MUTED))
                            .child("FOLDERS"),
                    )
                    .child(folder_grid),
            );
        }

        // 4. Pure White File List Sheet + Optional Preview Sheet
        let mut table_card = light_sheet().flex_1().min_w_0().overflow_hidden();

        // Breadcrumb bar
        let mut crumbs = div().flex().flex_row().items_center().gap_1().flex_1().min_w_0();
        if let Some(br) = &self.browse {
            for (idx, c) in br.breadcrumbs.iter().enumerate() {
                if idx > 0 {
                    crumbs = crumbs.child(
                        div()
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_MUTED))
                            .child("/"),
                    );
                }
                let pfx = c.prefix.clone();
                let is_last = idx + 1 == br.breadcrumbs.len();
                let label = if idx == 0 {
                    humanize_space_name(&c.label)
                } else {
                    c.label.clone()
                };
                crumbs = crumbs.child(
                    div()
                        .id(SharedString::from(format!("ev-crumb-{idx}")))
                        .cursor_pointer()
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgb(LIGHT_WELL)))
                        .text_xs()
                        .font_weight(if is_last {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .whitespace_nowrap()
                        .text_color(rgb(if is_last {
                            LIGHT_INK_PRIMARY
                        } else {
                            LIGHT_INK_SECONDARY
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_open_folder(&pfx, cx);
                        }))
                        .child(label),
                );
            }
        }

        table_card = table_card.child(
            div()
                .w_full()
                .px_5()
                .py_3()
                .border_b_1()
                .border_color(rgba(LIGHT_RIM_SUBTLE))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(crumbs)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(LIGHT_INK_MUTED))
                        .whitespace_nowrap()
                        .child(format!(
                            "{} file{} · {}",
                            files.len(),
                            if files.len() == 1 { "" } else { "s" },
                            format_bytes(total_bytes)
                        )),
                ),
        );

        if vault_locked {
            let mut lock_box = div()
                .w_full()
                .py_12()
                .px_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(LIGHT_INK_PRIMARY))
                        .child(if is_pol {
                            "Private files are hidden in Guest view"
                        } else {
                            "Private Lockbox Locked"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(LIGHT_INK_SECONDARY))
                        .child(if is_pol {
                            "Only files in Shared Drive are visible with a guest link."
                        } else {
                            "Enter the 16 recovery words or link your User Identity QR in Backup & Safety to unlock."
                        }),
                );
            if !is_pol {
                lock_box = lock_box.child(
                    div()
                        .id("ev-unlock-lockbox-cta")
                        .cursor_pointer()
                        .px_4()
                        .py(px(8.0))
                        .rounded_full()
                        .bg(rgb(APPLE_BLUE))
                        .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.active_tab = NavTab::Settings;
                            this.focus_input(ActiveInput::VaultRecover, window, cx);
                        }))
                        .child("Enter 16 Recovery Words"),
                );
            }
            table_card = table_card.child(lock_box);
        } else {
            if !self.current_prefix.is_empty() {
                let parent = self
                    .current_prefix
                    .trim_end_matches('/')
                    .rsplit_once('/')
                    .map(|(p, _)| format!("{p}/"))
                    .unwrap_or_default();
                table_card = table_card.child(
                    div()
                        .id("ev-row-up")
                        .cursor_pointer()
                        .w_full()
                        .px_5()
                        .py_3()
                        .border_b_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
                        .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_open_folder(&parent, cx);
                        }))
                        .child(light_icon_tile("↑", 0x0000000a, LIGHT_INK_SECONDARY))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .child("Back to parent folder"),
                        ),
                );
            }

            if !files.is_empty() {
                table_card = table_card.child(
                    div()
                        .w_full()
                        .px_5()
                        .py(px(8.0))
                        .bg(rgb(LIGHT_SIDEBAR))
                        .border_b_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child("NAME"),
                        )
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_shrink_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child("ADDED BY"),
                        )
                        .child(
                            div()
                                .w(px(80.0))
                                .flex_shrink_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child("SIZE"),
                        )
                        .child(
                            div()
                                .w(px(180.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child("ACTIONS"),
                        ),
                );
            }

            for (idx, f) in files.iter().enumerate() {
                let (badge_lbl, bg_t, ink_t) = light_file_style(&f.name);
                let sel = self.selected_preview_key.as_deref() == Some(f.key.as_str());
                let key_prev = f.key.clone();
                let key_dl = f.key.clone();
                let key_sh = f.key.clone();
                let key_del = f.key.clone();
                let b_dl = bucket_name.clone();
                let b_sh = bucket_name.clone();
                let b_del = bucket_name.clone();

                let mut actions = div()
                    .w(px(180.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-dl-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(rgb(LIGHT_WELL))
                            .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(rgb(LIGHT_INK_PRIMARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.action_download_object(&b_dl, &key_dl, cx);
                            }))
                            .child("Download"),
                    );

                if !is_pol {
                    if active_scope == StorageVisibility::Common {
                        actions = actions.child(
                            div()
                                .id(SharedString::from(format!("ev-share-{idx}")))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded_full()
                                .bg(rgb(LIGHT_WELL))
                                .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .whitespace_nowrap()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.action_copy_presign(&b_sh, &key_sh, cx);
                                }))
                                .child("Share"),
                        );
                    }
                    let is_pending_del = self
                        .pending_delete
                        .as_ref()
                        .is_some_and(|(pb, pk)| pb == &b_del && pk == &key_del);
                    actions = actions.child(
                        div()
                            .id(SharedString::from(format!("ev-del-{idx}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(if is_pending_del {
                                rgb(APPLE_RED).into()
                            } else {
                                rgba(APPLE_RED_TINT)
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(rgb(if is_pending_del {
                                0xffffff
                            } else {
                                APPLE_RED
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.action_request_or_confirm_delete(&b_del, &key_del, cx);
                            }))
                            .child(if is_pending_del { "Confirm?" } else { "×" }),
                    );
                }

                table_card = table_card.child(
                    div()
                        .id(SharedString::from(format!("ev-file-{idx}")))
                        .cursor_pointer()
                        .w_full()
                        .px_5()
                        .py_3()
                        .border_b_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
                        .bg(if sel {
                            rgba(APPLE_BLUE_TINT)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_preview(&key_prev, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(light_icon_tile(badge_lbl, bg_t, ink_t))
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
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                                .child(f.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_xs()
                                                .text_color(rgb(LIGHT_INK_MUTED))
                                                .child(f.created_at.format("%b %d, %Y").to_string()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w(px(148.0))
                                .flex_shrink_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_SECONDARY))
                                        .truncate()
                                        .child(if !f.uploaded_from_device.is_empty() {
                                            format!("{} · {}", f.uploaded_by_name, f.uploaded_from_device)
                                        } else {
                                            f.uploaded_by_name.clone()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w(px(80.0))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .child(format_bytes(f.size)),
                        )
                        .child(actions),
                );
            }

            if files.is_empty() {
                table_card = table_card.child(
                    div()
                        .w_full()
                        .py_12()
                        .px_6()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .child(if folders.is_empty() {
                                    "No files yet"
                                } else {
                                    "No files in this folder"
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child(format!(
                                    "Drop files above or click Upload to save them safely into {lane_label}."
                                )),
                        ),
                );
            }
        }

        let mut split = div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap_4()
            .child(table_card);

        if let Some(sel_key) = &self.selected_preview_key {
            let fname = sel_key.rsplit('/').next().unwrap_or(sel_key).to_string();
            let b_dl = bucket_name.clone();
            let k_dl = sel_key.clone();
            let b_sh = bucket_name.clone();
            let k_sh = sel_key.clone();

            let preview_body = match &self.selected_preview {
                None => "Loading preview…".to_string(),
                Some(p) => {
                    if let Some(txt) = &p.text_preview {
                        txt.clone()
                    } else {
                        format!(
                            "Kind: {}\nSize: {}\n\nClick Download to open this file on your Mac.",
                            p.content_type,
                            format_bytes(p.size)
                        )
                    }
                }
            };

            let mut pv_actions = div().w_full().flex().flex_row().items_center().gap_2().child(
                div()
                    .id("ev-prev-dl")
                    .cursor_pointer()
                    .px_4()
                    .py(px(7.0))
                    .rounded_full()
                    .bg(rgb(APPLE_BLUE))
                    .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(rgb(0xffffff))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.action_download_object(&b_dl, &k_dl, cx);
                    }))
                    .child("Download"),
            );
            if !is_pol && active_scope == StorageVisibility::Common {
                pv_actions = pv_actions.child(
                    div()
                        .id("ev-prev-link")
                        .cursor_pointer()
                        .px_4()
                        .py(px(7.0))
                        .rounded_full()
                        .bg(rgb(LIGHT_WELL))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .text_color(rgb(LIGHT_INK_PRIMARY))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_presign(&b_sh, &k_sh, cx);
                        }))
                        .child("Copy Link"),
                );
            }

            split = split.child(
                light_sheet()
                    .w(px(300.0))
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .id("ev-prev-close")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(LIGHT_WELL))
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_preview_key = None;
                                        this.selected_preview = None;
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .p_3()
                            .rounded(px(10.0))
                            .bg(rgb(LIGHT_SIDEBAR))
                            .border_1()
                            .border_color(rgba(LIGHT_RIM_SUBTLE))
                            .max_h(px(260.0))
                            .overflow_hidden()
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_SECONDARY))
                            .child(preview_body),
                    )
                    .child(pv_actions),
            );
        }

        page.child(split)
    }

    /// Everyday View 2: Family & Sharing (Apple Daylight clean guest links + family groups).
    pub(crate) fn render_everyday_sharing_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_guests = self.pollinators.iter().filter(|p| !p.revoked).count();
        let base_web = self
            .p2p_status
            .lan_web_ui_url
            .trim_end_matches('/')
            .to_string();

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_6()
            .w_full()
            .max_w(px(1020.0))
            .mx_auto();

        page = page.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .text_2xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .child("Family & Sharing"),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .child("Invite a guest to view shared files or connect another family computer."),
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
                                .id("ev-join-clipboard")
                                .cursor_pointer()
                                .px_4()
                                .py(px(8.0))
                                .rounded_full()
                                .bg(rgb(LIGHT_CARD))
                                .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                                .border_1()
                                .border_color(rgba(LIGHT_RIM))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_join_group_from_clipboard(cx);
                                }))
                                .child("Paste Invite Link"),
                        )
                        .child(
                            div()
                                .id("ev-new-family-grp")
                                .cursor_pointer()
                                .px_4()
                                .py(px(8.0))
                                .rounded_full()
                                .bg(rgb(APPLE_BLUE))
                                .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.group_form_mode = GroupFormMode::Create;
                                    this.focus_input(ActiveInput::GroupName, window, cx);
                                }))
                                .child("+ New Family Group"),
                        ),
                ),
        );

        // Card 0: Pair Your Phone or 2nd Mac right in Sharing
        let pairing_uri = self.vault_info.identity_uri.clone();
        let mut pair_card = light_sheet()
            .p_5()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child("Pair Your Phone or 2nd Mac"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Scan this Pairing QR on iPhone/Android or copy the link to sync your personal Private Lockbox across your own devices."),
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
                                    .id("ev-share-toggle-id-qr")
                                    .cursor_pointer()
                                    .px_4()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(APPLE_BLUE))
                                    .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_identity_qr = !this.show_identity_qr;
                                        cx.notify();
                                    }))
                                    .child(if self.show_identity_qr {
                                        "Hide Pairing QR"
                                    } else {
                                        "Show Pairing QR"
                                    }),
                            )
                            .child(
                                div()
                                    .id("ev-share-copy-id-link")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(LIGHT_WELL))
                                    .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_copy_text(
                                            pairing_uri.clone(),
                                            "Pairing link copied (paste on your phone or 2nd Mac)",
                                            cx,
                                        );
                                    }))
                                    .child("Copy Pairing Link"),
                            ),
                    ),
            );
        if self.show_identity_qr {
            pair_card = pair_card.child(
                div()
                    .w_full()
                    .p_4()
                    .rounded(px(14.0))
                    .bg(rgb(LIGHT_SIDEBAR))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_5()
                    .child(render_qr_code(&self.vault_info.identity_uri, 196.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child("Scan with S3-Hive on iPhone or Android"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Open S3-Hive on your phone -> Sharing (or Lab & Safety) -> Scan QR Code. Keep this personal QR private."),
                            ),
                    ),
            );
        }
        page = page.child(pair_card);

        // Card 1: Guest Links
        let mut guest_card = light_sheet()
            .p_5()
            .gap_4()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .w_full()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child("Invite a Guest to View Shared Files"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Guests only see your Shared Drive. Your Private Lockbox is always hidden."),
                            ),
                    )
                    .child(light_pill(
                        format!("{active_guests} Active"),
                        APPLE_GREEN_TINT,
                        APPLE_GREEN,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(self.render_light_input_field(
                        "ev-guest-name-input",
                        ActiveInput::PollinatorName,
                        &self.input_pollinator_name,
                        "Guest's name (e.g. Mom, Alex)…",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .id("ev-create-guest-link")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px_4()
                            .py(px(9.0))
                            .rounded_full()
                            .bg(rgb(APPLE_BLUE))
                            .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_submit_pollinator_pass(cx);
                            }))
                            .child("Create Guest Link"),
                    ),
            );

        for (idx, p) in self.pollinators.iter().enumerate() {
            let link = format!("{base_web}?pass={}", p.pass_id);
            let link_copy = link.clone();
            let pid_prev = p.pass_id.clone();
            let pid_rev = p.pass_id.clone();
            let mut row_btns = div().flex().flex_row().items_center().gap_2().flex_shrink_0();
            if !p.revoked {
                row_btns = row_btns
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-gcopy-{idx}")))
                            .cursor_pointer()
                            .px_3()
                            .py(px(6.0))
                            .rounded_full()
                            .bg(rgb(LIGHT_CARD))
                            .border_1()
                            .border_color(rgba(LIGHT_RIM))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(rgb(LIGHT_INK_PRIMARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_copy_text(link_copy.clone(), "Guest link copied", cx);
                            }))
                            .child("Copy Link"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-gprev-{idx}")))
                            .cursor_pointer()
                            .px_3()
                            .py(px(6.0))
                            .rounded_full()
                            .bg(rgb(LIGHT_CARD))
                            .border_1()
                            .border_color(rgba(LIGHT_RIM))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(rgb(LIGHT_INK_SECONDARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_preview_specific_pollinator(&pid_prev, cx);
                            }))
                            .child("Preview"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-grev-{idx}")))
                            .cursor_pointer()
                            .px_3()
                            .py(px(6.0))
                            .rounded_full()
                            .bg(rgba(APPLE_RED_TINT))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(rgb(APPLE_RED))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_revoke_pollinator(&pid_rev, cx);
                            }))
                            .child("Remove"),
                    );
            }
            guest_card = guest_card.child(
                div()
                    .w_full()
                    .px_4()
                    .py_3()
                    .rounded(px(12.0))
                    .bg(rgb(LIGHT_SIDEBAR))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .child(p.guest_name.clone()),
                                    )
                                    .child(if p.revoked {
                                        light_pill("Removed", APPLE_RED_TINT, APPLE_RED)
                                    } else {
                                        light_pill("Active", APPLE_GREEN_TINT, APPLE_GREEN)
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_MUTED))
                                    .truncate()
                                    .child(link),
                            ),
                    )
                    .child(row_btns),
            );
        }
        page = page.child(guest_card);

        // Card 2: Connect Another Computer
        let is_create = self.group_form_mode == GroupFormMode::Create;
        page = page.child(
            light_sheet()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child("Connect Another Family Computer"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_SECONDARY))
                                        .child("Use the same group name and password on any Mac or PC to sync automatically."),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_shrink_0()
                                .gap_1()
                                .p(px(3.0))
                                .rounded_full()
                                .bg(rgb(LIGHT_WELL))
                                .child(
                                    div()
                                        .id("ev-gf-create")
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(if is_create {
                                            rgb(LIGHT_CARD)
                                        } else {
                                            rgb(LIGHT_WELL)
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .text_color(rgb(if is_create {
                                            LIGHT_INK_PRIMARY
                                        } else {
                                            LIGHT_INK_MUTED
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.group_form_mode = GroupFormMode::Create;
                                            cx.notify();
                                        }))
                                        .child("Create"),
                                )
                                .child(
                                    div()
                                        .id("ev-gf-join")
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(if !is_create {
                                            rgb(LIGHT_CARD)
                                        } else {
                                            rgb(LIGHT_WELL)
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .text_color(rgb(if !is_create {
                                            LIGHT_INK_PRIMARY
                                        } else {
                                            LIGHT_INK_MUTED
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.group_form_mode = GroupFormMode::JoinPassphrase;
                                            cx.notify();
                                        }))
                                        .child("Join Existing"),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(self.render_light_input_field(
                            "ev-grp-name",
                            ActiveInput::GroupName,
                            &self.input_group_name,
                            if is_create {
                                "Family group name..."
                            } else {
                                "Group name OR paste s3fly://join?... link"
                            },
                            false,
                            cx,
                        ))
                        .child(self.render_light_input_field(
                            "ev-grp-pass",
                            ActiveInput::GroupPassphrase,
                            &self.input_group_pass,
                            if is_create {
                                "Shared password..."
                            } else {
                                "Password (blank if pasting link)"
                            },
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .id("ev-grp-submit")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px_4()
                                .py(px(9.0))
                                .rounded_full()
                                .bg(rgb(APPLE_BLUE))
                                .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.action_submit_group_form(cx);
                                }))
                                .child(if is_create { "Create Group" } else { "Join Group" }),
                        ),
                ),
        );

        // Card 3: Your Family Groups
        let mut groups_card = light_sheet().p_5().gap_3().child(
            div()
                .w_full()
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(LIGHT_INK_PRIMARY))
                .child("Your Family Groups"),
        );
        for (idx, ov) in self.groups.iter().enumerate() {
            let dev_count = ov.group.devices.len();
            let first_bucket = ov
                .group
                .buckets
                .first()
                .cloned()
                .unwrap_or_else(|| self.selected_bucket.clone());
            let invite = ov.magnet_uri.clone();
            let qr_payload = if ov.qr_uri.is_empty() {
                ov.magnet_uri.clone()
            } else {
                ov.qr_uri.clone()
            };
            let gid_qr_toggle = ov.group.id.clone();
            let qr_expanded = self.expanded_group_qr_id.as_deref() == Some(ov.group.id.as_str());
            let gid_add_sp = ov.group.id.clone();
            let pretty_buckets = ov
                .group
                .buckets
                .iter()
                .map(|b| humanize_space_name(b))
                .collect::<Vec<_>>()
                .join(", ");
            let st = &ov.storage;
            let bar_denom = st
                .quota_bytes
                .filter(|&q| q > 0)
                .unwrap_or_else(|| st.total_local_bytes.max(1)) as f32;
            let my_pct = ((st.my_data_bytes as f32 / bar_denom) * 100.0).clamp(0.0, 100.0);
            let oth_pct = ((st.others_data_bytes as f32 / bar_denom) * 100.0)
                .clamp(0.0, (100.0 - my_pct).max(0.0));
            let par_pct = ((st.parity_and_meta_bytes as f32 / bar_denom) * 100.0)
                .clamp(0.0, (100.0 - my_pct - oth_pct).max(0.0));
            let cap_lbl = st
                .quota_bytes
                .map(format_bytes)
                .unwrap_or_else(|| "Unlimited".to_string());

            let mut quota_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(LIGHT_INK_MUTED))
                        .child("My storage cap for this Hive:"),
                );
            let presets: [(&str, Option<u64>); 5] = [
                ("5 GB", Some(5 * 1024 * 1024 * 1024)),
                ("25 GB", Some(25 * 1024 * 1024 * 1024)),
                ("100 GB", Some(100 * 1024 * 1024 * 1024)),
                ("500 GB", Some(500 * 1024 * 1024 * 1024)),
                ("Unlimited", None),
            ];
            for (qidx, (qlbl, qval)) in presets.iter().enumerate() {
                let is_sel = st.quota_bytes == *qval;
                let gid_q = ov.group.id.clone();
                let qbytes = *qval;
                quota_row = quota_row.child(
                    div()
                        .id(SharedString::from(format!("ev-gq-{idx}-{qidx}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_set_group_quota(&gid_q, qbytes, cx);
                        }))
                        .child(if is_sel {
                            light_pill(*qlbl, APPLE_BLUE_TINT, APPLE_BLUE)
                        } else {
                            light_pill(*qlbl, LIGHT_CARD, LIGHT_INK_SECONDARY)
                        }),
                );
            }

            groups_card = groups_card.child(
                div()
                    .w_full()
                    .px_4()
                    .py_4()
                    .rounded(px(14.0))
                    .bg(rgb(LIGHT_SIDEBAR))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap_3()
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
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                                    .child(ov.group.name.clone()),
                                            )
                                            .child(light_pill(
                                                format!(
                                                    "{dev_count} device{}",
                                                    if dev_count == 1 { "" } else { "s" }
                                                ),
                                                APPLE_GREEN_TINT,
                                                APPLE_GREEN,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_xs()
                                            .text_color(rgb(LIGHT_INK_MUTED))
                                            .child(format!("Spaces: {pretty_buckets}")),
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
                                            .id(SharedString::from(format!("ev-gaddsp-{idx}")))
                                            .cursor_pointer()
                                            .px_3()
                                            .py(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(LIGHT_CARD))
                                            .border_1()
                                            .border_color(rgba(LIGHT_RIM))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(rgb(APPLE_BLUE))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.action_open_new_space_in_hive(
                                                    Some(gid_add_sp.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("+ Space"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ev-gopen-{idx}")))
                                            .cursor_pointer()
                                            .px_3()
                                            .py(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(LIGHT_CARD))
                                            .border_1()
                                            .border_color(rgba(LIGHT_RIM))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_select_bucket(&first_bucket, "", cx);
                                            }))
                                            .child("Open"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ev-gqr-{idx}")))
                                            .cursor_pointer()
                                            .px_3()
                                            .py(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(LIGHT_CARD))
                                            .border_1()
                                            .border_color(rgba(LIGHT_RIM))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.expanded_group_qr_id.as_deref() == Some(gid_qr_toggle.as_str()) {
                                                    this.expanded_group_qr_id = None;
                                                } else {
                                                    this.expanded_group_qr_id = Some(gid_qr_toggle.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(if qr_expanded { "Hide QR" } else { "Show QR" }),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ev-ginv-{idx}")))
                                            .cursor_pointer()
                                            .px_4()
                                            .py(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(APPLE_BLUE))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_nowrap()
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_copy_text(
                                                    invite.clone(),
                                                    "Hive invite link copied",
                                                    cx,
                                                );
                                            }))
                                            .child("Copy Invite"),
                                    ),
                            ),
                    )
                    .when(qr_expanded, |d| {
                        let gname_qr = ov.group.name.clone();
                        let qr_str = qr_payload.clone();
                        d.child(
                            div()
                                .w_full()
                                .p_4()
                                .rounded(px(12.0))
                                .bg(rgb(LIGHT_CARD))
                                .border_1()
                                .border_color(rgba(LIGHT_RIM_SUBTLE))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_4()
                                .child(render_qr_code(&qr_str, 188.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                                .child(format!("Scan to join '{gname_qr}'")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                                .child("On iPhone or Android: open S3-Hive -> Sharing -> Scan QR Code. On another laptop: click Paste Invite Link."),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(LIGHT_INK_MUTED))
                                                .child(qr_str),
                                        ),
                                ),
                        )
                    })
                    // Apple Storage-style visual breakdown bar (My Data vs Others vs Parity)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(10.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgb(LIGHT_WELL))
                                    .flex()
                                    .flex_row()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(my_pct / 100.0))
                                            .bg(rgb(APPLE_BLUE)),
                                    )
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(oth_pct / 100.0))
                                            .bg(rgb(ACCENT_VIOLET)),
                                    )
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(par_pct / 100.0))
                                            .bg(rgb(APPLE_AMBER)),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child(format!(
                                        "My data: {} ({} files) · Others: {} ({} files) · Parity: {}",
                                        format_bytes(st.my_data_bytes),
                                        st.my_file_count,
                                        format_bytes(st.others_data_bytes),
                                        st.others_file_count,
                                        format_bytes(st.parity_and_meta_bytes),
                                    ))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .child(format!(
                                                "{} / {cap_lbl}",
                                                format_bytes(st.total_local_bytes)
                                            )),
                                    ),
                            ),
                    )
                    .child(quota_row),
            );
        }
        page.child(groups_card)
    }

    /// Everyday View 3: Apple System Settings-style Backup & Safety (ZERO broken flex wrapping!).
    pub(crate) fn render_everyday_safety_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let topo_nodes = self.topology_nodes();
        let alive = topo_nodes.iter().filter(|n| n.state == NodeState::Alive).count();
        let total = topo_nodes.len();
        let offline = total.saturating_sub(alive);
        let losses = self.status.durability.max_simultaneous_losses;
        let phrase_copy = self.vault_info.recovery_phrase.clone();
        let words: Vec<String> = self
            .vault_info
            .recovery_phrase
            .split(|c: char| c.is_whitespace() || c == '-')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_6()
            .w_full()
            .max_w(px(1020.0))
            .mx_auto();

        // Title
        page = page.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .w_full()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(LIGHT_INK_PRIMARY))
                        .child("Backup & Safety"),
                )
                .child(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(rgb(LIGHT_INK_SECONDARY))
                        .child("Monitor your backup protection, connected devices, and private recovery key."),
                ),
        );

        // 1. Hero Protection Sheet + 3-Stat Summary Row (explicit w_full + flex_1 + min_w_0!)
        let healthy = offline == 0 && alive > 1 && losses > 0;
        page = page.child(
            light_sheet()
                .p_6()
                .gap_5()
                .child(
                    div()
                        .w_full()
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
                                .gap_4()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .h(px(46.0))
                                        .rounded(px(13.0))
                                        .flex_shrink_0()
                                        .bg(rgba(if healthy {
                                            APPLE_GREEN_TINT
                                        } else {
                                            APPLE_AMBER_TINT
                                        }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(if healthy {
                                            APPLE_GREEN
                                        } else {
                                            APPLE_AMBER
                                        }))
                                        .child(if healthy { "✓" } else { "!" }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_lg()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                                .child(if alive <= 1 || losses == 0 {
                                                    "Single Device (Connect a 2nd Device for Redundancy)"
                                                } else if offline == 0 {
                                                    "Your files are safely backed up"
                                                } else {
                                                    "Some devices are offline: files remain safe"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_xs()
                                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                                .child(if alive <= 1 || losses == 0 {
                                                    "Encrypted locally on 1 device. Connect another Mac, phone, or Cloud Witness so files survive hardware failure.".to_string()
                                                } else {
                                                    format!(
                                                        "End-to-end encrypted across {alive} of {total} connected devices. Even if {losses} device{} stop working at once, nothing is lost.",
                                                        if losses == 1 { "" } else { "s" }
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("ev-check-files-now")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px_4()
                                .py(px(8.0))
                                .rounded_full()
                                .bg(rgb(LIGHT_WELL))
                                .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_heal_swarm(cx);
                                }))
                                .child("Verify Backups"),
                        ),
                )
                .child(div().w_full().h(px(1.0)).bg(rgba(LIGHT_RIM_SUBTLE)))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_MUTED))
                                        .child("Connected Devices"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child(format!("{alive} of {total} Online")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_MUTED))
                                        .child("Device Failure Protection"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child(format!("Survives {losses} Lost Devices")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_MUTED))
                                        .child("Privacy Encryption"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(APPLE_GREEN))
                                        .child("AES-256 Active"),
                                ),
                        ),
                ),
        );

        // 2. Connected Devices Sheet (clean 2-column rows)
        let mut dev_grid = div().w_full().flex().flex_col().gap_2();
        for pair in topo_nodes.chunks(2) {
            let mut row = div().w_full().flex().flex_row().gap_3();
            for n in pair {
                let up = n.state == NodeState::Alive;
                let aging = n.device_profile.is_aging();
                let client_only = !n.device_profile.storage_eligible;
                let status_pill = if !up {
                    light_pill("Offline", APPLE_RED_TINT, APPLE_RED)
                } else if client_only {
                    light_pill("Online · Viewing Only", 0x0000000a, LIGHT_INK_SECONDARY)
                } else if aging {
                    light_pill("Online · Older Device", APPLE_AMBER_TINT, APPLE_AMBER)
                } else {
                    light_pill("Online · Backed Up", APPLE_GREEN_TINT, APPLE_GREEN)
                };

                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_4()
                        .py_3()
                        .rounded(px(12.0))
                        .bg(rgb(LIGHT_SIDEBAR))
                        .border_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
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
                                .gap_3()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(if !up {
                                            APPLE_RED
                                        } else if aging {
                                            APPLE_AMBER_DOT
                                        } else {
                                            APPLE_GREEN_DOT
                                        })),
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
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                                .child(n.device_profile.model_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_xs()
                                                .text_color(rgb(LIGHT_INK_MUTED))
                                                .child(if !up {
                                                    format!(
                                                        "Last seen {}",
                                                        format_last_seen_ago(n.last_heartbeat)
                                                    )
                                                } else if client_only {
                                                    "Access only".to_string()
                                                } else {
                                                    format!(
                                                        "{} stored",
                                                        format_bytes(n.bytes_stored)
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .child(status_pill),
                );
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            dev_grid = dev_grid.child(row);
        }

        page = page.child(
            light_sheet()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child("Connected Devices"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_SECONDARY))
                                        .child("Computers holding encrypted backup copies of your drive."),
                                ),
                        )
                        .child(light_pill(
                            format!("{alive} Online"),
                            APPLE_GREEN_TINT,
                            APPLE_GREEN,
                        )),
                )
                .child(dev_grid),
        );

        // 3. Cryptographic User Identity ("Link My Devices") + 16 Recovery Words Sheet
        let identity_uri_copy = self.vault_info.identity_uri.clone();
        let mut word_grid = div().w_full().flex().flex_col().gap_2();
        for (row_idx, chunk) in words.chunks(4).enumerate() {
            let mut wrow = div().w_full().flex().flex_row().gap_2();
            for (col_idx, w) in chunk.iter().enumerate() {
                let num = row_idx * 4 + col_idx + 1;
                wrow = wrow.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(rgb(LIGHT_SIDEBAR))
                        .border_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_MUTED))
                                .child(format!("{num}.")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .child(w.clone()),
                        ),
                );
            }
            word_grid = word_grid.child(wrow);
        }

        let mut id_sheet = light_sheet()
            .p_5()
            .gap_4()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(LIGHT_INK_PRIMARY))
                                            .child("Link My Devices (Same User Identity)"),
                                    )
                                    .child(light_pill(
                                        format!(
                                            "{} · {}",
                                            self.vault_info.display_name, self.vault_info.owner_id
                                        ),
                                        APPLE_BLUE_TINT,
                                        APPLE_BLUE,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Scan this QR on your iPhone or iPad to share your 16-word Vault Identity. All your own devices open your Private Lockbox and count together as My data."),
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
                                    .id("ev-toggle-qr")
                                    .cursor_pointer()
                                    .px_4()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(APPLE_BLUE))
                                    .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_identity_qr = !this.show_identity_qr;
                                        cx.notify();
                                    }))
                                    .child(if self.show_identity_qr {
                                        "Hide QR Code"
                                    } else {
                                        "Show Pairing QR"
                                    }),
                            )
                            .child(
                                div()
                                    .id("ev-copy-id-link")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(LIGHT_WELL))
                                    .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_copy_text(
                                            identity_uri_copy.clone(),
                                            "Pairing link copied (paste on your iPhone/Mac to link devices)",
                                            cx,
                                        );
                                    }))
                                    .child("Copy Link"),
                            )
                            .child(
                                div()
                                    .id("ev-copy-words")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(LIGHT_WELL))
                                    .hover(|s| s.bg(rgba(APPLE_BLUE_TINT)).text_color(rgb(APPLE_BLUE)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_copy_text(
                                            phrase_copy.clone(),
                                            "16 recovery words copied",
                                            cx,
                                        );
                                    }))
                                    .child("Copy 16 Words"),
                            ),
                    ),
            );

        if self.show_identity_qr {
            id_sheet = id_sheet.child(
                div()
                    .w_full()
                    .p_4()
                    .rounded(px(14.0))
                    .bg(rgb(LIGHT_SIDEBAR))
                    .border_1()
                    .border_color(rgba(LIGHT_RIM_SUBTLE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_5()
                    .child(render_qr_code(&self.vault_info.identity_uri, 224.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child("Scan with S3-Hive on iPhone"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Open S3-Hive on iPhone -> Lab & Safety -> Link My Devices -> Scan QR Code. Existing Private Lockbox files on your iPhone migrate automatically with zero data loss."),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(APPLE_AMBER))
                                    .child("Keep this QR private: only scan it with your own devices."),
                            ),
                    ),
            );
        }

        page = page.child(
            id_sheet
                .child(word_grid)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(self.render_light_input_field(
                            "ev-recover-input",
                            ActiveInput::VaultRecover,
                            &self.input_vault_phrase,
                            "Linking this Mac? Paste s3fly://identity?... or your 16 recovery words...",
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .id("ev-recover-submit")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px_4()
                                .py(px(9.0))
                                .rounded_full()
                                .bg(rgb(APPLE_BLUE))
                                .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_submit_vault_recover(cx);
                                }))
                                .child("Link Device"),
                        ),
                ),
        );

        // 3b. Automatic Folder Sync Card
        let mut sync_card = light_sheet()
            .p_5()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child("Automatic Folder Sync"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(LIGHT_INK_SECONDARY))
                                    .child("Keep any local Finder folder synced automatically with your active Space."),
                            ),
                    )
                    .child(
                        div()
                            .id("ev-add-sync-folder")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px_4()
                            .py(px(7.0))
                            .rounded_full()
                            .bg(rgb(APPLE_BLUE))
                            .hover(|s| s.bg(rgb(APPLE_BLUE_HOVER)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_pick_and_add_sync_folder(cx);
                            }))
                            .child("+ Add Sync Folder"),
                    ),
            );
        if self.sync_folders.is_empty() {
            sync_card = sync_card.child(
                div()
                    .text_xs()
                    .text_color(rgb(LIGHT_INK_MUTED))
                    .child("No sync folders configured yet. Pick a folder to keep it backed up in real time."),
            );
        } else {
            for (sidx, rule) in self.sync_folders.iter().enumerate() {
                let rid_sync = rule.id.clone();
                let rid_tog = rule.id.clone();
                let rid_rem = rule.id.clone();
                let next_en = !rule.enabled;
                let conflict_note = if rule.last_conflicts > 0 {
                    format!(" | {} conflict copies saved", rule.last_conflicts)
                } else {
                    String::new()
                };
                sync_card = sync_card.child(
                    div()
                        .id(SharedString::from(format!("ev-sf-{sidx}")))
                        .w_full()
                        .px_4()
                        .py_3()
                        .rounded(px(12.0))
                        .bg(rgb(LIGHT_SIDEBAR))
                        .border_1()
                        .border_color(rgba(LIGHT_RIM_SUBTLE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .child(rule.local_path.display().to_string()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_SECONDARY))
                                        .child(format!(
                                            "{} ({}) | {} up, {} down{conflict_note}",
                                            humanize_space_name(&rule.bucket),
                                            rule.scope.short_label(),
                                            rule.last_uploaded,
                                            rule.last_downloaded
                                        )),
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
                                        .id(SharedString::from(format!("ev-sf-run-{sidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(rgb(LIGHT_CARD))
                                        .border_1()
                                        .border_color(rgba(LIGHT_RIM))
                                        .text_xs()
                                        .text_color(rgb(APPLE_BLUE))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_run_sync_folder(rid_sync.clone(), cx);
                                        }))
                                        .child("Sync Now"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ev-sf-tog-{sidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(rgb(LIGHT_WELL))
                                        .text_xs()
                                        .text_color(rgb(LIGHT_INK_PRIMARY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_toggle_sync_folder(&rid_tog, next_en, cx);
                                        }))
                                        .child(if rule.enabled { "Pause" } else { "Resume" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ev-sf-rm-{sidx}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(rgba(APPLE_RED_TINT))
                                        .text_xs()
                                        .text_color(rgb(APPLE_RED))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_remove_sync_folder(&rid_rem, cx);
                                        }))
                                        .child("Remove"),
                                ),
                        ),
                );
            }
        }
        page = page.child(sync_card);

        // 4. Clean 3-Card View Selector
        let mut mode_row = div().w_full().flex().flex_row().gap_3();
        for (mode, id, title, desc) in [
            (
                UserMode::Everyday,
                "ev-pick-everyday",
                "Everyday",
                "Light, distraction-free personal drive built for everyday files and family sharing.",
            ),
            (
                UserMode::Simple,
                "ev-pick-standard",
                "Standard",
                "Dark studio interface with the live 3D Hive map and device reliability telemetry.",
            ),
            (
                UserMode::Tech,
                "ev-pick-pro",
                "Pro Workbench",
                "Full S3 engineering console with AI Cortex, Immune defense, and REST API tools.",
            ),
        ] {
            let active = self.mode == mode;
            mode_row = mode_row.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .p_4()
                    .rounded(px(12.0))
                    .bg(if active {
                        rgba(APPLE_BLUE_TINT)
                    } else {
                        rgb(LIGHT_SIDEBAR).into()
                    })
                    .hover(|s| s.bg(rgb(LIGHT_HOVER)))
                    .border_1()
                    .border_color(if active {
                        rgb(APPLE_BLUE).into()
                    } else {
                        rgba(LIGHT_RIM_SUBTLE)
                    })
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_mode(mode, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(LIGHT_INK_PRIMARY))
                                    .child(title),
                            )
                            .child(if active {
                                light_pill("Active", APPLE_BLUE_TINT, APPLE_BLUE)
                            } else {
                                light_pill("Switch", 0x0000000a, LIGHT_INK_SECONDARY)
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(rgb(LIGHT_INK_SECONDARY))
                            .child(desc),
                    ),
            );
        }

        page.child(
            light_sheet()
                .p_5()
                .gap_3()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(LIGHT_INK_PRIMARY))
                                .child("Appearance & Workspace"),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_xs()
                                .text_color(rgb(LIGHT_INK_SECONDARY))
                                .child("Switch anytime between Everyday Light, Standard Dark, and Pro Workbench."),
                        ),
                )
                .child(mode_row),
        )
    }
}
