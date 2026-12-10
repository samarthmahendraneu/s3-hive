use crate::hive_canvas::render_hive_canvas;
use crate::icons_3d::render_3d_upload_prism;
use crate::theme::*;
use crate::{ActiveInput, GroupFormMode, NavTab, S3FlyDesktopApp, UserMode};
use gpui::{
    div, prelude::*, px, rgb, rgba, Context, ExternalPaths, FontWeight, IntoElement, SharedString,
};
use s3_fly_core::{GroupDevice, NodeState, OrganismEventKind, StorageVisibility, VersioningState};

/// Human-friendly, truthful device transport label (never leaks `http://127.0.0.1:0`!).
fn format_device_transport(dev: &GroupDevice) -> String {
    if dev.is_local {
        return "This Mac · LAN".to_string();
    }
    let has_real_lan = (dev.addr.starts_with("http://") || dev.addr.starts_with("https://"))
        && !dev.addr.contains("127.0.0.1")
        && !dev.addr.contains("localhost")
        && !dev.addr.contains(":0");
    if dev.iroh_node_id.is_some() && has_real_lan {
        "Wi-Fi LAN + iroh QUIC".to_string()
    } else if dev.iroh_node_id.is_some() || dev.transport == "iroh-quic" {
        "iroh QUIC · 5G+ / Wi-Fi".to_string()
    } else if has_real_lan {
        dev.addr
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .to_string()
    } else {
        "P2P Mesh".to_string()
    }
}

impl S3FlyDesktopApp {
    /// Clean Aero Hive 3D native keyboard input box with electric-blue focus ring & blinking cursor.
    pub(crate) fn render_input_field(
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
            .px_3()
            .py(px(7.0))
            .rounded(px(9.0))
            .bg(rgb(SURFACE_WELL))
            .border_1()
            .border_color(if focused {
                rgb(ACCENT_BLUE)
            } else {
                rgba(RIM_MEDIUM)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_input(target, window, cx);
            }))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(if value.is_empty() && !focused {
                        INK_MUTED
                    } else {
                        INK_PRIMARY
                    }))
                    .child(shown),
            )
    }

    // =========================================================================
    // VIEW 1: Files & Folder Browser (Split-Pane Tree + Breadcrumbs + Preview + Storage Tiers)
    // =========================================================================
    pub(crate) fn render_buckets_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tech = self.is_tech();
        let bucket_name = self.selected_bucket.clone();
        let bucket_cfg = self
            .buckets
            .iter()
            .find(|b| b.name == bucket_name)
            .cloned();

        let versioning_on = bucket_cfg
            .as_ref()
            .map(|b| b.versioning == VersioningState::Enabled)
            .unwrap_or(false);
        let sse_on = bucket_cfg
            .as_ref()
            .map(|b| b.encryption.enabled)
            .unwrap_or(true);
        let rs_label = bucket_cfg
            .as_ref()
            .map(|b| b.erasure_profile.label())
            .unwrap_or_else(|| "RS(6,4)".into());
        let active_scope = self.active_scope;
        let is_pol = self.is_pollinator_preview();
        let common_cnt = self.browse.as_ref().map(|b| b.common_count).unwrap_or(0);
        let priv_cnt = self.browse.as_ref().map(|b| b.private_count).unwrap_or(0);
        let local_cnt = self.browse.as_ref().map(|b| b.local_count).unwrap_or(0);

        let total_files = self
            .browse
            .as_ref()
            .map(|b| b.total_files)
            .unwrap_or(0);
        let total_space_bytes: u64 = self
            .browse
            .as_ref()
            .map(|b| b.total_bytes)
            .unwrap_or(0);

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.action_upload_paths(paths.paths().to_vec(), cx);
            }));

        if is_pol {
            let v_name = self.current_viewer().display_name;
            page = page.child(
                glass_panel()
                    .px_4()
                    .py_3()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_color(rgba(TINT_CYAN_BD))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .child(soft_chip("Pollinator Guest", TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(INK_PRIMARY))
                                    .child(format!(
                                        "Viewing as {v_name} — ONLY Common shared files are visible; Private & Local are hidden!"
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("exit-pollinator-preview")
                            .cursor_pointer()
                            .px_3()
                            .py(px(5.0))
                            .rounded(px(7.0))
                            .bg(rgba(TINT_GOLD_BG))
                            .hover(|s| s.bg(rgba(TINT_GOLD_BD)))
                            .border_1()
                            .border_color(rgba(TINT_GOLD_BD))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_HONEY))
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_toggle_pollinator_preview(cx);
                            }))
                            .child("Exit Guest View"),
                    ),
            );
        }

        // Strict 3-Lane Privacy Filter & Upload Switcher (Common != Private != Local!)
        let mut hdr_right = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(3.0))
                    .rounded(px(9.0))
                    .bg(rgb(SURFACE_WELL))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .child(
                        div()
                            .id("vis-common")
                            .cursor_pointer()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(if active_scope == StorageVisibility::Common {
                                rgba(TINT_GREEN_BG)
                            } else {
                                rgba(0x00000000)
                            })
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if active_scope == StorageVisibility::Common {
                                ACCENT_EMERALD
                            } else {
                                INK_MUTED
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_set_scope(StorageVisibility::Common, cx);
                            }))
                            .child(format!("Common ({common_cnt})")),
                    )
                    .child(
                        div()
                            .id("vis-vault")
                            .cursor_pointer()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(if active_scope == StorageVisibility::PrivateVault {
                                rgba(TINT_VIOLET_BG)
                            } else {
                                rgba(0x00000000)
                            })
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if active_scope == StorageVisibility::PrivateVault {
                                ACCENT_VIOLET
                            } else {
                                INK_MUTED
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_set_scope(StorageVisibility::PrivateVault, cx);
                            }))
                            .child(if is_pol {
                                "Private (Locked)".to_string()
                            } else {
                                format!("Private · Only Me ({priv_cnt})")
                            }),
                    )
                    .child(
                        div()
                            .id("vis-local")
                            .cursor_pointer()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(if active_scope == StorageVisibility::LocalOnly {
                                rgba(TINT_CYAN_BG)
                            } else {
                                rgba(0x00000000)
                            })
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if active_scope == StorageVisibility::LocalOnly {
                                ACCENT_CYAN
                            } else {
                                INK_MUTED
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_set_scope(StorageVisibility::LocalOnly, cx);
                            }))
                            .child(if is_pol {
                                "Local (Locked)".to_string()
                            } else {
                                format!("Local ({local_cnt})")
                            }),
                    ),
            )
            .child(
                div()
                    .id("hdr-new-folder")
                    .cursor_pointer()
                    .px_3()
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .bg(rgba(GLASS_BTN_BG))
                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK_PRIMARY))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_new_folder = !this.show_new_folder;
                        if this.show_new_folder {
                            this.focus_input(ActiveInput::NewFolder, window, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .child("+ Folder"),
            );

        if tech {
            hdr_right = hdr_right.child(
                div()
                    .id("hdr-bucket-rules")
                    .cursor_pointer()
                    .px_3()
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .bg(if self.show_bucket_settings {
                        rgba(TINT_BLUE_BG)
                    } else {
                        rgba(GLASS_BTN_BG)
                    })
                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                    .border_1()
                    .border_color(if self.show_bucket_settings {
                        rgba(TINT_BLUE_BD)
                    } else {
                        rgba(RIM_SUBTLE)
                    })
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK_PRIMARY))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_bucket_settings = !this.show_bucket_settings;
                        cx.notify();
                    }))
                    .child("Bucket Rules"),
            );
        }

        let (v_bg, v_bd, v_ink) = match active_scope {
            StorageVisibility::Common => (TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD),
            StorageVisibility::PrivateVault => (TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET),
            StorageVisibility::LocalOnly => (TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN),
        };

        page = page.child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_4()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .whitespace_nowrap()
                                        .child(bucket_name.clone()),
                                )
                                .child(soft_chip(active_scope.label(), v_bg, v_bd, v_ink)),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child(format!(
                                    "{} {} in this lane · {} stored · {}",
                                    total_files,
                                    if tech { "objects" } else { "files" },
                                    format_bytes(total_space_bytes),
                                    if active_scope.is_private_vault() {
                                        "Only visible & decryptable by YOU · RS shards replicated across newer devices"
                                    } else if active_scope == StorageVisibility::Common {
                                        "Shared with family/friend group & Pollinator guests · 11+ nines durability"
                                    } else {
                                        "Stored strictly on this Mac only · never synced or shown to guests"
                                    }
                                )),
                        ),
                )
                .child(hdr_right),
        );

        // Collapsible Create New Space bar (triggered by "+ New" in left rail)
        if self.show_new_space {
            let mut hive_row = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .child("Belongs to Hive:"),
                );
            for (hidx, ov) in self.groups.iter().enumerate() {
                let gid = ov.group.id.clone();
                let sel = self.new_space_vis != StorageVisibility::LocalOnly
                    && self.new_space_group_id.as_deref() == Some(gid.as_str());
                hive_row = hive_row.child(
                    div()
                        .id(SharedString::from(format!("ns-hive-{hidx}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.new_space_group_id = Some(gid.clone());
                            if this.new_space_vis == StorageVisibility::LocalOnly {
                                this.new_space_vis = StorageVisibility::Common;
                            }
                            cx.notify();
                        }))
                        .child(if sel {
                            soft_chip(ov.group.name.clone(), TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                        } else {
                            neutral_chip(ov.group.name.clone())
                        }),
                );
            }
            let loc_sel = self.new_space_vis == StorageVisibility::LocalOnly
                || self.new_space_group_id.is_none();
            hive_row = hive_row.child(
                div()
                    .id("ns-hive-local")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_space_group_id = None;
                        this.new_space_vis = StorageVisibility::LocalOnly;
                        cx.notify();
                    }))
                    .child(if loc_sel {
                        soft_chip("This Mac Only", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                    } else {
                        neutral_chip("This Mac Only")
                    }),
            );

            page = page.child(
                glass_panel()
                    .px_5()
                    .py_4()
                    .gap_3()
                    .border_color(rgba(TINT_BLUE_BD))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("Create New Space / S3 Bucket"),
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
                                            .id("ns-vis-common")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_space_vis = StorageVisibility::Common;
                                                if this.new_space_group_id.is_none() {
                                                    this.new_space_group_id = this.groups.first().map(|g| g.group.id.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(if self.new_space_vis == StorageVisibility::Common {
                                                soft_chip("Shared in Hive", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                                            } else {
                                                neutral_chip("Shared in Hive")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("ns-vis-vault")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_space_vis = StorageVisibility::PrivateVault;
                                                if this.new_space_group_id.is_none() {
                                                    this.new_space_group_id = this.groups.first().map(|g| g.group.id.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(if self.new_space_vis == StorageVisibility::PrivateVault {
                                                soft_chip("Private Vault (ZK)", TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET)
                                            } else {
                                                neutral_chip("Private Vault (ZK)")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("ns-vis-local")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_space_vis = StorageVisibility::LocalOnly;
                                                this.new_space_group_id = None;
                                                cx.notify();
                                            }))
                                            .child(if self.new_space_vis == StorageVisibility::LocalOnly {
                                                soft_chip("Local Only", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                                            } else {
                                                neutral_chip("Local Only")
                                            }),
                                    ),
                            ),
                    )
                    .child(hive_row)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .child(self.render_input_field(
                                "inp-new-space",
                                ActiveInput::NewSpace,
                                &self.input_space,
                                "Type space name (e.g. family-photos or my-private-vault) & press Enter...",
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("btn-submit-new-space")
                                    .cursor_pointer()
                                    .px_4()
                                    .py(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_BLUE))
                                    .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_ON_ACCENT))
                                    .flex_shrink_0()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_submit_new_space(cx);
                                    }))
                                    .child("Create Space"),
                            ),
                    ),
            );
        }

        // Collapsible Create Folder bar
        if self.show_new_folder {
            page = page.child(
                glass_panel()
                    .px_5()
                    .py_3()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .border_color(rgba(TINT_GOLD_BD))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_HONEY))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(format!("New folder in {}/{}:", bucket_name, self.current_prefix)),
                    )
                    .child(self.render_input_field(
                        "inp-new-folder",
                        ActiveInput::NewFolder,
                        &self.input_folder,
                        "e.g. photos/vacation-2026 (press Enter)",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .id("btn-submit-new-folder")
                            .cursor_pointer()
                            .px_4()
                            .py(px(6.0))
                            .rounded_full()
                            .bg(rgb(ACCENT_BLUE))
                            .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_ON_ACCENT))
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_submit_new_folder(cx);
                            }))
                            .child("Create"),
                    ),
            );
        }

        // Optional collapsible Bucket Rules strip (Tech mode)
        if tech && self.show_bucket_settings {
            let b_ver = bucket_name.clone();
            let b_sse = bucket_name.clone();
            let b_demo = bucket_name.clone();
            page = page.child(
                glass_panel()
                    .px_5()
                    .py_3()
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
                            .child(neutral_chip(format!("Erasure {rs_label}")))
                            .child(if versioning_on {
                                soft_chip("Versioning On", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                            } else {
                                neutral_chip("Versioning Off")
                            })
                            .child(if sse_on {
                                soft_chip("AES-256-GCM", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                            } else {
                                neutral_chip("Unencrypted")
                            }),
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
                                    .id("btn-toggle-ver")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .border_1()
                                    .border_color(rgba(RIM_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_toggle_versioning(&b_ver, cx);
                                    }))
                                    .child(if versioning_on { "Suspend Versioning" } else { "Enable Versioning" }),
                            )
                            .child(
                                div()
                                    .id("btn-toggle-sse")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .border_1()
                                    .border_color(rgba(RIM_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_toggle_encryption(&b_sse, cx);
                                    }))
                                    .child(if sse_on { "Disable SSE" } else { "Enable SSE" }),
                            )
                            .child(
                                div()
                                    .id("btn-demo-file")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .border_1()
                                    .border_color(rgba(RIM_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_upload_demo(&b_demo, cx);
                                    }))
                                    .child("+ Sample File"),
                            ),
                    ),
            );
        }

        // Hero 3D Upload Vault Dropzone (Compass × Apple Arcade floating 3D sculpture)
        let drop_sub = if tech {
            format!(
                "Encrypts with {} and protects ({}) across {} active hosts ({:.1} nines effective durability).",
                if sse_on { "AES-256-GCM" } else { "Plain" },
                rs_label,
                self.status.alive_nodes,
                self.status.durability.effective_durability_nines
            )
        } else {
            format!(
                "Drag files or folders anywhere onto this window — encrypted automatically across your {}-cell hive.",
                self.status.alive_nodes
            )
        };

        page = page.child(
            div()
                .id("upload-dropzone")
                .cursor_pointer()
                .w_full()
                .flex_shrink_0()
                .px_5()
                .py_4()
                .rounded(px(16.0))
                .bg(rgb(LIGHT_DROP_BG))
                .hover(|s| s.bg(rgb(0xe6f2ff)).border_color(rgb(ACCENT_BLUE)))
                .border_1()
                .border_color(rgba(LIGHT_DROP_BD))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.action_pick_and_upload_files(cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_4()
                        .flex_1()
                        .min_w_0()
                        .child(render_3d_upload_prism(self.anim_time()))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w_full()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!(
                                            "Drop files or folders into '{}' — or click to browse Finder",
                                            bucket_name
                                        )),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child(drop_sub),
                                ),
                        ),
                )
                .child(
                    div()
                        .px_4()
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(rgba(GLASS_BTN_BG))
                        .border_1()
                        .border_color(rgba(RIM_MEDIUM))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_PRIMARY))
                        .flex_shrink_0()
                        .child("Choose Files..."),
                ),
        );

        // Non-blocking Live Transfer Progress Card
        if let Some(tp) = self.core.active_transfer() {
            page = page.child(
                glass_panel()
                    .px_5()
                    .py_4()
                    .gap_2()
                    .border_color(rgba(TINT_BLUE_BD))
                    .child(
                        div()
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
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(rgb(ACCENT_HONEY)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(INK_PRIMARY))
                                            .child(tp.title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ACCENT_BLUE))
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .child(format!("{:.0}%", tp.fraction * 100.0)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(rgb(INK_SECONDARY))
                            .child(tp.detail),
                    )
                    .child(progress_meter(tp.fraction, ACCENT_BLUE)),
            );
        }

        // Live Background Burst-Sync Progress Strip (shows parallel shard burst after upload)
        let active_syncs = self.core.active_syncs();
        if !active_syncs.is_empty() {
            let mut sync_panel = glass_panel().px_5().py_4().gap_3();
            for (sidx, sp) in active_syncs.iter().take(4).enumerate() {
                let stage_lbl = match sp.stage.as_str() {
                    "synced" => "Protected across Hive".to_string(),
                    "rebalancing" => "Optimizing durability placement...".to_string(),
                    _ => format!(
                        "Burst-syncing ({}/{} shards)...",
                        sp.shards_pushed, sp.shards_total
                    ),
                };
                let color = if sp.stage == "synced" {
                    ACCENT_EMERALD
                } else {
                    ACCENT_BLUE
                };
                sync_panel = sync_panel.child(
                    div()
                        .id(SharedString::from(format!("pro-sync-row-{sidx}")))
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
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("{} · {stage_lbl}", sp.key)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(color))
                                        .flex_shrink_0()
                                        .child(format!("{:.0}%", sp.fraction * 100.0)),
                                ),
                        )
                        .child(progress_meter(
                            f64::from(sp.fraction.clamp(0.0, 1.0)),
                            color,
                        )),
                );
            }
            page = page.child(sync_panel);
        }

        // Dismissible Share Link Panel (Hive-native access + non-localhost LAN URL)
        if let Some(link) = self.share_link.clone() {
            let dl_u = link.download_url.clone();
            let pv_u = link.preview_url.clone();
            let hive_inv = link.hive_invite_uri.clone();
            let note = match &link.hive_name {
                Some(hn) => format!(
                    "Hive members in '{hn}' open this file automatically via Hive Name + Passcode (5G+ & Wi-Fi). Or share the 5-min Wi-Fi link:"
                ),
                None => "Direct 5-minute LAN download link (works for devices on the same Wi-Fi):".to_string(),
            };
            let mut btns = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0();
            if let Some(inv) = hive_inv {
                btns = btns.child(
                    div()
                        .id("share-copy-hive")
                        .cursor_pointer()
                        .px_3()
                        .py(px(5.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_ON_ACCENT))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_text(
                                inv.clone(),
                                "Copied Hive invite link (works over 5G+ & Wi-Fi)",
                                cx,
                            );
                        }))
                        .child("Copy Hive Invite"),
                );
            }
            let has_hive_invite = link.hive_invite_uri.is_some();
            btns = btns
                .child(
                    div()
                        .id("share-copy-dl")
                        .cursor_pointer()
                        .px_3()
                        .py(px(5.0))
                        .rounded_full()
                        .bg(if has_hive_invite {
                            rgba(GLASS_BTN_BG)
                        } else {
                            rgb(ACCENT_BLUE)
                        })
                        .hover(move |s| {
                            if has_hive_invite {
                                s.bg(rgba(GLASS_BTN_HOVER))
                            } else {
                                s.bg(rgb(ACCENT_BLUE_HOVER))
                            }
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if has_hive_invite {
                            INK_PRIMARY
                        } else {
                            INK_ON_ACCENT
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_text(
                                dl_u.clone(),
                                "Copied 5-min Wi-Fi download link",
                                cx,
                            );
                        }))
                        .child("Copy Wi-Fi Link"),
                )
                .child(
                    div()
                        .id("share-copy-pv")
                        .cursor_pointer()
                        .px_3()
                        .py(px(5.0))
                        .rounded(px(7.0))
                        .bg(rgba(GLASS_BTN_BG))
                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .text_xs()
                        .text_color(rgb(INK_SECONDARY))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_copy_text(
                                pv_u.clone(),
                                "Copied inline browser preview link",
                                cx,
                            );
                        }))
                        .child("Preview Link"),
                )
                .child(
                    div()
                        .id("share-dismiss")
                        .cursor_pointer()
                        .px_2()
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                        .text_xs()
                        .text_color(rgb(INK_MUTED))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.share_link = None;
                            cx.notify();
                        }))
                        .child("×"),
                );

            page = page.child(
                glass_panel()
                    .px_5()
                    .py_4()
                    .gap_3()
                    .border_color(rgba(TINT_BLUE_BD))
                    .child(
                        div()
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
                                    .child(soft_chip(
                                        if link.hive_name.is_some() {
                                            "Hive Share"
                                        } else {
                                            "Wi-Fi Link · 5m"
                                        },
                                        TINT_BLUE_BG,
                                        TINT_BLUE_BD,
                                        ACCENT_BLUE,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(INK_PRIMARY))
                                            .child(link.key.clone()),
                                    ),
                            )
                            .child(btns),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(rgb(INK_SECONDARY))
                            .child(note),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.0))
                            .bg(rgb(SURFACE_WELL))
                            .border_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(INK_MUTED))
                            .child(link.download_url),
                    ),
            );
        }

        // =====================================================================
        // Split-Pane Folder File Browser (Folder Tree + Breadcrumb List + Quick Preview!)
        // =====================================================================
        let browse_opt = self.browse.clone();
        let mut tree_card = glass_panel().w(px(192.0)).p_3().gap_1().child(
            div()
                .px_2()
                .pb_2()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .child("FOLDERS"),
                )
                .child(
                    div()
                        .id("tree-new-dir")
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_BLUE))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_new_folder = true;
                            this.focus_input(ActiveInput::NewFolder, window, cx);
                        }))
                        .child("+"),
                ),
        );

        let root_active = self.current_prefix.is_empty();
        tree_card = tree_card.child(
            div()
                .id("tree-root")
                .cursor_pointer()
                .flex_shrink_0()
                .px_2()
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(if root_active {
                    rgba(TINT_BLUE_BG)
                } else {
                    rgba(0x00000000)
                })
                .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                .text_xs()
                .font_weight(if root_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if root_active {
                    INK_PRIMARY
                } else {
                    INK_SECONDARY
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.action_open_folder("", cx);
                }))
                .child(format!("/ {}", bucket_name)),
        );

        if let Some(br) = &browse_opt {
            for (fidx, fpath) in br.all_folder_paths.iter().enumerate() {
                let active = self.current_prefix == *fpath;
                let depth = fpath.split('/').filter(|s| !s.is_empty()).count().saturating_sub(1);
                let label = fpath
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(fpath)
                    .to_string();
                let target_p = fpath.clone();
                tree_card = tree_card.child(
                    div()
                        .id(SharedString::from(format!("tree-dir-{fidx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .pl(px(10.0 + (depth as f32) * 12.0))
                        .pr_2()
                        .py(px(5.0))
                        .rounded(px(7.0))
                        .bg(if active {
                            rgba(TINT_BLUE_BG)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| s.bg(rgba(GLASS_BTN_BG)))
                        .w_full()
                        .truncate()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if active {
                            INK_PRIMARY
                        } else {
                            INK_SECONDARY
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_open_folder(&target_p, cx);
                        }))
                        .child(format!("▸ {label}")),
                );
            }
        }

        // Center File & Folder Table with Breadcrumb Header
        let mut crumb_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .flex_1()
            .min_w_0();

        if let Some(br) = &browse_opt {
            for (cidx, crumb) in br.breadcrumbs.iter().enumerate() {
                if cidx > 0 {
                    crumb_row = crumb_row.child(
                        div()
                            .text_xs()
                            .text_color(rgb(INK_MUTED))
                            .child("/"),
                    );
                }
                let is_last = cidx + 1 == br.breadcrumbs.len();
                let target = crumb.prefix.clone();
                crumb_row = crumb_row.child(
                    div()
                        .id(SharedString::from(format!("crumb-{cidx}")))
                        .cursor_pointer()
                        .px_2()
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                        .text_xs()
                        .whitespace_nowrap()
                        .font_weight(if is_last {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if is_last {
                            INK_PRIMARY
                        } else {
                            INK_SECONDARY
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_open_folder(&target, cx);
                        }))
                        .child(crumb.label.clone()),
                );
            }
        }

        let folder_count = browse_opt.as_ref().map(|b| b.folders.len()).unwrap_or(0);
        let file_count = browse_opt.as_ref().map(|b| b.files.len()).unwrap_or(0);

        let mut table = glass_panel()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex_shrink_0()
                    .bg(rgb(SURFACE_WELL))
                    .border_b_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(crumb_row)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_MUTED))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(format!("{folder_count} folders · {file_count} files")),
                    ),
            );

        if let Some(br) = browse_opt {
            if br.vault_locked {
                table = table.child(
                    div()
                        .p_8()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(soft_chip(
                            "Zero-Knowledge Vault · Locked",
                            TINT_VIOLET_BG,
                            TINT_VIOLET_BD,
                            ACCENT_VIOLET,
                        ))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child("Private Vault Owned by Another Group Member"),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child(format!(
                                    "Your Mac is hosting {} opaque encrypted shards ({}) for group durability. Neither filenames nor contents are readable without the owner's recovery phrase.",
                                    br.peer_vault_shards_hosted,
                                    format_bytes(br.peer_vault_bytes_hosted)
                                )),
                        ),
                );
            } else {
                // Up-one-folder row when inside a subfolder
                if !br.prefix.is_empty() {
                    let parent = br
                        .prefix
                        .trim_end_matches('/')
                        .rsplit_once('/')
                        .map(|(p, _)| format!("{p}/"))
                        .unwrap_or_default();
                    table = table.child(
                        div()
                            .id("dir-up-row")
                            .cursor_pointer()
                            .px_4()
                            .py(px(10.0))
                            .flex_shrink_0()
                            .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                            .border_b_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_open_folder(&parent, cx);
                            }))
                            .child(light_icon_tile("UP", GLASS_BTN_BG, INK_SECONDARY))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK_SECONDARY))
                                    .child(".. (Up one folder)"),
                            ),
                    );
                }

                // Folder rows
                for (didx, folder) in br.folders.iter().enumerate() {
                    let target_p = folder.prefix.clone();
                    table = table.child(
                        div()
                            .id(SharedString::from(format!("folder-row-{didx}")))
                            .cursor_pointer()
                            .px_4()
                            .py_3()
                            .flex_shrink_0()
                            .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                            .border_b_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_open_folder(&target_p, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .flex_1()
                                    .min_w_0()
                                    .child(light_icon_tile("DIR", APPLE_BLUE_TINT, APPLE_BLUE))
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
                                                    .child(format!("{}/", folder.name)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(rgb(INK_MUTED))
                                                    .child(format!(
                                                        "{} files · {}",
                                                        folder.file_count,
                                                        format_bytes(folder.total_bytes)
                                                    )),
                                            ),
                                    ),
                            )
                            .child(neutral_chip("Open ->")),
                    );
                }

                // File rows
                if br.folders.is_empty() && br.files.is_empty() {
                    table = table.child(
                        div()
                            .py_12()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("This folder is ready for your files"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(INK_MUTED))
                                    .child("Drop files from Finder or click '+ Folder' to organize."),
                            ),
                    );
                } else {
                    for (idx, obj) in br.files.iter().enumerate() {
                        let (kind, back_c, mid_c) = file_badge_style(&obj.name);
                        let short_hash = &obj.blake3_root[..8.min(obj.blake3_root.len())];
                        let modified = obj.created_at.format("%b %d, %H:%M").to_string();
                        let dev_suffix = if obj.uploaded_from_device.is_empty() {
                            String::new()
                        } else {
                            format!(" · from {}", obj.uploaded_from_device)
                        };
                        let meta_line = if tech {
                            format!(
                                "by {}{dev_suffix} · {modified} · blake3:{short_hash} · {} reads",
                                obj.uploaded_by_name,
                                obj.access_count
                            )
                        } else {
                            format!("by {}{dev_suffix} · {modified}", obj.uploaded_by_name)
                        };
                        let selected = self.selected_preview_key.as_deref() == Some(obj.key.as_str());

                        let k_prev = obj.key.clone();
                        let b_dl = obj.bucket.clone();
                        let k_dl = obj.key.clone();
                        let b_ver = obj.bucket.clone();
                        let k_ver = obj.key.clone();
                        let b_share = obj.bucket.clone();
                        let k_share = obj.key.clone();
                        let b_del = obj.bucket.clone();
                        let k_del = obj.key.clone();

                        let mut actions = div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id(SharedString::from(format!("dl-{idx}")))
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded_full()
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(INK_ON_ACCENT)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.action_download_object(&b_dl, &k_dl, cx);
                                    }))
                                    .child("Download"),
                            );

                        if tech {
                            actions = actions.child(
                                div()
                                    .id(SharedString::from(format!("ver-{idx}")))
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(TINT_GREEN_BG))
                                    .hover(|s| s.bg(rgba(TINT_GREEN_BD)))
                                    .border_1()
                                    .border_color(rgba(TINT_GREEN_BD))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(ACCENT_EMERALD))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.action_verify_object(&b_ver, &k_ver, cx);
                                    }))
                                    .child("Verify"),
                            );
                        }

                        if self.active_scope == StorageVisibility::Common {
                            actions = actions.child(
                                div()
                                    .id(SharedString::from(format!("share-{idx}")))
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .border_1()
                                    .border_color(rgba(RIM_SUBTLE))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .text_color(rgb(INK_SECONDARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.action_copy_presign(&b_share, &k_share, cx);
                                    }))
                                    .child("Share"),
                            );
                        }

                        let pending_del = self
                            .pending_delete
                            .as_ref()
                            .is_some_and(|(pb, pk)| pb == &b_del && pk == &k_del);
                        actions = actions.child(
                            div()
                                .id(SharedString::from(format!("del-{idx}")))
                                .cursor_pointer()
                                .px_2()
                                .py(px(5.0))
                                .rounded(px(7.0))
                                .bg(if pending_del {
                                    rgba(TINT_RED_BG)
                                } else {
                                    rgba(0x00000000)
                                })
                                .hover(|s| s.bg(rgba(TINT_RED_BG)).text_color(rgb(ACCENT_ROSE)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if pending_del { ACCENT_ROSE } else { INK_MUTED }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.action_request_or_confirm_delete(&b_del, &k_del, cx);
                                }))
                                .child(if pending_del { "Confirm?" } else { "×" }),
                        );

                        let mut row = div()
                            .id(SharedString::from(format!("file-row-{idx}")))
                            .cursor_pointer()
                            .px_4()
                            .py_3()
                            .flex_shrink_0()
                            .bg(if selected {
                                rgba(TINT_BLUE_BG)
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_select_preview(&k_prev, cx);
                            }));

                        if idx > 0 {
                            row = row.border_t_1().border_color(rgba(RIM_SUBTLE));
                        }

                        row = row
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .flex_1()
                                    .min_w_0()
                                    .child({
                                        let (ft_lbl, ft_bg, ft_ink) = light_file_style(&obj.key);
                                        let _ = (kind, back_c, mid_c);
                                        light_icon_tile(ft_lbl, ft_bg, ft_ink)
                                    })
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
                                                    .child(obj.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(rgb(INK_MUTED))
                                                    .child(meta_line),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .whitespace_nowrap()
                                            .text_color(rgb(INK_SECONDARY))
                                            .child(format_bytes(obj.size)),
                                    )
                                    .child(if obj.is_private_vault {
                                        soft_chip("Vault", TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET)
                                    } else {
                                        soft_chip(
                                            if tech {
                                                format!("{}s", obj.shard_count)
                                            } else {
                                                "Safe".to_string()
                                            },
                                            TINT_GREEN_BG,
                                            TINT_GREEN_BD,
                                            ACCENT_EMERALD,
                                        )
                                    })
                                    .child(actions),
                            );

                        table = table.child(row);
                    }
                }
            }
        }

        // Assemble Split-Pane Browser Row (+ optional Quick Preview Inspector on the right!)
        let mut browser_row = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_start()
            .gap_4()
            .w_full()
            .child(tree_card)
            .child(table);

        if let Some(prev_key) = self.selected_preview_key.clone() {
            let short_name = prev_key.rsplit('/').next().unwrap_or(&prev_key).to_string();
            let b_pdl = bucket_name.clone();
            let k_pdl = prev_key.clone();
            let b_psh = bucket_name.clone();
            let k_psh = prev_key.clone();

            let preview_body = match &self.selected_preview {
                None => "Decrypting & verifying BLAKE3 preview...".to_string(),
                Some(p) if p.kind == "text" => {
                    let mut txt = p.text_preview.clone().unwrap_or_default();
                    if txt.len() > 1400 {
                        txt.truncate(1400);
                        txt.push_str("\n\n… (open Web UI or Download for full file)");
                    }
                    txt
                }
                Some(p) if p.kind == "image" => format!(
                    "Image: {}\nSize: {}\nBLAKE3: {}..\nShards: {} RS(k,m)\n\nTip: Click 'Web UI' in the top bar for full inline image zoom, or click Download below.",
                    p.content_type,
                    format_bytes(p.size),
                    &p.blake3_root[..16.min(p.blake3_root.len())],
                    p.shard_count
                ),
                Some(p) => format!(
                    "Binary File ({})\nSize: {}\nBLAKE3: {}..\nShards: {} RS(k,m) verified",
                    p.content_type,
                    format_bytes(p.size),
                    &p.blake3_root[..16.min(p.blake3_root.len())],
                    p.shard_count
                ),
            };

            browser_row = browser_row.child(
                glass_panel()
                    .w(px(280.0))
                    .p_4()
                    .gap_3()
                    .border_color(rgba(TINT_BLUE_BD))
                    .child(
                        div()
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
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child(short_name),
                            )
                            .child(
                                div()
                                    .id("prev-close")
                                    .cursor_pointer()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded(px(6.0))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(INK_MUTED))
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
                            .rounded(px(9.0))
                            .bg(rgb(SURFACE_WELL))
                            .border_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .text_xs()
                            .text_color(rgb(INK_SECONDARY))
                            .child(preview_body),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("prev-dl")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_BLUE))
                                    .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_ON_ACCENT))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_download_object(&b_pdl, &k_pdl, cx);
                                    }))
                                    .child("↓ Download"),
                            )
                            .when(self.active_scope == StorageVisibility::Common, |d| {
                                d.child(
                                    div()
                                        .id("prev-share")
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(rgba(GLASS_BTN_BG))
                                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                        .border_1()
                                        .border_color(rgba(RIM_SUBTLE))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(rgb(INK_SECONDARY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_copy_presign(&b_psh, &k_psh, cx);
                                        }))
                                        .child("Copy Link"),
                                )
                            }),
                    ),
            );
        }

        page = page.child(browser_row);

        // Compact 3D Perspective Hive Preview Stage (click to jump into full Hive 3D!)
        let cells_compact = self.hive_cells();
        let compact_alive = cells_compact.iter().filter(|c| c.state == NodeState::Alive).count();
        let compact_total = cells_compact.len();
        let compact_hive_title = self
            .active_topology_group()
            .map(|g| format!("{} · 3D Colony", g.group.name))
            .unwrap_or_else(|| "Live 3D Honeycomb Colony".to_string());
        let t = self.anim_time();
        let burst = self.burst_intensity();

        page = page.child(
            div()
                .id("mini-hive-3d")
                .cursor_pointer()
                .flex_shrink_0()
                .w_full()
                .rounded(px(16.0))
                .bg(rgb(HIVE_STAGE_BG))
                .border_1()
                .border_color(rgba(RIM_SUBTLE))
                .hover(|s| s.border_color(rgba(TINT_GOLD_BD)))
                .shadow(light_card_shadows())
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_tab = NavTab::Hive;
                    this.refresh();
                    cx.notify();
                }))
                .child(
                    div()
                        .px_5()
                        .py_3()
                        .flex_shrink_0()
                        .bg(rgb(SURFACE_CARD))
                        .border_b_1()
                        .border_color(rgba(RIM_SUBTLE))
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
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(ACCENT_HONEY)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(compact_hive_title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_MUTED))
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .child(format!(
                                            "{}/{} 3D cells active",
                                            compact_alive, compact_total
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(ACCENT_HONEY))
                                .whitespace_nowrap()
                                .child("Enter 3D Hive ->"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(176.0))
                        .flex_shrink_0()
                        .child(render_hive_canvas(cells_compact, t, burst, true)),
                ),
        );

        if tech {
            page = page.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .gap_4()
                    .w_full()
                    .child(stat_tile(
                        "DURABILITY",
                        format!("{:.1} Nines", self.status.durability.effective_durability_nines),
                        {
                            let losses = self.status.durability.max_simultaneous_losses;
                            let prof_lbl = if self.status.durability.profile.parity_shards == 0 {
                                "Single Copy".to_string()
                            } else if self.status.durability.profile.data_shards == 1
                                && self.status.durability.profile.parity_shards == 1
                            {
                                "2x Mirror (RS 1,1)".to_string()
                            } else {
                                self.status.durability.profile.label()
                            };
                            if losses == 0 {
                                format!("{prof_lbl} · survives 0 host losses")
                            } else if losses == 1 {
                                format!("{prof_lbl} · survives 1 host loss")
                            } else {
                                format!("{prof_lbl} · survives {losses} host losses")
                            }
                        },
                        if self.status.durability.max_simultaneous_losses == 0 {
                            ACCENT_HONEY
                        } else {
                            ACCENT_EMERALD
                        },
                    ))
                    .child(stat_tile(
                        "AVAILABILITY",
                        format!("{:.4}%", self.status.durability.availability_percent),
                        format!(
                            "{}/{} hosts online · {:.1} nines",
                            self.status.alive_nodes,
                            self.status.total_nodes,
                            self.status.durability.availability_nines
                        ),
                        ACCENT_CYAN,
                    ))
                    .child(stat_tile(
                        "P99 LATENCY",
                        format!("{:.2} ms", self.status.latency.p99_ms),
                        format!(
                            "p50 {:.2}ms · L1 cache {:.0}%",
                            self.status.latency.p50_ms,
                            self.status.cache.hit_rate * 100.0
                        ),
                        ACCENT_BLUE,
                    )),
            );
        }

        page
    }

    // =========================================================================
    // VIEW 2: BitTorrent Swarm Groups (Magnet Invites + 3D Group Badges + Bitfields)
    // =========================================================================
    pub(crate) fn render_groups_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tech = self.is_tech();
        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0();

        page = page.child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_4()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child("Hives & Storage"),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child(if tech {
                                    "Per-Hive disk allocation, zero-knowledge peer shard accounting, iroh QUIC mesh & storage caps."
                                } else {
                                    "See how much space holds your files vs. shards hosted for others, and cap each Hive independently."
                                }),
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
                                .id("grp-join-clip-btn")
                                .cursor_pointer()
                                .px_3()
                                .py(px(7.0))
                                .rounded_full()
                                .bg(rgb(SURFACE_WELL))
                                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                .border_1()
                                .border_color(rgba(RIM_SUBTLE))
                                .text_xs()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(INK_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_join_group_from_clipboard(cx);
                                }))
                                .child("Join from Clipboard"),
                        )
                        .child(
                            div()
                                .id("grp-toggle-composer")
                                .cursor_pointer()
                                .px_4()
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
                                    "Close"
                                } else {
                                    "+ New / Join Hive"
                                }),
                        ),
                ),
        );

        // Build collapsible P2P ID & Guest Passes cards (rendered cleanly BELOW active Hives!)
        let iroh_id_display = self
            .p2p_status
            .iroh_node_id
            .clone()
            .unwrap_or_else(|| "Booting iroh QUIC endpoint...".to_string());
        let iroh_copy = self.p2p_status.iroh_node_id.clone();
        let p2p_card = glass_panel()
            .p_5()
            .gap_3()
            .child(
                div()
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
                            .child(if self.p2p_status.iroh_online {
                                soft_chip(
                                    "iroh QUIC Online",
                                    TINT_GREEN_BG,
                                    TINT_GREEN_BD,
                                    ACCENT_EMERALD,
                                )
                            } else {
                                soft_chip("Wi-Fi LAN", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("This Mac's P2P Peer ID (5G+ & Wi-Fi)"),
                            ),
                    )
                    .child(
                        div()
                            .id("grp-copy-iroh")
                            .cursor_pointer()
                            .px_3()
                            .py(px(5.0))
                            .rounded_full()
                            .bg(rgb(SURFACE_WELL))
                            .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(ACCENT_BLUE))
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(id) = &iroh_copy {
                                    this.action_copy_text(
                                        id.clone(),
                                        "Copied this Mac's iroh Peer ID",
                                        cx,
                                    );
                                }
                            }))
                            .child("Copy Peer ID"),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .bg(rgb(SURFACE_WELL))
                    .truncate()
                    .text_xs()
                    .text_color(rgb(INK_MUTED))
                    .child(iroh_id_display),
            );

        // Pollinator Guest Passes Card (rendered below active Hives so Storage & Hives lead!)
        let mut pol_card = glass_panel()
            .p_5()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(soft_chip(
                                        "Guest Links",
                                        TINT_BLUE_BG,
                                        TINT_BLUE_BD,
                                        ACCENT_BLUE,
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(INK_PRIMARY))
                                            .child("Guest Visitor Access (Common Spaces Only)"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child("Mint a revocable Pollinator Pass link for any friend or phone. Visitors see Common files only — Private Vault & Local files stay 100% invisible."),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(self.render_input_field(
                        "inp-pollinator-name",
                        ActiveInput::PollinatorName,
                        &self.input_pollinator_name,
                        "Visitor name (e.g. Alex or Mom's iPhone) & press Enter...",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .id("btn-issue-pollinator")
                            .cursor_pointer()
                            .px_4()
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(rgba(TINT_CYAN_BG))
                            .hover(|s| s.bg(rgba(TINT_CYAN_BD)))
                            .border_1()
                            .border_color(rgba(TINT_CYAN_BD))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_CYAN))
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_submit_pollinator_pass(cx);
                            }))
                            .child("+ Issue Pollinator Pass"),
                    ),
            );

        for (pidx, pass) in self.pollinators.iter().take(6).enumerate() {
            let pid_prev = pass.pass_id.clone();
            let pid_rev = pass.pass_id.clone();
            let link = format!(
                "{}?pass={}",
                self.p2p_status.lan_web_ui_url.trim_end_matches('/'),
                pass.pass_id
            );
            let mut prow = div()
                .px_3()
                .py_2()
                .flex_shrink_0()
                .rounded(px(9.0))
                .bg(rgb(SURFACE_WELL))
                .border_1()
                .border_color(rgba(RIM_SUBTLE))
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
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .whitespace_nowrap()
                                .child(pass.guest_name.clone()),
                        )
                        .child(if pass.revoked {
                            soft_chip("Revoked", TINT_RED_BG, TINT_RED_BD, ACCENT_ROSE)
                        } else {
                            soft_chip(pass.pass_id.clone(), TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN)
                        }),
                );

            if !pass.revoked {
                prow = prow.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("pol-prev-{pidx}")))
                                .cursor_pointer()
                                .px_2()
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgba(TINT_CYAN_BG))
                                .hover(|s| s.bg(rgba(TINT_CYAN_BD)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(ACCENT_CYAN))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_preview_specific_pollinator(&pid_prev, cx);
                                }))
                                .child("Preview As"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pol-copy-{pidx}")))
                                .cursor_pointer()
                                .px_2()
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgba(GLASS_BTN_BG))
                                .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(INK_SECONDARY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_copy_text(
                                        link.clone(),
                                        "Copied Pollinator Pass guest URL!",
                                        cx,
                                    );
                                }))
                                .child("Copy URL"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pol-rev-{pidx}")))
                                .cursor_pointer()
                                .px_2()
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgba(TINT_RED_BG))
                                .hover(|s| s.bg(rgba(TINT_RED_BD)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(ACCENT_ROSE))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_revoke_pollinator(&pid_rev, cx);
                                }))
                                .child("Revoke"),
                        ),
                );
            }
            pol_card = pol_card.child(prow);
        }

        // Collapsible Create / Join Hive Composer (only shown when toggled or when user has 0 Hives!)
        if self.show_group_composer || self.groups.is_empty() {
            let is_create = self.group_form_mode == GroupFormMode::Create;
            let mut form_card = glass_panel()
                .p_5()
                .gap_3()
                .child(
                    div()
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
                                .child(
                                    div()
                                        .id("gmode-create")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.group_form_mode = GroupFormMode::Create;
                                            this.focus_input(ActiveInput::GroupName, window, cx);
                                        }))
                                        .child(if is_create {
                                            soft_chip("Create Hive", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                                        } else {
                                            neutral_chip("Create Hive")
                                        }),
                                )
                                .child(
                                    div()
                                        .id("gmode-join")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.group_form_mode = GroupFormMode::JoinPassphrase;
                                            this.focus_input(ActiveInput::GroupName, window, cx);
                                        }))
                                        .child(if !is_create {
                                            soft_chip("Join by Name + Passcode", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                                        } else {
                                            neutral_chip("Join by Name + Passcode")
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_MUTED))
                                .child(if is_create {
                                    "Any device entering the same Hive Name + Passcode joins automatically."
                                } else {
                                    "Finds your devices automatically over Wi-Fi and globally over 5G+."
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(self.render_input_field(
                            "inp-grp-name",
                            ActiveInput::GroupName,
                            &self.input_group_name,
                            if is_create {
                                "Hive Name (e.g. Family Cloud)"
                            } else {
                                "Hive Name OR paste s3fly://join?... link"
                            },
                            false,
                            cx,
                        ))
                        .child(self.render_input_field(
                            "inp-grp-pass",
                            ActiveInput::GroupPassphrase,
                            &self.input_group_pass,
                            if is_create {
                                "Shared Passcode (e.g. honey-2026)"
                            } else {
                                "Shared Passcode (blank if pasting link)"
                            },
                            false,
                            cx,
                        )),
                );

            if !is_create {
                form_card = form_card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(self.render_input_field(
                            "inp-grp-peer",
                            ActiveInput::GroupPeerHint,
                            &self.input_group_peer,
                            "Optional: paste remote Peer ID or leave blank for zero-config discovery",
                            false,
                            cx,
                        )),
                );
            }

            form_card = form_card.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .child(
                        div()
                            .id("btn-submit-grp-form")
                            .cursor_pointer()
                            .px_4()
                            .py(px(7.0))
                            .rounded_full()
                            .bg(rgb(ACCENT_BLUE))
                            .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_ON_ACCENT))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.action_submit_group_form(cx) {
                                    this.show_group_composer = false;
                                }
                            }))
                            .child(if is_create {
                                "Create Hive & Copy Invite"
                            } else {
                                "Join Hive"
                            }),
                    ),
            );
            page = page.child(form_card);
        }

        // Visual Summary Card: This Mac's Storage Breakdown Across ALL Hives (Apple Storage style!)
        let sum_my: u64 = self.groups.iter().map(|o| o.storage.my_data_bytes).sum();
        let sum_others: u64 = self.groups.iter().map(|o| o.storage.others_data_bytes).sum();
        let sum_parity: u64 = self.groups.iter().map(|o| o.storage.parity_and_meta_bytes).sum();
        let sum_total: u64 = sum_my.saturating_add(sum_others).saturating_add(sum_parity);
        let sum_quota: u64 = self
            .groups
            .iter()
            .filter_map(|o| o.storage.quota_bytes)
            .sum();
        let denom_all = if sum_quota > sum_total {
            sum_quota as f32
        } else {
            sum_total.max(1) as f32
        };
        let all_my_frac = (sum_my as f32 / denom_all).clamp(0.0, 1.0);
        let all_oth_frac = (sum_others as f32 / denom_all).clamp(0.0, (1.0 - all_my_frac).max(0.0));
        let all_par_frac = (sum_parity as f32 / denom_all).clamp(0.0, (1.0 - all_my_frac - all_oth_frac).max(0.0));

        page = page.child(
            glass_panel()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child("This Mac's Storage Across All Hives"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_MUTED))
                                        .child("See exactly how much disk holds your own files vs. shards hosted for other people, and cap each Hive independently."),
                                ),
                        )
                        .child(soft_chip(
                            format!(
                                "{} used across {} Hive(s)",
                                format_bytes(sum_total),
                                self.groups.len()
                            ),
                            TINT_BLUE_BG,
                            TINT_BLUE_BD,
                            ACCENT_BLUE,
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(12.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(SURFACE_WELL))
                        .flex()
                        .flex_row()
                        .child(div().h_full().w(gpui::relative(all_my_frac)).bg(rgb(ACCENT_BLUE)))
                        .child(div().h_full().w(gpui::relative(all_oth_frac)).bg(rgb(ACCENT_VIOLET)))
                        .child(div().h_full().w(gpui::relative(all_par_frac)).bg(rgb(ACCENT_HONEY))),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_4()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(rgb(ACCENT_BLUE)))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("My Data: {}", format_bytes(sum_my))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(rgb(ACCENT_VIOLET)))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("Hosted for Others: {}", format_bytes(sum_others))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(rgb(ACCENT_HONEY)))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("Parity & Metadata: {}", format_bytes(sum_parity))),
                                ),
                        ),
                ),
        );

        for (gidx, ov) in self.groups.iter().enumerate() {
            let g = &ov.group;
            let gid_space = g.id.clone();
            let gid_sync = g.id.clone();
            let gid_qr = g.id.clone();
            let magnet_copy = ov.magnet_uri.clone();
            let qr_payload = if ov.qr_uri.is_empty() {
                ov.magnet_uri.clone()
            } else {
                ov.qr_uri.clone()
            };
            let qr_open = self.expanded_group_qr_id.as_deref() == Some(g.id.as_str());
            let primary_bucket = g
                .buckets
                .first()
                .cloned()
                .unwrap_or_else(|| self.selected_bucket.clone());
            let b_open = primary_bucket.clone();
            let st = &ov.storage;
            let bar_denom = st
                .quota_bytes
                .filter(|&q| q > 0)
                .unwrap_or_else(|| st.total_local_bytes.max(1)) as f32;
            let my_frac = (st.my_data_bytes as f32 / bar_denom).clamp(0.0, 1.0);
            let oth_frac = (st.others_data_bytes as f32 / bar_denom).clamp(0.0, (1.0 - my_frac).max(0.0));
            let par_frac = (st.parity_and_meta_bytes as f32 / bar_denom)
                .clamp(0.0, (1.0 - my_frac - oth_frac).max(0.0));
            let cap_lbl = st
                .quota_bytes
                .map(format_bytes)
                .unwrap_or_else(|| "Unlimited".to_string());

            let mut spaces_row = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .child("Spaces in this Hive:"),
                );
            for (sidx, bname_ref) in g.buckets.iter().enumerate() {
                let bclick = bname_ref.clone();
                spaces_row = spaces_row.child(
                    div()
                        .id(SharedString::from(format!("grp-sp-{gidx}-{sidx}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_bucket(&bclick, "", cx);
                        }))
                        .child(soft_chip(
                            if tech {
                                bname_ref.clone()
                            } else {
                                humanize_space_name(bname_ref)
                            },
                            TINT_BLUE_BG,
                            TINT_BLUE_BD,
                            ACCENT_BLUE,
                        )),
                );
            }
            let gid_sp_chip = gid_space.clone();
            spaces_row = spaces_row.child(
                div()
                    .id(SharedString::from(format!("grp-addsp-{gidx}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.action_open_new_space_in_hive(Some(gid_sp_chip.clone()), window, cx);
                    }))
                    .child(neutral_chip("+ New Space")),
            );

            let mut quota_row = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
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
                let gid_q = g.id.clone();
                let qbytes = *qval;
                quota_row = quota_row.child(
                    div()
                        .id(SharedString::from(format!("grp-quota-{gidx}-{qidx}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_set_group_quota(&gid_q, qbytes, cx);
                        }))
                        .child(if is_sel {
                            soft_chip(*qlbl, TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                        } else {
                            neutral_chip(*qlbl)
                        }),
                );
            }

            let mut card = glass_panel()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .flex_1()
                                .min_w_0()
                                .child(light_icon_tile("HV", APPLE_AMBER_TINT, APPLE_AMBER))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_base()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(INK_PRIMARY))
                                                        .whitespace_nowrap()
                                                        .child(g.name.clone()),
                                                )
                                                .child({
                                                    let online_cnt = g.devices.values().filter(|d| d.online).count();
                                                    let (bg, bd, fg) = if online_cnt > 0 {
                                                        (TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                                                    } else {
                                                        (TINT_RED_BG, TINT_RED_BD, ACCENT_ROSE)
                                                    };
                                                    soft_chip(
                                                        format!("{online_cnt}/{} online", g.devices.len()),
                                                        bg,
                                                        bd,
                                                        fg,
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_xs()
                                                .text_color(rgb(INK_MUTED))
                                                .child(format!(
                                                    "{} used on this Mac · Cap: {cap_lbl} · {:.0}% synced",
                                                    format_bytes(st.total_local_bytes),
                                                    ov.local_seed_percent
                                                )),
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
                                .child(
                                    div()
                                        .id(SharedString::from(format!("grp-open-{gidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(GLASS_BTN_BG))
                                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                        .border_1()
                                        .border_color(rgba(RIM_SUBTLE))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(rgb(INK_PRIMARY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_select_bucket(&b_open, "", cx);
                                        }))
                                        .child("Open Files"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("grp-sync-{gidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(TINT_CYAN_BG))
                                        .hover(|s| s.bg(rgba(TINT_CYAN_BD)))
                                        .border_1()
                                        .border_color(rgba(TINT_CYAN_BD))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(rgb(ACCENT_CYAN))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_sync_group(&gid_sync, cx);
                                        }))
                                        .child("Sync"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("grp-qr-{gidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(GLASS_BTN_BG))
                                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                        .border_1()
                                        .border_color(rgba(RIM_SUBTLE))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.expanded_group_qr_id.as_deref() == Some(gid_qr.as_str()) {
                                                this.expanded_group_qr_id = None;
                                            } else {
                                                this.expanded_group_qr_id = Some(gid_qr.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(if qr_open { "Hide QR" } else { "Show QR" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("grp-copy-{gidx}")))
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(TINT_GOLD_BG))
                                        .hover(|s| s.bg(rgba(TINT_GOLD_BD)))
                                        .border_1()
                                        .border_color(rgba(TINT_GOLD_BD))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(ACCENT_HONEY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_copy_text(
                                                magnet_copy.clone(),
                                                "Copied s3fly:// Hive invite link to clipboard",
                                                cx,
                                            );
                                        }))
                                        .child("Copy Invite Link"),
                                ),
                        ),
                )
                // Per-Hive Visual Storage Breakdown Bar (My Data vs Hosted for Others vs Parity)
                .child(
                    div()
                        .w_full()
                        .px_4()
                        .py_3()
                        .rounded(px(12.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .w_full()
                                .h(px(10.0))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgba(GLASS_BTN_BG))
                                .flex()
                                .flex_row()
                                .child(div().h_full().w(gpui::relative(my_frac)).bg(rgb(ACCENT_BLUE)))
                                .child(div().h_full().w(gpui::relative(oth_frac)).bg(rgb(ACCENT_VIOLET)))
                                .child(div().h_full().w(gpui::relative(par_frac)).bg(rgb(ACCENT_HONEY))),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap_4()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_BLUE))
                                                .child(format!(
                                                    "My data: {} ({} files)",
                                                    format_bytes(st.my_data_bytes),
                                                    st.my_file_count
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_VIOLET))
                                                .child(format!(
                                                    "For others: {} ({} files)",
                                                    format_bytes(st.others_data_bytes),
                                                    st.others_file_count
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_HONEY))
                                                .child(format!(
                                                    "Parity & meta: {}",
                                                    format_bytes(st.parity_and_meta_bytes)
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!(
                                            "{} / {cap_lbl}",
                                            format_bytes(st.total_local_bytes)
                                        )),
                                ),
                        )
                        .child(quota_row),
                )
                .child(spaces_row);

            let mut dev_list = div().flex().flex_col().flex_shrink_0().gap_2().w_full();
            let mut devs: Vec<_> = g.devices.values().collect();
            devs.sort_by(|a, b| {
                b.is_local
                    .cmp(&a.is_local)
                    .then_with(|| b.online.cmp(&a.online))
                    .then_with(|| a.device_name.cmp(&b.device_name))
            });
            for dev in devs {
                let ratio = dev.seed_ratio(ov.total_pieces);
                let pct = ratio * 100.0;
                dev_list = dev_list.child(
                    div()
                        .px_4()
                        .py_3()
                        .flex_shrink_0()
                        .rounded(px(10.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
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
                                                .bg(rgb(if dev.online {
                                                    ACCENT_EMERALD
                                                } else {
                                                    ACCENT_ROSE
                                                })),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .whitespace_nowrap()
                                                .child(dev.device_name.clone()),
                                        )
                                        .child(if dev.online {
                                            soft_chip("Online", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                                        } else {
                                            soft_chip("Offline", TINT_RED_BG, TINT_RED_BD, ACCENT_ROSE)
                                        })
                                        .child({
                                            let is_same_user = dev.is_local
                                                || dev.owner_vault_id.as_deref()
                                                    == Some(self.vault_info.owner_id.as_str());
                                            if is_same_user {
                                                soft_chip(
                                                    "Your device",
                                                    TINT_BLUE_BG,
                                                    TINT_BLUE_BD,
                                                    ACCENT_BLUE,
                                                )
                                            } else {
                                                let lbl = dev
                                                    .owner_name
                                                    .as_deref()
                                                    .filter(|s| !s.is_empty())
                                                    .map(|n| format!("{n} (Other)"))
                                                    .unwrap_or_else(|| "Other member".to_string());
                                                soft_chip(
                                                    lbl,
                                                    TINT_VIOLET_BG,
                                                    TINT_VIOLET_BD,
                                                    ACCENT_VIOLET,
                                                )
                                            }
                                        })
                                        .child(neutral_chip(format_device_transport(dev))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .text_color(rgb(if !dev.online {
                                            ACCENT_ROSE
                                        } else if pct >= 99.0 {
                                            ACCENT_EMERALD
                                        } else {
                                            ACCENT_HONEY
                                        }))
                                        .child(if !dev.online {
                                            format!(
                                                "Offline · last seen {}",
                                                format_last_seen_ago(dev.last_seen)
                                            )
                                        } else if tech {
                                            format!(
                                                "{:.0}% Seeding ({}/{} pieces)",
                                                pct,
                                                dev.have_pieces.len().min(ov.total_pieces),
                                                ov.total_pieces
                                            )
                                        } else {
                                            "Synced & Active".to_string()
                                        }),
                                ),
                        )
                        .child(progress_meter(
                            ratio,
                            if !dev.online {
                                ACCENT_ROSE
                            } else if pct >= 99.0 {
                                ACCENT_EMERALD
                            } else {
                                ACCENT_HONEY
                            },
                        )),
                );
            }

            if qr_open {
                let qr_str = qr_payload.clone();
                let gname_qr = g.name.clone();
                card = card.child(
                    div()
                        .w_full()
                        .p_4()
                        .rounded(px(12.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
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
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(format!("Scan to join '{gname_qr}'")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Open S3-Hive on iPhone/Android -> Sharing -> Scan QR Code, or copy the invite URI for another computer."),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(INK_MUTED))
                                        .child(qr_str),
                                ),
                        ),
                );
            }

            card = card.child(dev_list);
            page = page.child(card);
        }

        // Guest Links & P2P Peer ID tucked cleanly below active Hives
        page = page.child(pol_card);
        if tech {
            page = page.child(p2p_card);
        }

        page
    }

    // =========================================================================
    // VIEW 3: Hive 3D (Apple Arcade–style 3D Perspective Stage + Extruded Prisms)
    // =========================================================================
    pub(crate) fn render_hive_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tech = self.is_tech();
        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0();

        let topo_nodes = self.topology_nodes();
        let active_group = self.active_topology_group().cloned();
        let topo_alive = topo_nodes.iter().filter(|n| n.state == NodeState::Alive).count();
        let topo_total = topo_nodes.len();
        let topo_aging = topo_nodes
            .iter()
            .filter(|n| n.device_profile.is_aging())
            .count();
        let cells = self.hive_cells();
        let t = self.anim_time();
        let burst = self.burst_intensity();

        // Per-Hive Selector Pill Bar (only renders when at least 1 hive exists)
        if !self.groups.is_empty() {
            let active_gid = active_group.as_ref().map(|g| g.group.id.as_str()).unwrap_or("");
            let mut bar = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .mr_1()
                        .child("Topology Hive:"),
                );
            for (idx, ov) in self.groups.iter().enumerate() {
                let gid = ov.group.id.clone();
                let is_sel = gid == active_gid;
                let online_cnt = ov.group.devices.values().filter(|d| d.online).count();
                let total_cnt = ov.group.devices.len();
                bar = bar.child(
                    div()
                        .id(SharedString::from(format!("topo-hive-{idx}")))
                        .cursor_pointer()
                        .px_3()
                        .py(px(6.0))
                        .rounded_full()
                        .bg(if is_sel {
                            rgba(TINT_GOLD_BG)
                        } else {
                            rgba(GLASS_BTN_BG)
                        })
                        .hover(|s| s.bg(rgba(TINT_GOLD_BG)))
                        .border_1()
                        .border_color(if is_sel {
                            rgba(TINT_GOLD_BD)
                        } else {
                            rgba(RIM_SUBTLE)
                        })
                        .text_xs()
                        .font_weight(if is_sel {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(if is_sel { ACCENT_HONEY } else { INK_SECONDARY }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_select_hive(&gid, cx);
                        }))
                        .child(format!("{} · {}/{}", ov.group.name, online_cnt, total_cnt)),
                );
            }
            page = page.child(bar);
        }

        let stage_title = match (&active_group, tech) {
            (Some(ov), true) => format!("{} · 3D Topology", ov.group.name),
            (Some(ov), false) => format!("{} · Living 3D Hive", ov.group.name),
            (None, true) => "3D Isometric Swarm Colony".to_string(),
            (None, false) => "Your Living 3D Hive".to_string(),
        };
        let stage_chip = if tech {
            format!(
                "{} · {:.1} Nines · {}/{} devices",
                self.status.durability.profile.label(),
                self.status.durability.effective_durability_nines,
                topo_alive,
                topo_total
            )
        } else if topo_total <= 1 {
            "1 Device · Add 2nd for Redundancy".to_string()
        } else {
            let losses = self
                .status
                .durability
                .max_simultaneous_losses
                .max(topo_total.saturating_sub(1).min(1));
            if losses == 1 {
                format!("{topo_total} Devices · Survives 1 Device Loss")
            } else {
                format!("{topo_total} Devices · Survives {losses} Device Losses")
            }
        };

        // Hero 3D Perspective Horizon + Extruded 3D Honeycomb Stage
        page = page.child(
            div()
                .flex_shrink_0()
                .w_full()
                .rounded(px(18.0))
                .bg(rgb(HIVE_STAGE_BG))
                .border_1()
                .border_color(rgba(RIM_SUBTLE))
                .shadow(light_card_shadows())
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px_5()
                        .py_3()
                        .flex_shrink_0()
                        .bg(rgb(SURFACE_CARD))
                        .border_b_1()
                        .border_color(rgba(RIM_SUBTLE))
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
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(ACCENT_HONEY)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(stage_title),
                                )
                                .child(soft_chip(
                                    stage_chip,
                                    TINT_GOLD_BG,
                                    TINT_GOLD_BD,
                                    ACCENT_HONEY,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_4()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(ACCENT_HONEY)))
                                        .child(div().text_xs().whitespace_nowrap().text_color(rgb(INK_SECONDARY)).child("Foragers")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(ACCENT_CYAN)))
                                        .child(div().text_xs().whitespace_nowrap().text_color(rgb(INK_SECONDARY)).child("Healers")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(ACCENT_VIOLET)))
                                        .child(div().text_xs().whitespace_nowrap().text_color(rgb(INK_SECONDARY)).child("Guards")),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(if tech { 340.0 } else { 390.0 }))
                        .flex_shrink_0()
                        .child(render_hive_canvas(cells, t, burst, false)),
                ),
        );

        // Honest Durability & Live Device Health KPI Strip
        let eff_nines = if self.status.durability.effective_durability_nines > 0.0 {
            self.status.durability.effective_durability_nines
        } else {
            self.status.durability.durability_nines
        };
        let eff_sub = if self.status.durability.max_simultaneous_losses == 0 {
            "Single device · add a 2nd device for redundancy".to_string()
        } else if self.status.durability.max_simultaneous_losses == 1 {
            "2x Mirror · survives 1 simultaneous host loss".to_string()
        } else {
            format!(
                "{} · survives {} simultaneous host losses",
                self.status.durability.profile.label(),
                self.status.durability.max_simultaneous_losses
            )
        };
        page = page.child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .gap_4()
                .w_full()
                .child(stat_tile(
                    "EFFECTIVE DURABILITY",
                    format!("{eff_nines:.1} Nines"),
                    eff_sub,
                    ACCENT_EMERALD,
                ))
                .child(stat_tile(
                    "ACTIVE DEVICES",
                    format!("{} of {}", topo_alive, topo_total),
                    format!("{} aging device(s) flagged (>=4 yr)", topo_aging),
                    ACCENT_BLUE,
                ))
                .child(stat_tile(
                    "SELF-HEALING",
                    format!("{} Heals", self.status.total_heals),
                    format!("{} proactive youth migrations", self.status.total_youth_migrations),
                    ACCENT_HONEY,
                )),
        );

        if tech {
            page = page.child(
                glass_panel()
                    .px_5()
                    .py_4()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("Hardware Placement & Resilience Drills"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child("Rebalance shards onto newer hardware or toggle synthetic simulation & fault-injection drills."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("btn-youth-migrate")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(SURFACE_WELL))
                                    .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_youth_migration(cx);
                                    }))
                                    .child("Rebalance Shards"),
                            )
                            .child(
                                div()
                                    .id("btn-toggle-sim-drills")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded_full()
                                    .bg(if self.show_sim_controls {
                                        rgba(TINT_BLUE_BG)
                                    } else {
                                        rgb(SURFACE_WELL)
                                    })
                                    .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if self.show_sim_controls {
                                        ACCENT_BLUE
                                    } else {
                                        INK_SECONDARY
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_sim_controls = !this.show_sim_controls;
                                        cx.notify();
                                    }))
                                    .child(if self.show_sim_controls {
                                        "Hide Drills"
                                    } else {
                                        "Fault Drills"
                                    }),
                            ),
                    ),
            );
        }

        if tech && self.show_sim_controls {
            page = page.child(
                glass_panel()
                    .px_5()
                    .py_4()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("Synthetic Fault Injection & Virtual Host Drill"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child("Optional test controls: add a simulated peer or inject bit-rot to verify automatic Reed-Solomon self-healing."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("btn-add-fresh-mac")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(SURFACE_WELL))
                                    .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_hot_add_fresh_mac(cx);
                                    }))
                                    .child("+ Sim Peer"),
                            )
                            .child(
                                div()
                                    .id("btn-inject-rot")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(TINT_RED_BG))
                                    .hover(|s| s.bg(rgba(TINT_RED_BD)))
                                    .border_1()
                                    .border_color(rgba(TINT_RED_BD))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ACCENT_ROSE))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_inject_bit_rot(cx);
                                    }))
                                    .child("Inject Bit-Rot"),
                            )
                            .child(
                                div()
                                    .id("btn-heal-swarm")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(TINT_GREEN_BG))
                                    .hover(|s| s.bg(rgba(TINT_GREEN_BD)))
                                    .border_1()
                                    .border_color(rgba(TINT_GREEN_BD))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ACCENT_EMERALD))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_heal_swarm(cx);
                                    }))
                                    .child("Heal Swarm"),
                            ),
                    ),
            );
        }

        let mut grid = div().flex().flex_col().flex_shrink_0().gap_3().w_full();
        for pair in topo_nodes.chunks(2) {
            let mut row = div().flex().flex_row().flex_shrink_0().gap_3().w_full();
            for node in pair {
                let dp = &node.device_profile;
                let wt = dp.health_weight();
                let aging = dp.is_aging();
                let is_cluster_peer = self.nodes.iter().any(|n| n.id == node.id);
                let (chip, dot_color) = match node.state {
                    NodeState::Alive if aging => (
                        soft_chip("Aging · Migrate", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY),
                        ACCENT_HONEY,
                    ),
                    NodeState::Alive => (
                        soft_chip(dp.lifecycle_badge(), TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD),
                        ACCENT_EMERALD,
                    ),
                    NodeState::Suspect => (
                        soft_chip("Suspect", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY),
                        ACCENT_HONEY,
                    ),
                    NodeState::Dead => (
                        soft_chip("Offline", TINT_RED_BG, TINT_RED_BD, ACCENT_ROSE),
                        ACCENT_ROSE,
                    ),
                    NodeState::Quarantined => (
                        soft_chip("Quarantined", TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET),
                        ACCENT_VIOLET,
                    ),
                };

                let nid = node.id.clone();
                let cur_state = node.state;
                let is_up = node.state == NodeState::Alive;
                let transport_label = if node.zone.is_empty() {
                    "hive-peer".to_string()
                } else {
                    node.zone.clone()
                };

                let header_action: gpui::AnyElement = if is_cluster_peer {
                    div()
                        .id(SharedString::from(format!("node-act-{}", node.id)))
                        .cursor_pointer()
                        .px_3()
                        .py(px(4.0))
                        .rounded(px(7.0))
                        .bg(rgba(GLASS_BTN_BG))
                        .hover(|s| {
                            if is_up {
                                s.bg(rgba(TINT_RED_BG)).text_color(rgb(ACCENT_ROSE))
                            } else {
                                s.bg(rgba(TINT_GREEN_BG)).text_color(rgb(ACCENT_EMERALD))
                            }
                        })
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .text_xs()
                        .whitespace_nowrap()
                        .text_color(rgb(INK_SECONDARY))
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_toggle_node(&nid, cur_state, cx);
                        }))
                        .child(if is_up { "Offline" } else { "Online" })
                        .into_any_element()
                } else {
                    neutral_chip(transport_label).into_any_element()
                };

                row = row.child(
                    glass_panel()
                        .flex_1()
                        .min_w_0()
                        .p_4()
                        .gap_3()
                        .child(
                            div()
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
                                        .gap_2()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(rgb(dot_color)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child(dp.model_name.clone()),
                                        )
                                        .child(neutral_chip(format!("{:.1}yr", dp.age_years)))
                                        .child(chip),
                                )
                                .child(header_action),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_between()
                                .text_xs()
                                .text_color(rgb(INK_MUTED))
                                .child(format!(
                                    "{} · {} shards ({})",
                                    dp.device_class.label(),
                                    node.shard_count,
                                    format_bytes(node.bytes_stored)
                                ))
                                .child(format!("Weight {:.0}%", wt * 100.0)),
                        )
                        .child(progress_meter(wt, dot_color)),
                );
            }
            grid = grid.child(row);
        }
        page = page.child(grid);

        let mut ev_panel = glass_panel().p_5().gap_2().child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK_MUTED))
                .child("RECENT COLONY EVENTS"),
        );

        for ev in self.events.iter().take(8) {
            let (bg, bd, ink) = match ev.kind {
                OrganismEventKind::NodeJoined | OrganismEventKind::NodeRevived => {
                    (TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                }
                OrganismEventKind::ShardHealed | OrganismEventKind::ViralMitosis => {
                    (TINT_CYAN_BG, TINT_CYAN_BD, ACCENT_CYAN)
                }
                OrganismEventKind::CortexMutation => (TINT_VIOLET_BG, TINT_VIOLET_BD, ACCENT_VIOLET),
                OrganismEventKind::CortexRollback
                | OrganismEventKind::NodeSuspected
                | OrganismEventKind::YouthMigration => {
                    (TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                }
                _ => (TINT_RED_BG, TINT_RED_BD, ACCENT_ROSE),
            };
            ev_panel = ev_panel.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .py(px(3.0))
                    .w_full()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(INK_MUTED))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(ev.timestamp.format("%H:%M:%S").to_string()),
                    )
                    .child(soft_chip(format!("{:?}", ev.kind), bg, bd, ink))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(INK_SECONDARY))
                            .child(ev.message.clone()),
                    ),
            );
        }

        page.child(ev_panel)
    }

    // =========================================================================
    // VIEW 4: S3-Hive v3 Adaptive Lab, Availability Simulator & Constrained AI Cortex
    // =========================================================================
    pub(crate) fn render_cortex_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cortex = &self.status.cortex;
        let g = &cortex.active_genome;
        let v3 = &self.v3_status;
        let dec = &v3.optimizer_decision;

        // Run live exact Poisson-Binomial availability simulation for current interactive controls
        let sim_req = if self.sim_heterogeneous {
            s3_fly_core::durability::ErasureSimulationRequest {
                total_peers: 6,
                data_shards_k: self.sim_k.clamp(1, 5),
                peer_availability: self.sim_avail_pct as f64 / 100.0,
                heterogeneous_peers: vec![
                    s3_fly_core::durability::SimulatedPeerInput { name: "Gaming PC".into(), free_gb: 2000.0, online_probability: 0.95, is_cloud: false, annual_failure_rate: None },
                    s3_fly_core::durability::SimulatedPeerInput { name: "MacBook".into(), free_gb: 500.0, online_probability: 0.65, is_cloud: false, annual_failure_rate: None },
                    s3_fly_core::durability::SimulatedPeerInput { name: "iPhone".into(), free_gb: 100.0, online_probability: 0.40, is_cloud: false, annual_failure_rate: None },
                    s3_fly_core::durability::SimulatedPeerInput { name: "Android".into(), free_gb: 100.0, online_probability: 0.50, is_cloud: false, annual_failure_rate: None },
                    s3_fly_core::durability::SimulatedPeerInput { name: "NAS".into(), free_gb: 4000.0, online_probability: 0.99, is_cloud: false, annual_failure_rate: None },
                    s3_fly_core::durability::SimulatedPeerInput { name: "Cloud Witness".into(), free_gb: 200.0, online_probability: 0.999, is_cloud: true, annual_failure_rate: Some(0.005) },
                ],
                local_groups: 0,
                mttr_hours: Some(2.0),
            }
        } else {
            s3_fly_core::durability::ErasureSimulationRequest {
                total_peers: self.sim_peers.clamp(2, 16),
                data_shards_k: self.sim_k.clamp(1, self.sim_peers.saturating_sub(1).max(1)),
                peer_availability: self.sim_avail_pct as f64 / 100.0,
                heterogeneous_peers: Vec::new(),
                local_groups: 0,
                mttr_hours: Some(2.0),
            }
        };
        let sim = s3_fly_core::durability::simulate_erasure_availability(&sim_req);

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0();

        page = page.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child("S3-Hive v3 Adaptive Lab & Constrained Cortex"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child("Availability-aware erasure simulator, constrained multi-objective optimizer, LRC, WORM snapshots & deterministic 224-node lab."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            div()
                                .id("v3-por-btn")
                                .px_3()
                                .py_2()
                                .rounded(px(9.0))
                                .bg(rgb(SURFACE_WELL))
                                .border_1()
                                .border_color(rgba(RIM_SUBTLE))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_run_por_audit(cx);
                                }))
                                .child("Run PoR Audit"),
                        )
                        .child(
                            div()
                                .id("v3-sim-run-btn")
                                .px_3()
                                .py_2()
                                .rounded(px(9.0))
                                .bg(rgb(ACCENT_BLUE))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_ON_ACCENT))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_run_v3_sim_lab(cx);
                                }))
                                .child("Run 224-Node Benchmark"),
                        ),
                ),
        );

        // 1. INTERACTIVE ERASURE-CODING & AVAILABILITY SIMULATOR
        let mut shard_row = div().flex().flex_row().flex_wrap().gap_2().items_center();
        for _ in 0..sim.data_shards_k {
            shard_row = shard_row.child(soft_chip("D", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE));
        }
        for _ in 0..sim.local_parity_shards {
            shard_row = shard_row.child(soft_chip("L", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY));
        }
        for _ in 0..sim.global_parity_shards {
            shard_row = shard_row.child(soft_chip("P", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD));
        }
        shard_row = shard_row.child(
            div()
                .text_xs()
                .text_color(rgb(INK_MUTED))
                .child("D = Data · L = Local XOR Parity · P = Global RS Parity"),
        );

        let sim_panel = glass_panel()
            .p_5()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(INK_PRIMARY))
                            .child("Interactive Erasure-Coding & Availability Simulator"),
                    )
                    .child(
                        div()
                            .id("v3-sim-het-toggle")
                            .px_3()
                            .py_1()
                            .rounded(px(8.0))
                            .bg(rgb(if self.sim_heterogeneous { ACCENT_BLUE } else { SURFACE_WELL }))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if self.sim_heterogeneous { INK_ON_ACCENT } else { INK_PRIMARY }))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sim_heterogeneous = !this.sim_heterogeneous;
                                if this.sim_heterogeneous && this.sim_k >= 6 {
                                    this.sim_k = 3;
                                }
                                cx.notify();
                            }))
                            .child(if self.sim_heterogeneous {
                                "Mode: Home Fleet Mix (PC/Mac/iPhone/NAS/Cloud)"
                            } else {
                                "Switch to Home Fleet Mix"
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_4()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(rgb(INK_SECONDARY)).child(format!("Peers n = {}", sim.total_shards)))
                            .child(
                                div().id("sim-n-dec").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sim_heterogeneous = false;
                                        this.sim_peers = this.sim_peers.saturating_sub(1).max(2);
                                        if this.sim_k >= this.sim_peers { this.sim_k = this.sim_peers - 1; }
                                        cx.notify();
                                    })).child("-"),
                            )
                            .child(
                                div().id("sim-n-inc").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sim_heterogeneous = false;
                                        this.sim_peers = (this.sim_peers + 1).min(16);
                                        cx.notify();
                                    })).child("+"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(rgb(INK_SECONDARY)).child(format!("Required k = {}", sim.data_shards_k)))
                            .child(
                                div().id("sim-k-dec").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sim_k = this.sim_k.saturating_sub(1).max(1);
                                        cx.notify();
                                    })).child("-"),
                            )
                            .child(
                                div().id("sim-k-inc").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let lim = if this.sim_heterogeneous { 5 } else { this.sim_peers.saturating_sub(1).max(1) };
                                        this.sim_k = (this.sim_k + 1).min(lim);
                                        cx.notify();
                                    })).child("+"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(rgb(INK_SECONDARY)).child(format!("Peer Avail = {}%", self.sim_avail_pct)))
                            .child(
                                div().id("sim-a-dec").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sim_heterogeneous = false;
                                        this.sim_avail_pct = this.sim_avail_pct.saturating_sub(5).max(35);
                                        cx.notify();
                                    })).child("-5%"),
                            )
                            .child(
                                div().id("sim-a-inc").px_2().py(px(2.0)).rounded(px(6.0)).bg(rgb(SURFACE_WELL)).cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sim_heterogeneous = false;
                                        this.sim_avail_pct = (this.sim_avail_pct + 5).min(99);
                                        cx.notify();
                                    })).child("+5%"),
                            ),
                    ),
            )
            .child(shard_row)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .w_full()
                    .child(stat_tile(
                        "READ AVAILABILITY",
                        format!("{:.4}%", sim.read_availability_percent),
                        format!("{:.1} nines permanent durability", sim.permanent_durability_nines),
                        ACCENT_EMERALD,
                    ))
                    .child(stat_tile(
                        "STORAGE PER 100 GB",
                        format!("{:.1} GB", sim.physical_storage_per_100gb),
                        format!("{:.2}x amp · {} failures tolerated", sim.storage_overhead_ratio, sim.failures_tolerated),
                        ACCENT_BLUE,
                    ))
                    .child(stat_tile(
                        "1 GB REPAIR TRAFFIC",
                        format!("{:.1} GB LRC", sim.lrc_repair_gb_per_1gb),
                        format!("vs {:.1} GB RS ({:.0}% saved)", sim.rs_repair_gb_per_1gb, sim.repair_bandwidth_savings_percent),
                        ACCENT_HONEY,
                    )),
            );
        page = page.child(sim_panel);

        // 2. CONSTRAINED OPTIMIZER + V3 SECURITY & SNAPSHOTS
        let opt_panel = glass_panel()
            .p_5()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(INK_PRIMARY))
                            .child("Constrained Optimizer, WORM Snapshots & Shamir Threshold Recovery"),
                    )
                    .child(soft_chip(
                        format!("Quorum Epoch #{}", v3.quorum_epoch),
                        TINT_BLUE_BG,
                        TINT_BLUE_BD,
                        ACCENT_BLUE,
                    )),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .bg(rgb(SURFACE_WELL))
                    .text_xs()
                    .text_color(rgb(INK_PRIMARY))
                    .child(format!(
                        "Active Decision: {} | Roles: {} Anchor, {} Mobile, {} Dormant, {} Cloud | FastCDC+Compress: {:.1}% saved | Lazy Deferred: {}",
                        dec.rationale,
                        v3.role_breakdown.anchor,
                        v3.role_breakdown.mobile,
                        v3.role_breakdown.dormant,
                        v3.role_breakdown.cloud_witness,
                        v3.dedup_stats.effective_savings_percent,
                        v3.lazy_repairs_deferred
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        div()
                            .id("v3-worm-snap-btn")
                            .px_3()
                            .py_2()
                            .rounded(px(8.0))
                            .bg(rgb(SURFACE_WELL))
                            .border_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_create_worm_snapshot(cx);
                            }))
                            .child(format!("+ 30-Day WORM Snapshot ({})", v3.snapshots.len())),
                    )
                    .child(
                        div()
                            .id("v3-shamir-btn")
                            .px_3()
                            .py_2()
                            .rounded(px(8.0))
                            .bg(rgb(SURFACE_WELL))
                            .border_1()
                            .border_color(rgba(RIM_SUBTLE))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_split_shamir_shares(cx);
                            }))
                            .child("Generate 2-of-3 Shamir Vault Shares"),
                    ),
            );
        let mut opt_panel = opt_panel;
        if let Some(first_snap) = v3.snapshots.first() {
            let snap_id = first_snap.snapshot_id.clone();
            opt_panel = opt_panel.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .bg(rgb(SURFACE_WELL))
                    .text_xs()
                    .child(format!(
                        "Latest WORM Snapshot: {} ({} objs, {} pinned shards)",
                        first_snap.label, first_snap.object_count, first_snap.pinned_shard_count
                    ))
                    .child(
                        div()
                            .id("v3-restore-snap-btn")
                            .px_2()
                            .py_1()
                            .rounded(px(6.0))
                            .bg(rgb(ACCENT_EMERALD))
                            .text_color(rgb(INK_ON_ACCENT))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_restore_worm_snapshot(snap_id.clone(), cx);
                            }))
                            .child("Restore"),
                    ),
            );
        }
        if !self.v3_shamir_shares.is_empty() {
            let mut shares_col = div()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(rgb(SURFACE_WELL))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_VIOLET))
                        .child("Shamir 2-of-3 Shares (store each share separately):"),
                );
            for (sidx, s) in self.v3_shamir_shares.iter().enumerate() {
                let full_share = format!("s3hive-share-v1:{}:{}:{}", s.index, s.holder_label, s.data_hex);
                let idx_num = s.index;
                shares_col = shares_col.child(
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
                                .text_color(rgb(INK_SECONDARY))
                                .child(format!("#{} ({}): {}", s.index, s.holder_label, s.data_hex)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("v3-copy-share-{sidx}")))
                                .cursor_pointer()
                                .px_2()
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(rgba(GLASS_BTN_BG))
                                .hover(|st| st.bg(rgba(GLASS_BTN_HOVER)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(INK_PRIMARY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_copy_text(
                                        full_share.clone(),
                                        &format!("Copied full Shamir share #{idx_num}"),
                                        cx,
                                    );
                                }))
                                .child(format!("Copy Share #{idx_num}")),
                        ),
                );
            }
            opt_panel = opt_panel.child(shares_col);
        }
        page = page.child(opt_panel);

        // 3. DETERMINISTIC 224-NODE LAB BENCHMARK RESULTS (IF RUN)
        if let Some(lab) = &self.v3_lab_report {
            let mut lab_panel = glass_panel()
                .p_5()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK_PRIMARY))
                        .child(format!(
                            "Deterministic Lab Benchmark (seed={}, {})",
                            lab.seed, lab.fleet_summary
                        )),
                );
            for r in &lab.results {
                lab_panel = lab_panel.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.0))
                        .bg(rgb(SURFACE_WELL))
                        .text_xs()
                        .text_color(rgb(INK_PRIMARY))
                        .child(format!(
                            "{} -> Avail {:.3}% | Repair {:.1} GB | Amp {:.2}x | p99 {:.1} ms | Cloud ${:.2}/TB | {:.0} Wh/d | MetaErr {}",
                            r.label,
                            r.read_availability_percent,
                            r.repair_bandwidth_gb,
                            r.storage_amplification,
                            r.p99_latency_ms,
                            r.cloud_expenditure_usd_tb_mo,
                            r.energy_consumption_wh_day,
                            r.metadata_correctness_violations
                        )),
                );
            }
            page = page.child(lab_panel);
        }

        page = page.child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .gap_4()
                .w_full()
                .child(stat_tile(
                    "GENERATION",
                    format!("Gen #{}", cortex.generation),
                    format!("{} rollbacks protected SLA", cortex.rollbacks),
                    ACCENT_VIOLET,
                ))
                .child(stat_tile(
                    "FITNESS SCORE",
                    format!("{:.1}%", cortex.current_fitness * 100.0),
                    format!("Champion best {:.1}%", cortex.best_fitness * 100.0),
                    ACCENT_EMERALD,
                ))
                .child(stat_tile(
                    "ACTIVE GENOME",
                    g.recommended_profile.label(),
                    format!(
                        "Hedge +{} · {} MB L1 · Scrub {}s",
                        g.hedged_read_fanout, g.hot_cache_mb, g.scrub_interval_secs
                    ),
                    ACCENT_CYAN,
                )),
        );

        let mut arms_panel = glass_panel().p_5().gap_3().child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK_MUTED))
                .child("UCB1 CONTEXTUAL BANDIT ARMS"),
        );

        for arm in &cortex.bandit_arms {
            arms_panel = arms_panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_PRIMARY))
                                    .child(arm.arm.name()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(INK_MUTED))
                                    .child(format!("{} pulls · reward {:.2}", arm.pulls, arm.mean_reward)),
                            ),
                    )
                    .child(progress_meter(arm.mean_reward, ACCENT_VIOLET)),
            );
        }
        page = page.child(arms_panel);

        let mut log = glass_panel().p_5().gap_2().child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK_MUTED))
                .child("EVOLUTION LOG"),
        );

        if cortex.history.is_empty() {
            log = log.child(
                div()
                    .py_4()
                    .text_xs()
                    .text_color(rgb(INK_MUTED))
                    .child("Autonomous evolution fires every 12s, or click 'Evolve DNA' in the top bar."),
            );
        } else {
            for dec in cortex.history.iter().rev().take(10) {
                log = log.child(
                    div()
                        .px_4()
                        .py_3()
                        .rounded(px(10.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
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
                                        .child(if dec.rolled_back {
                                            soft_chip(
                                                format!("Gen #{} Rollback", dec.generation),
                                                TINT_RED_BG,
                                                TINT_RED_BD,
                                                ACCENT_ROSE,
                                            )
                                        } else {
                                            soft_chip(
                                                format!("Gen #{}", dec.generation),
                                                TINT_VIOLET_BG,
                                                TINT_VIOLET_BD,
                                                ACCENT_VIOLET,
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child(dec.arm.name()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(ACCENT_EMERALD))
                                        .child(format!(
                                            "{:.1}% -> {:.1}%",
                                            dec.fitness_before * 100.0,
                                            dec.fitness_after * 100.0
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child(dec.rationale.clone()),
                        ),
                );
            }
        }

        page.child(log)
    }

    // =========================================================================
    // VIEW 5: Adaptive Immune Defense (Pro / Tech mode)
    // =========================================================================
    pub(crate) fn render_immune_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let imm = &self.status.immune;
        let bucket = self.selected_bucket.clone();

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0();

        page = page.child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(4.0))
                .w_full()
                .child(
                    div()
                        .w_full()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK_PRIMARY))
                        .child("Adaptive Immune Defense"),
                )
                .child(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(rgb(INK_SECONDARY))
                        .child("Byzantine peer quarantine, BLAKE3 bit-rot neutralization, T-Cell rate shield, and Ransomware delete protection."),
                ),
        );

        page = page.child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .gap_4()
                .w_full()
                .child(stat_tile(
                    "BIT-ROT CAUGHT",
                    format!("{}", imm.bit_rot_neutralized),
                    "Verified via BLAKE3 · healed via RS".into(),
                    ACCENT_EMERALD,
                ))
                .child(stat_tile(
                    "QUARANTINED",
                    format!("{}", imm.quarantined_nodes.len()),
                    format!("{} Byzantine strikes", imm.byzantine_strikes_total),
                    ACCENT_VIOLET,
                ))
                .child(stat_tile(
                    "RANSOMWARE SHIELDS",
                    format!("{}", imm.ransomware_shields_triggered),
                    format!("Triggers @ {} deletes/10s", imm.ransomware_delete_threshold),
                    ACCENT_HONEY,
                ))
                .child(stat_tile(
                    "T-CELL CEILING",
                    format!("{} rps", imm.rate_limit_rps),
                    format!("{} floods throttled", imm.throttled_requests),
                    ACCENT_BLUE,
                )),
        );

        page = page.child(
            glass_panel()
                .px_5()
                .py_4()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_PRIMARY))
                                .child("Active Antigen Drills"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child("Simulate a rapid mass-delete ransomware storm or inject disk bit-rot to test real-time self-defense."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("btn-sim-ransomware")
                                .cursor_pointer()
                                .px_3()
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(rgba(TINT_GOLD_BG))
                                .hover(|s| s.bg(rgba(TINT_GOLD_BD)))
                                .border_1()
                                .border_color(rgba(TINT_GOLD_BD))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_HONEY))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_simulate_ransomware(&bucket, cx);
                                }))
                                .child("Simulate Delete Storm"),
                        )
                        .child(
                            div()
                                .id("btn-imm-bitrot")
                                .cursor_pointer()
                                .px_3()
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(rgba(TINT_RED_BG))
                                .hover(|s| s.bg(rgba(TINT_RED_BD)))
                                .border_1()
                                .border_color(rgba(TINT_RED_BD))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_ROSE))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_inject_bit_rot(cx);
                                }))
                                .child("Inject Bit-Rot"),
                        ),
                ),
        );

        let mut alerts = glass_panel().p_5().gap_2().child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK_MUTED))
                .child("IMMUNE ALERTS"),
        );

        if imm.recent_alerts.is_empty() {
            alerts = alerts.child(
                div()
                    .py_4()
                    .text_xs()
                    .text_color(rgb(ACCENT_EMERALD))
                    .child("All healthy — zero active threats detected."),
            );
        } else {
            for alert in imm.recent_alerts.iter().rev().take(12) {
                alerts = alerts.child(
                    div()
                        .px_4()
                        .py_3()
                        .rounded(px(10.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(soft_chip(
                                    alert.kind.clone(),
                                    TINT_RED_BG,
                                    TINT_RED_BD,
                                    ACCENT_ROSE,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(alert.target.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(INK_SECONDARY))
                                .child(alert.action_taken.clone()),
                        ),
                );
            }
        }

        page.child(alerts)
    }

    // =========================================================================
    // VIEW 6: S3 & Swarm REST API Console (Pro / Tech mode)
    // =========================================================================
    pub(crate) fn render_api_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ep = &self.core.endpoint_url;
        let snippets = [
            ("List Buckets (S3 XML)", format!("curl {ep}/")),
            ("Upload Local File (S3 PUT)", format!("curl -X PUT {ep}/hive-media/photo.png --data-binary @/path/to/file.png")),
            ("Download with HTTP Range (206)", format!("curl -H 'Range: bytes=0-31' {ep}/hive-media/welcome-to-s3-fly.txt")),
            ("AWS CLI v2 Compatible", format!("AWS_ACCESS_KEY_ID=s3flyadmin AWS_SECRET_ACCESS_KEY=s3flysecretkey aws --endpoint-url {ep} s3 ls")),
            ("Organism 11-Nines Status (JSON)", format!("curl {ep}/_fly/status | jq")),
            ("List BitTorrent Groups (JSON)", format!("curl {ep}/_fly/groups | jq")),
        ];

        let mut list = glass_panel().p_5().gap_3().child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK_PRIMARY))
                        .child("S3-Compatible REST XML & BitTorrent Swarm API"),
                )
                .child(soft_chip(
                    format!("Listening · {ep}"),
                    TINT_GREEN_BG,
                    TINT_GREEN_BD,
                    ACCENT_EMERALD,
                )),
        );

        for (idx, (title, cmd)) in snippets.into_iter().enumerate() {
            let copy_val = cmd.clone();
            list = list.child(
                div()
                    .px_4()
                    .py_3()
                    .flex_shrink_0()
                    .rounded(px(10.0))
                    .bg(rgb(SURFACE_WELL))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK_MUTED))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(INK_PRIMARY))
                                    .child(cmd),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-snip-{idx}")))
                            .cursor_pointer()
                            .px_3()
                            .py(px(5.0))
                            .rounded_full()
                            .bg(rgba(GLASS_BTN_BG))
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(INK_ON_ACCENT)))
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(INK_PRIMARY))
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_copy_text(copy_val.clone(), "Copied command to clipboard", cx);
                            }))
                            .child("Copy"),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0()
            .child(list)
    }

    // =========================================================================
    // VIEW 7: Settings (Fixed Zero-Overflow 2-Up Mode Cards + Tactile Switches!)
    // =========================================================================
    pub(crate) fn render_settings_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tech = self.is_tech();
        let bucket_name = self.selected_bucket.clone();
        let bucket_cfg = self
            .buckets
            .iter()
            .find(|b| b.name == bucket_name)
            .cloned();
        let versioning_on = bucket_cfg
            .as_ref()
            .map(|b| b.versioning == VersioningState::Enabled)
            .unwrap_or(false);
        let sse_on = bucket_cfg
            .as_ref()
            .map(|b| b.encryption.enabled)
            .unwrap_or(true);

        let b_ver = bucket_name.clone();
        let b_sse = bucket_name.clone();
        let ep_copy = self.core.endpoint_url.clone();

        let mut page = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_5()
            .w_full()
            .min_w_0();

        page = page.child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(4.0))
                .w_full()
                .child(
                    div()
                        .w_full()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK_PRIMARY))
                        .child("Settings"),
                )
                .child(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(rgb(INK_SECONDARY))
                        .child("Tune your S3-Fly experience, space protection, and distributed hive engine."),
                ),
        );

        // 1. Hero Experience Mode Knob Card (STRICT min_w_0 + overflow_hidden -> ZERO clipping!)
        page = page.child(
            glass_panel()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child("Interface Mode"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Switch cleanly between everyday cloud storage and the full distributed S3 engineering workbench."),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if !tech { ACCENT_HONEY } else { INK_MUTED }))
                                        .child("Simple"),
                                )
                                .child(
                                    div()
                                        .id("knob-user-mode")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_mode(cx);
                                        }))
                                        .child(toggle_knob(tech, ACCENT_BLUE)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if tech { ACCENT_BLUE } else { INK_MUTED }))
                                        .child("Pro / Tech"),
                                ),
                        ),
                )
                // Strictly bounded 3-up view mode comparison cards (Everyday | Standard | Pro)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_3()
                        .w_full()
                        .min_w_0()
                        .child(
                            div()
                                .id("card-mode-everyday")
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .p_4()
                                .rounded(px(12.0))
                                .bg(rgb(if self.is_everyday() {
                                    SURFACE_ELEVATED
                                } else {
                                    SURFACE_WELL
                                }))
                                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                .border_1()
                                .border_color(if self.is_everyday() {
                                    rgba(TINT_BLUE_BD)
                                } else {
                                    rgba(RIM_SUBTLE)
                                })
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_mode(UserMode::Everyday, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child("Everyday"),
                                        )
                                        .child(if self.is_everyday() {
                                            soft_chip("Active", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                                        } else {
                                            neutral_chip("Non-Tech")
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Clean, distraction-free personal cloud drive with zero technical jargon — ideal for family & everyday use."),
                                ),
                        )
                        .child(
                            div()
                                .id("card-mode-simple")
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .p_4()
                                .rounded(px(12.0))
                                .bg(rgb(if self.mode == UserMode::Simple {
                                    SURFACE_ELEVATED
                                } else {
                                    SURFACE_WELL
                                }))
                                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                .border_1()
                                .border_color(if self.mode == UserMode::Simple {
                                    rgba(TINT_GOLD_BD)
                                } else {
                                    rgba(RIM_SUBTLE)
                                })
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_mode(UserMode::Simple, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child("Standard"),
                                        )
                                        .child(if self.mode == UserMode::Simple {
                                            soft_chip("Active", TINT_GOLD_BG, TINT_GOLD_BD, ACCENT_HONEY)
                                        } else {
                                            neutral_chip("Hive 3D")
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Family drive with the interactive 3D Hive visualization, device reliability weights & youth migration."),
                                ),
                        )
                        .child(
                            div()
                                .id("card-mode-tech")
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .p_4()
                                .rounded(px(12.0))
                                .bg(rgb(if tech { SURFACE_ELEVATED } else { SURFACE_WELL }))
                                .hover(|s| s.bg(rgb(SURFACE_ELEVATED)))
                                .border_1()
                                .border_color(if tech {
                                    rgba(TINT_BLUE_BD)
                                } else {
                                    rgba(RIM_SUBTLE)
                                })
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_mode(UserMode::Tech, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(INK_PRIMARY))
                                                .child("Pro Workbench"),
                                        )
                                        .child(if tech {
                                            soft_chip("Active", TINT_BLUE_BG, TINT_BLUE_BD, ACCENT_BLUE)
                                        } else {
                                            neutral_chip("Engineers")
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Full S3 workbench: RS shards, BLAKE3 proofs, Chaos Lab, BitTorrent torrents, AI Cortex, Immune & REST API."),
                                ),
                        ),
                ),
        );

        // 2. Space Protection Switches
        page = page.child(
            glass_panel()
                .p_5()
                .gap_4()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .child(format!("PROTECTION FOR '{}'", bucket_name.to_uppercase())),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child("Version History"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Keep older versions safely whenever files are overwritten or deleted."),
                                ),
                        )
                        .child(
                            div()
                                .id("set-knob-versioning")
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_toggle_versioning(&b_ver, cx);
                                }))
                                .child(toggle_knob(versioning_on, ACCENT_EMERALD)),
                        ),
                )
                .child(div().w_full().h(px(1.0)).bg(rgba(RIM_SUBTLE)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child(if tech {
                                            "Server-Side Encryption (SSE-S3 AES-256-GCM)"
                                        } else {
                                            "End-to-End File Encryption"
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Encrypt every uploaded file before splitting pieces across the hive."),
                                ),
                        )
                        .child(
                            div()
                                .id("set-knob-encryption")
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_toggle_encryption(&b_sse, cx);
                                }))
                                .child(toggle_knob(sse_on, ACCENT_BLUE)),
                        ),
                )
                .child(div().w_full().h(px(1.0)).bg(rgba(RIM_SUBTLE)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child("Automatic Ransomware & Bit-Rot Shield"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child("Always active — automatically preserves versions during rapid delete storms and repairs corrupted shards."),
                                ),
                        )
                        .child(soft_chip("Always On", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)),
                ),
        );

        // 3. Zero-Server Cryptographic User Identity ("Link My Devices") & 16-Word Vault Key
        let phrase_copy = self.vault_info.recovery_phrase.clone();
        let id_uri_copy = self.vault_info.identity_uri.clone();
        let mut vault_card = glass_panel()
            .p_5()
            .gap_3()
            .border_color(rgba(TINT_VIOLET_BD))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(INK_PRIMARY))
                                            .child("Link My Devices (16-Word Cryptographic User Identity)"),
                                    )
                                    .child(soft_chip(
                                        self.vault_info.owner_id.clone(),
                                        TINT_VIOLET_BG,
                                        TINT_VIOLET_BD,
                                        ACCENT_VIOLET,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child("Scan this QR on your iPhone/iPad or paste the link to unify your own devices: shared Private Lockbox access + combined 'My data' accounting, while other members stay under 'For others'."),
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
                                    .id("set-toggle-qr")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_BLUE))
                                    .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(rgb(INK_ON_ACCENT))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_identity_qr = !this.show_identity_qr;
                                        cx.notify();
                                    }))
                                    .child(if self.show_identity_qr {
                                        "Hide QR"
                                    } else {
                                        "Show Pairing QR"
                                    }),
                            )
                            .child(
                                div()
                                    .id("set-copy-id-link")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(6.0))
                                    .rounded_full()
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .text_color(rgb(INK_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_copy_text(
                                            id_uri_copy.clone(),
                                            "Copied s3fly://identity pairing link",
                                            cx,
                                        );
                                    }))
                                    .child("Copy Link"),
                            ),
                    ),
            );

        if self.show_identity_qr {
            vault_card = vault_card.child(
                div()
                    .w_full()
                    .p_4()
                    .rounded(px(12.0))
                    .bg(rgb(SURFACE_WELL))
                    .border_1()
                    .border_color(rgba(RIM_SUBTLE))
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
                                    .text_color(rgb(INK_PRIMARY))
                                    .child("Scan with S3-Hive on iPhone or iPad"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child("Open S3-Hive on iPhone -> Lab & Safety -> Link My Devices -> Scan QR Code. Any existing Private Lockbox files on your iPhone auto-migrate to this User Identity with zero data loss."),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(ACCENT_HONEY))
                                    .child("Keep this QR private: only scan it with devices you personally own."),
                            ),
                    ),
            );
        }

        page = page.child(
            vault_card
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(9.0))
                        .bg(rgb(SURFACE_WELL))
                        .border_1()
                        .border_color(rgba(RIM_SUBTLE))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_VIOLET))
                                .child(self.vault_info.recovery_phrase.clone()),
                        )
                        .child(
                            div()
                                .id("set-copy-vault-phrase")
                                .cursor_pointer()
                                .px_3()
                                .py(px(4.0))
                                .rounded(px(7.0))
                                .bg(rgba(GLASS_BTN_BG))
                                .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(INK_PRIMARY))
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_copy_text(
                                        phrase_copy.clone(),
                                        "Copied 16-word Vault Identity recovery phrase",
                                        cx,
                                    );
                                }))
                                .child("Copy Phrase"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(self.render_input_field(
                            "inp-vault-recover",
                            ActiveInput::VaultRecover,
                            &self.input_vault_phrase,
                            "Link this Mac: paste s3fly://identity?... or 16-word recovery phrase (Cmd+V)...",
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .id("set-restore-vault")
                                .cursor_pointer()
                                .px_4()
                                .py(px(7.0))
                                .rounded_full()
                                .bg(rgb(ACCENT_BLUE))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                                .text_xs()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_ON_ACCENT))
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_submit_vault_recover(cx);
                                }))
                                .child("Link Device"),
                        ),
                ),
        );

        // 4. Matching Aero Hive 3D Web UI & Optional LAN/iPhone Passcode
        let lan_ui_copy = self.p2p_status.lan_web_ui_url.clone();
        page = page.child(
            glass_panel()
                .p_5()
                .gap_3()
                .border_color(rgba(TINT_CYAN_BD))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(INK_PRIMARY))
                                        .child("Aero Hive 3D Web UI & Optional LAN Passcode"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(rgb(INK_SECONDARY))
                                        .child(format!(
                                            "Local: {}  ·  Wi-Fi / iPhone: {}",
                                            self.p2p_status.web_ui_url, self.p2p_status.lan_web_ui_url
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
                                .child(if self.web_passcode_enabled {
                                    soft_chip("Passcode On", TINT_GREEN_BG, TINT_GREEN_BD, ACCENT_EMERALD)
                                } else {
                                    neutral_chip("No Passcode")
                                })
                                .child(
                                    div()
                                        .id("set-copy-lan-ui")
                                        .cursor_pointer()
                                        .px_3()
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(rgba(GLASS_BTN_BG))
                                        .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .text_color(rgb(INK_SECONDARY))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_copy_text(
                                                lan_ui_copy.clone(),
                                                "Copied Wi-Fi Web UI URL for iPhone/LAN browser",
                                                cx,
                                            );
                                        }))
                                        .child("Copy LAN URL"),
                                )
                                .child(
                                    div()
                                        .id("set-open-web-ui")
                                        .cursor_pointer()
                                        .px_4()
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK_ON_ACCENT))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.action_open_web_ui(cx);
                                        }))
                                        .child("Open Web UI"),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(self.render_input_field(
                            "inp-web-passcode",
                            ActiveInput::WebPasscode,
                            &self.input_web_passcode,
                            "Set optional passcode for iPhone / Wi-Fi browsers (localhost stays instant)...",
                            true,
                            cx,
                        ))
                        .child(
                            div()
                                .id("set-save-passcode")
                                .cursor_pointer()
                                .px_3()
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgba(TINT_GREEN_BG))
                                .hover(|s| s.bg(rgba(TINT_GREEN_BD)))
                                .border_1()
                                .border_color(rgba(TINT_GREEN_BD))
                                .text_xs()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT_EMERALD))
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_submit_web_passcode(cx);
                                }))
                                .child("Save Passcode"),
                        )
                        .child(
                            div()
                                .id("set-clear-passcode")
                                .cursor_pointer()
                                .px_3()
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgba(GLASS_BTN_BG))
                                .hover(|s| s.bg(rgba(GLASS_BTN_HOVER)))
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(rgb(INK_SECONDARY))
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_clear_web_passcode(cx);
                                }))
                                .child("Disable"),
                        ),
                ),
        );

        if tech {
            let g = &self.status.cortex.active_genome;
            page = page.child(
                glass_panel()
                    .p_5()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK_MUTED))
                            .child("PRO ENGINE & S3 GATEWAY"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(rgb(INK_SECONDARY))
                                    .child(format!(
                                        "Endpoint: {} · Access Key: s3flyadmin · Profile: {} · Hedged Fanout: +{} · L1 Cache: {} MB",
                                        self.core.endpoint_url,
                                        g.recommended_profile.label(),
                                        g.hedged_read_fanout,
                                        g.hot_cache_mb
                                    )),
                            )
                            .child(
                                div()
                                    .id("set-copy-ep")
                                    .cursor_pointer()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded_full()
                                    .bg(rgba(GLASS_BTN_BG))
                                    .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(INK_ON_ACCENT)))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK_PRIMARY))
                                    .flex_shrink_0()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_copy_text(
                                            ep_copy.clone(),
                                            "Copied S3 endpoint URL to clipboard",
                                            cx,
                                        );
                                    }))
                                    .child("Copy Endpoint"),
                            ),
                    ),
            );
        }

        page
    }
}
