use crate::theme::{format_bytes, format_eta, format_speed, Palette};
use crate::widgets::download_row::status_badge;
use crate::widgets::segment_bar::show_segment_map;
use crate::widgets::speed_graph::show_speed_graph;
use boltdm_core::{DownloadId, DownloadSnapshot, DownloadStatus};
use chrono::Local;
use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit, Ui, Vec2};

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
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top bar of inspector
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&dl.filename)
                        .strong()
                        .size(14.0)
                        .color(palette.text_primary),
                );
                let (st_lbl, st_col) = status_badge(&dl.status, palette);
                ui.label(
                    RichText::new(format!("[{st_lbl}]"))
                        .small()
                        .strong()
                        .color(st_col),
                );

                if !dl.custom_headers.is_empty() {
                    ui.label(
                        RichText::new(format!("({} custom hdrs)", dl.custom_headers.len()))
                            .small()
                            .color(palette.text_secondary),
                    );
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text("Close inspector")
                        .clicked()
                    {
                        action = Some(InspectorAction::Close);
                    }
                    if ui.small_button("Copy URL").clicked() {
                        action = Some(InspectorAction::CopyUrl(dl.id));
                    }
                    if ui.small_button("Show in Folder").clicked() {
                        action = Some(InspectorAction::OpenFolder(dl.id));
                    }
                    if dl.status == DownloadStatus::Completed
                        && ui.small_button("Open File").clicked()
                    {
                        action = Some(InspectorAction::OpenFile(dl.id));
                    }
                    if dl.status == DownloadStatus::Scheduled {
                        if ui.small_button("Clear Schedule").clicked() {
                            action = Some(InspectorAction::ClearSchedule(dl.id));
                        }
                        if ui.small_button("Start Now").clicked() {
                            action = Some(InspectorAction::StartNow(dl.id));
                        }
                    } else if dl.status == DownloadStatus::Paused
                        && ui.small_button("Schedule +15m").clicked()
                    {
                        action = Some(InspectorAction::SchedulePlus15m(dl.id));
                    }
                });
            });

            ui.add_space(6.0);

            // Visualizations row: Segment Map (left) + Speed Graph (right)
            ui.columns(2, |cols| {
                cols[0].vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("SEGMENT MAP (DYNAMIC WORK-STEALING)")
                                .small()
                                .strong()
                                .color(palette.text_secondary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let info = if dl.supports_range {
                                format!(
                                    "{} active • {} segments",
                                    dl.active_workers,
                                    dl.segments.len()
                                )
                            } else if dl.total_size.is_none() && dl.downloaded_bytes == 0 {
                                "Pending probe".to_string()
                            } else {
                                "Single-stream".to_string()
                            };
                            ui.label(RichText::new(info).small().color(palette.text_secondary));
                        });
                    });
                    ui.add_space(4.0);
                    show_segment_map(ui, dl, palette, 46.0);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let size_info = match dl.total_size {
                            Some(t) => format!(
                                "{} / {} ({:.2}%)",
                                format_bytes(dl.downloaded_bytes),
                                format_bytes(t),
                                dl.progress_fraction() * 100.0
                            ),
                            None => format_bytes(dl.downloaded_bytes),
                        };
                        ui.label(RichText::new(size_info).small().color(palette.text_secondary));
                        ui.label(RichText::new("•").small().color(palette.text_secondary));
                        if let Some(ts) = dl.scheduled_at {
                            let local_str = ts.with_timezone(&Local).format("%H:%M:%S");
                            ui.label(
                                RichText::new(format!("Scheduled: {local_str}"))
                                    .small()
                                    .color(palette.accent),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("ETA: {}", format_eta(dl.eta_seconds)))
                                    .small()
                                    .color(palette.text_secondary),
                            );
                        }
                    });
                });

                cols[1].vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("THROUGHPUT")
                                .small()
                                .strong()
                                .color(palette.text_secondary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_speed(dl.speed_bps))
                                    .small()
                                    .strong()
                                    .color(palette.accent),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    show_speed_graph(ui, &dl.speed_history, palette, 64.0);
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            // Metadata + SHA-256 verification strip
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Path:")
                        .small()
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(dl.dest_path.to_string_lossy().as_ref())
                            .small()
                            .color(palette.text_primary),
                    )
                    .truncate(),
                );
            });

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("URL:")
                        .small()
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&dl.final_url)
                            .small()
                            .color(palette.text_secondary),
                    )
                    .truncate(),
                );
            });

            if dl.status == DownloadStatus::Completed {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("SHA-256:")
                            .small()
                            .strong()
                            .color(palette.text_secondary),
                    );
                    if hashing_in_progress {
                        ui.spinner();
                        ui.label(RichText::new("Hashing file...").small().color(palette.accent));
                    } else if let Some(ref hash) = dl.sha256 {
                        ui.label(
                            RichText::new(hash)
                                .small()
                                .monospace()
                                .color(palette.text_primary),
                        );
                        if ui.small_button("Copy").clicked() {
                            action = Some(InspectorAction::CopySha256(dl.id));
                        }
                        ui.add_sized(
                            Vec2::new(200.0, 20.0),
                            TextEdit::singleline(expected_sha256)
                                .hint_text("Compare expected SHA-256..."),
                        );
                        let trimmed = expected_sha256.trim();
                        if !trimmed.is_empty() {
                            if trimmed.eq_ignore_ascii_case(hash) {
                                ui.label(
                                    RichText::new("MATCH")
                                        .small()
                                        .strong()
                                        .color(palette.success),
                                );
                            } else {
                                ui.label(
                                    RichText::new("MISMATCH")
                                        .small()
                                        .strong()
                                        .color(palette.danger),
                                );
                            }
                        }
                    } else if ui.small_button("Verify SHA-256").clicked() {
                        action = Some(InspectorAction::VerifySha256(dl.id));
                    }
                });
            }
        });

    action
}
