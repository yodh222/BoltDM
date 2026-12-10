use crate::theme::{file_type_badge, format_bytes, format_eta, format_speed, Palette};
use boltdm_core::{DownloadId, DownloadSnapshot, DownloadStatus};
use chrono::{Local, Utc};
use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Select(DownloadId),
    Pause(DownloadId),
    Resume(DownloadId),
    OpenFile(DownloadId),
    OpenFolder(DownloadId),
    MoveUp(DownloadId),
    MoveDown(DownloadId),
    RequestDelete(DownloadId),
}

pub fn show_download_row(
    ui: &mut Ui,
    dl: &DownloadSnapshot,
    selected: bool,
    palette: &Palette,
) -> Option<RowAction> {
    let mut action: Option<RowAction> = None;

    let bg = if selected {
        palette.bg_card_selected
    } else {
        palette.bg_card
    };
    let border = if selected {
        Stroke::new(1.2_f32, palette.accent)
    } else {
        Stroke::new(1.0_f32, palette.border)
    };

    let frame = Frame::new()
        .fill(bg)
        .stroke(border)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9));

    let resp = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // Left: File type badge
            let (badge_txt, badge_color) = file_type_badge(&dl.filename);
            let (badge_rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
            let painter = ui.painter_at(badge_rect);
            painter.rect_filled(
                badge_rect,
                CornerRadius::same(8),
                badge_color.linear_multiply(0.18),
            );
            painter.rect_stroke(
                badge_rect,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, badge_color.linear_multiply(0.5)),
                StrokeKind::Inside,
            );
            painter.text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                badge_txt,
                egui::FontId::proportional(11.5),
                badge_color,
            );

            ui.add_space(6.0);

            // Middle: Filename, metrics, progress bar
            ui.vertical(|ui| {
                // Top row: filename + source chip + inline action buttons on the right
                ui.horizontal(|ui| {
                    let name_text = RichText::new(&dl.filename)
                        .strong()
                        .size(13.5)
                        .color(palette.text_primary);
                    let name_resp = ui
                        .add(egui::Label::new(name_text).truncate().sense(Sense::click()))
                        .on_hover_text(&dl.final_url);
                    if name_resp.clicked() {
                        action = Some(RowAction::Select(dl.id));
                    }
                    if name_resp.double_clicked() && dl.status == DownloadStatus::Completed {
                        action = Some(RowAction::OpenFile(dl.id));
                    }

                    if dl.source.as_deref() == Some("browser") {
                        Frame::new()
                            .fill(palette.accent.linear_multiply(0.15))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Browser")
                                        .size(10.0)
                                        .strong()
                                        .color(palette.accent),
                                );
                            });
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text("Remove download")
                            .clicked()
                        {
                            action = Some(RowAction::RequestDelete(dl.id));
                        }

                        if ui
                            .small_button("Folder")
                            .on_hover_text("Show in Explorer")
                            .clicked()
                        {
                            action = Some(RowAction::OpenFolder(dl.id));
                        }

                        match dl.status {
                            DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Queued => {
                                if ui.small_button("Pause").clicked() {
                                    action = Some(RowAction::Pause(dl.id));
                                }
                            }
                            DownloadStatus::Scheduled => {
                                if ui.small_button("Start Now").clicked() {
                                    action = Some(RowAction::Resume(dl.id));
                                }
                            }
                            DownloadStatus::Paused => {
                                if ui.small_button("Resume").clicked() {
                                    action = Some(RowAction::Resume(dl.id));
                                }
                            }
                            DownloadStatus::Failed(_) => {
                                if ui.small_button("Retry").clicked() {
                                    action = Some(RowAction::Resume(dl.id));
                                }
                            }
                            DownloadStatus::Completed => {
                                if ui.small_button("Open").clicked() {
                                    action = Some(RowAction::OpenFile(dl.id));
                                }
                            }
                        }

                        if dl.status != DownloadStatus::Completed {
                            if ui
                                .small_button("v")
                                .on_hover_text("Lower queue priority")
                                .clicked()
                            {
                                action = Some(RowAction::MoveDown(dl.id));
                            }
                            if ui
                                .small_button("^")
                                .on_hover_text("Raise queue priority")
                                .clicked()
                            {
                                action = Some(RowAction::MoveUp(dl.id));
                            }
                        }
                    });
                });

                ui.add_space(3.0);

                // Middle progress bar (compact 6px rounded bar)
                let frac = dl.progress_fraction();
                let (bar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                let bp = ui.painter_at(bar_rect);
                bp.rect_filled(bar_rect, CornerRadius::same(3), palette.track);
                let fill_color = match dl.status {
                    DownloadStatus::Completed => palette.success,
                    DownloadStatus::Paused => palette.warning,
                    DownloadStatus::Scheduled => Color32::from_rgb(168, 85, 247),
                    DownloadStatus::Failed(_) => palette.danger,
                    _ => palette.accent,
                };
                if frac > 0.0 {
                    let fill = egui::Rect::from_min_size(
                        bar_rect.min,
                        Vec2::new((bar_rect.width() * frac).max(3.0), bar_rect.height()),
                    );
                    bp.rect_filled(fill, CornerRadius::same(3), fill_color);
                }

                ui.add_space(4.0);

                // Bottom metadata strip: status chip, bytes, speed, ETA, connections
                ui.horizontal(|ui| {
                    let (status_label, status_color) = status_badge(&dl.status, palette);
                    Frame::new()
                        .fill(status_color.linear_multiply(0.14))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(status_label)
                                    .size(10.5)
                                    .strong()
                                    .color(status_color),
                            );
                        });

                    if dl.status == DownloadStatus::Scheduled {
                        if let Some(ts) = dl.scheduled_at {
                            let local_str = ts.with_timezone(&Local).format("%H:%M:%S").to_string();
                            let rem = (ts - Utc::now()).num_seconds().max(0) as u64;
                            ui.label(
                                RichText::new(format!("Starts at {local_str} (in {})", format_eta(Some(rem))))
                                    .small()
                                    .color(status_color),
                            );
                        }
                    }

                    ui.label(RichText::new("•").small().color(palette.text_secondary));

                    let size_str = match dl.total_size {
                        Some(total) => format!(
                            "{} / {} ({:.1}%)",
                            format_bytes(dl.downloaded_bytes),
                            format_bytes(total),
                            frac * 100.0
                        ),
                        None => format_bytes(dl.downloaded_bytes),
                    };
                    ui.label(RichText::new(size_str).small().color(palette.text_secondary));

                    if dl.status == DownloadStatus::Downloading {
                        ui.label(RichText::new("•").small().color(palette.text_secondary));
                        ui.label(
                            RichText::new(format_speed(dl.speed_bps))
                                .small()
                                .strong()
                                .color(palette.accent),
                        );

                        ui.label(RichText::new("•").small().color(palette.text_secondary));
                        ui.label(
                            RichText::new(format!("ETA {}", format_eta(dl.eta_seconds)))
                                .small()
                                .color(palette.text_secondary),
                        );

                        if dl.supports_range {
                            ui.label(RichText::new("•").small().color(palette.text_secondary));
                            ui.label(
                                RichText::new(format!(
                                    "{} active / {} segs",
                                    dl.active_workers,
                                    dl.segments.len()
                                ))
                                .small()
                                .color(palette.text_secondary),
                            );
                        }
                    } else if let DownloadStatus::Failed(ref err) = dl.status {
                        ui.label(RichText::new("•").small().color(palette.text_secondary));
                        ui.add(
                            egui::Label::new(RichText::new(err).small().color(palette.danger))
                                .truncate(),
                        );
                    }
                });
            });
        });
    });

    let card_resp = resp.response.interact(Sense::click());
    if action.is_none() && card_resp.clicked() {
        action = Some(RowAction::Select(dl.id));
    }
    if action.is_none() && card_resp.double_clicked() && dl.status == DownloadStatus::Completed {
        action = Some(RowAction::OpenFile(dl.id));
    }

    action
}

pub fn status_badge(status: &DownloadStatus, p: &Palette) -> (&'static str, Color32) {
    match status {
        DownloadStatus::Scheduled => ("Scheduled", Color32::from_rgb(168, 85, 247)),
        DownloadStatus::Queued => ("Queued", p.text_secondary),
        DownloadStatus::Probing => ("Connecting...", p.accent),
        DownloadStatus::Downloading => ("Downloading", p.accent),
        DownloadStatus::Paused => ("Paused", p.warning),
        DownloadStatus::Completed => ("Completed", p.success),
        DownloadStatus::Failed(_) => ("Failed", p.danger),
    }
}
