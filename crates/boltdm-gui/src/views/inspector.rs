use crate::theme::{format_bytes, format_eta, format_speed, Palette};
use crate::widgets::download_row::status_badge;
use crate::widgets::segment_bar::show_segment_map;
use crate::widgets::speed_graph::show_speed_graph;
use boltdm_core::{DownloadId, DownloadSnapshot, DownloadStatus};
use chrono::Local;
use egui::{Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorAction {
    Close,
    OpenFile(DownloadId),
    OpenFolder(DownloadId),
    CopyUrl(DownloadId),
    VerifySha256(DownloadId),
    CopySha256(DownloadId),
    StartNow(DownloadId),
    SchedulePlus15m(DownloadId),
    ClearSchedule(DownloadId),
}

pub fn show_inspector(
    ui: &mut Ui,
    dl: &DownloadSnapshot,
    expected_sha256: &mut String,
    hashing_in_progress: bool,
    palette: &Palette,
) -> Option<InspectorAction> {
    let mut action = None;

    Frame::new()
        .fill(palette.bg_sidebar)
        .stroke(Stroke::new(1.2_f32, palette.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top bar: perfectly vertically aligned title + status chip + action buttons
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(&dl.filename)
                            .strong()
                            .size(16.0)
                            .color(palette.text_primary),
                    );
                    let (st_lbl, st_col) = status_badge(&dl.status, palette);
                    Frame::new()
                        .fill(st_col.linear_multiply(0.18))
                        .stroke(Stroke::new(1.0_f32, st_col.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(st_lbl)
                                    .size(12.5)
                                    .strong()
                                    .color(st_col),
                            );
                        });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new("Hide").min_size(Vec2::new(56.0, 30.0)))
                            .on_hover_text("Hide this details panel")
                            .clicked()
                        {
                            action = Some(InspectorAction::Close);
                        }
                        if ui
                            .add(Button::new("Copy Link").min_size(Vec2::new(82.0, 30.0)))
                            .clicked()
                        {
                            action = Some(InspectorAction::CopyUrl(dl.id));
                        }
                        if ui
                            .add(Button::new("Open Folder").min_size(Vec2::new(96.0, 30.0)))
                            .clicked()
                        {
                            action = Some(InspectorAction::OpenFolder(dl.id));
                        }
                        if dl.status == DownloadStatus::Completed
                            && ui
                                .add(
                                    Button::new(
                                        RichText::new("Open File")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(palette.success_bg)
                                    .min_size(Vec2::new(90.0, 30.0)),
                                )
                                .clicked()
                        {
                            action = Some(InspectorAction::OpenFile(dl.id));
                        }
                        if dl.status == DownloadStatus::Scheduled {
                            if ui
                                .add(Button::new("Cancel Schedule").min_size(Vec2::new(0.0, 30.0)))
                                .clicked()
                            {
                                action = Some(InspectorAction::ClearSchedule(dl.id));
                            }
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("Start Now")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(palette.accent_bg)
                                    .min_size(Vec2::new(88.0, 30.0)),
                                )
                                .clicked()
                            {
                                action = Some(InspectorAction::StartNow(dl.id));
                            }
                        } else if dl.status == DownloadStatus::Paused
                            && ui
                                .add(Button::new("Start in 15 min").min_size(Vec2::new(0.0, 30.0)))
                                .clicked()
                        {
                            action = Some(InspectorAction::SchedulePlus15m(dl.id));
                        }
                    });
                },
            );

            ui.add_space(10.0);

            // Spacious 2-column visualization row with clear visual separation (16px gutter)
            let prev_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.columns(2, |cols| {
                // Left Card: Download Parts Progress
                Frame::new()
                    .fill(palette.bg_card)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(&mut cols[0], |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("DOWNLOAD PARTS")
                                        .size(12.5)
                                        .strong()
                                        .color(palette.text_secondary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let info = if dl.supports_range {
                                        format!("{} connections · {} active", dl.connections, dl.active_workers)
                                    } else if dl.total_size.is_none() && dl.downloaded_bytes == 0 {
                                        "Waiting to start".to_string()
                                    } else {
                                        "Standard connection".to_string()
                                    };
                                    ui.label(
                                        RichText::new(info)
                                            .size(12.5)
                                            .color(palette.text_secondary),
                                    );
                                });
                            },
                        );
                        ui.add_space(6.0);
                        show_segment_map(ui, dl, palette, 46.0);
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            ui.colored_label(palette.accent, "● Active");
                            ui.colored_label(palette.success, "● Complete");
                            ui.colored_label(palette.warning, "● Paused");
                            ui.colored_label(palette.danger, "● Problem");
                        });
                        ui.add_space(6.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 20.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                let size_info = match dl.total_size {
                                    Some(t) => format!(
                                        "{} of {} ({:.1}%)",
                                        format_bytes(dl.downloaded_bytes),
                                        format_bytes(t),
                                        dl.progress_fraction() * 100.0
                                    ),
                                    None => format_bytes(dl.downloaded_bytes),
                                };
                                ui.label(
                                    RichText::new(size_info)
                                        .size(13.0)
                                        .color(palette.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(ts) = dl.scheduled_at {
                                        let local_str = ts.with_timezone(&Local).format("%H:%M");
                                        ui.label(
                                            RichText::new(format!("Scheduled: {local_str}"))
                                                .size(13.0)
                                                .color(palette.schedule),
                                        );
                                    } else if dl.status == DownloadStatus::Downloading {
                                        ui.label(
                                            RichText::new(format_eta(dl.eta_seconds))
                                                .size(13.0)
                                                .color(palette.text_secondary),
                                        );
                                    }
                                });
                            },
                        );
                    });

                // Right Card: Live Speed Graph
                Frame::new()
                    .fill(palette.bg_card)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(&mut cols[1], |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("LIVE SPEED")
                                        .size(12.5)
                                        .strong()
                                        .color(palette.text_secondary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_speed(dl.speed_bps))
                                            .size(14.0)
                                            .strong()
                                            .color(palette.accent),
                                    );
                                });
                            },
                        );
                        ui.add_space(6.0);
                        show_speed_graph(ui, &dl.speed_history, palette, 72.0);
                    });
            });
            ui.spacing_mut().item_spacing = prev_spacing;

            ui.add_space(10.0);

            // Clean, aligned Saved Location & Link rows
            egui::Grid::new("inspector_meta_grid")
                .num_columns(2)
                .spacing(Vec2::new(10.0, 4.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Saved in:")
                            .size(13.5)
                            .strong()
                            .color(palette.text_secondary),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(dl.dest_path.to_string_lossy().as_ref())
                                .size(13.5)
                                .color(palette.text_primary),
                        )
                        .truncate(),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Download link:")
                            .size(13.5)
                            .strong()
                            .color(palette.text_secondary),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&dl.final_url)
                                .size(13.0)
                                .color(palette.text_secondary),
                        )
                        .truncate(),
                    );
                    ui.end_row();
                });

            if dl.status == DownloadStatus::Completed {
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 30.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("File Checksum (SHA-256):")
                                .size(13.0)
                                .strong()
                                .color(palette.text_secondary),
                        );
                        if hashing_in_progress {
                            ui.spinner();
                            ui.label(
                                RichText::new("Checking file integrity...")
                                    .size(13.0)
                                    .color(palette.accent),
                            );
                        } else if let Some(ref hash) = dl.sha256 {
                            let short_hash = if hash.len() > 24 {
                                format!("{}...{}", &hash[..12], &hash[hash.len() - 12..])
                            } else {
                                hash.clone()
                            };
                            ui.label(
                                RichText::new(short_hash)
                                    .size(13.0)
                                    .monospace()
                                    .color(palette.text_primary),
                            )
                            .on_hover_text(hash);
                            if ui.add(Button::new("Copy Hash").min_size(Vec2::new(0.0, 26.0))).clicked() {
                                action = Some(InspectorAction::CopySha256(dl.id));
                            }
                            ui.add_sized(
                                Vec2::new(220.0, 26.0),
                                TextEdit::singleline(expected_sha256)
                                    .hint_text("Paste expected hash to verify..."),
                            );
                            let trimmed = expected_sha256.trim();
                            if !trimmed.is_empty() {
                                if trimmed.eq_ignore_ascii_case(hash) {
                                    ui.label(
                                        RichText::new("FILE MATCHES")
                                            .size(13.0)
                                            .strong()
                                            .color(palette.success),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("DOES NOT MATCH")
                                            .size(13.0)
                                            .strong()
                                            .color(palette.danger),
                                    );
                                }
                            }
                        } else if ui
                            .add(Button::new("Verify File Integrity").min_size(Vec2::new(0.0, 28.0)))
                            .clicked()
                        {
                            action = Some(InspectorAction::VerifySha256(dl.id));
                        }
                    },
                );
            }
        });

    action
}
