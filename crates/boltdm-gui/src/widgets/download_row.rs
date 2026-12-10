use crate::theme::{file_type_badge, format_bytes, format_eta, format_speed, Palette};
use boltdm_core::{DownloadId, DownloadSnapshot, DownloadStatus};
use chrono::{Local, Utc};
use egui::{
    Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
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
    show_priority_controls: bool,
    palette: &Palette,
) -> Option<RowAction> {
    let mut action: Option<RowAction> = None;

    let bg = if selected {
        palette.bg_card_selected
    } else {
        palette.bg_card
    };
    let border = if selected { Stroke::new(1.0_f32, palette.border_strong) } else { Stroke::new(1.0_f32, palette.border) };

    let frame = Frame::new()
        .fill(bg)
        .stroke(border)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 12));

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let frac = dl.progress_fraction();

        // Identity and progress are grouped in one calm, scannable line.
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                let (badge_txt, badge_color) = file_type_badge(&dl.filename);
                let (badge_rect, badge_resp) =
                    ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
                let painter = ui.painter_at(badge_rect);
                painter.rect_filled(
                    badge_rect,
                    CornerRadius::same(5),
                    badge_color.linear_multiply(0.18),
                );
                painter.rect_stroke(
                    badge_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0_f32, badge_color.linear_multiply(0.45)),
                    StrokeKind::Inside,
                );
                painter.text(
                    badge_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    badge_txt,
                    egui::FontId::proportional(11.0),
                    badge_color,
                );
                if badge_resp.clicked() {
                    action = Some(RowAction::Select(dl.id));
                }

                ui.add_space(4.0);

                // Filename (clickable to select / double-click to open completed file)
                let right_reserve = 96.0;
                let max_name_w = (ui.available_width() - right_reserve).max(120.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(max_name_w, 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let name_text = RichText::new(&dl.filename)
                            .strong()
                            .size(16.0)
                            .color(palette.text_primary);
                        let name_resp = ui
                            .add(egui::Label::new(name_text).truncate().sense(Sense::click()))
                            .on_hover_text(format!(
                                "Click to inspect details\nSaved to: {}\nLink: {}",
                                dl.dest_path.display(),
                                dl.final_url
                            ));
                        if name_resp.clicked() {
                            action = Some(RowAction::Select(dl.id));
                        }
                        if name_resp.double_clicked() && dl.status == DownloadStatus::Completed {
                            action = Some(RowAction::OpenFile(dl.id));
                        }

                        if dl.source.as_deref() == Some("browser") {
                            Frame::new()
                                .fill(palette.accent_bg.linear_multiply(0.3))
                                .stroke(Stroke::new(1.0_f32, palette.accent))
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("From Browser")
                                            .size(11.5)
                                            .strong()
                                            .color(palette.accent),
                                    );
                                });
                        }
                    },
                );

                // Right-aligned clear progress percentage
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (pct_text, pct_color) = match dl.status {
                        DownloadStatus::Completed => ("100%".to_string(), palette.success),
                        DownloadStatus::Failed(_) => ("Error".to_string(), palette.danger),
                        _ if dl.total_size.is_some() => (
                            format!("{:.1}%", frac * 100.0),
                            if dl.status == DownloadStatus::Downloading {
                                palette.accent
                            } else {
                                palette.text_primary
                            },
                        ),
                        _ => ("--".to_string(), palette.text_secondary),
                    };
                    ui.label(
                        RichText::new(pct_text)
                            .strong()
                            .size(16.0)
                            .color(pct_color),
                    );
                });
            },
        );

        ui.add_space(10.0);

        // Progress is present, but never louder than the filename.
        let (bar_rect, bar_resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 7.0), Sense::click());
        let bp = ui.painter_at(bar_rect);
        bp.rect_filled(bar_rect, CornerRadius::same(5), palette.track);
        let fill_color = match dl.status {
            DownloadStatus::Completed => palette.success,
            DownloadStatus::Paused => palette.warning,
            DownloadStatus::Scheduled => palette.schedule,
            DownloadStatus::Failed(_) => palette.danger,
            _ => palette.accent,
        };
        if frac > 0.0 {
            let fill = egui::Rect::from_min_size(
                bar_rect.min,
                Vec2::new((bar_rect.width() * frac).max(6.0), bar_rect.height()),
            );
            bp.rect_filled(fill, CornerRadius::same(5), fill_color);
        }
        if bar_resp.clicked() {
            action = Some(RowAction::Select(dl.id));
        }

        ui.add_space(10.0);

        // Essential context at left, compact actions at right.
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 34.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                // Status pill (high contrast, vertically centered)
                let (status_label, status_color) = status_badge(&dl.status, palette);
                Frame::new()
                    .fill(status_color.linear_multiply(0.18))
                    .stroke(Stroke::new(1.0_f32, status_color.linear_multiply(0.55)))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(status_label)
                                .size(12.5)
                                .strong()
                                .color(status_color),
                        );
                    });

                // Clear human-readable metrics
                if dl.status == DownloadStatus::Scheduled {
                    if let Some(ts) = dl.scheduled_at {
                        let local_str = ts.with_timezone(&Local).format("%H:%M").to_string();
                        let rem = (ts - Utc::now()).num_seconds().max(0) as u64;
                        ui.label(
                            RichText::new(format!(
                                "Starts at {local_str} ({})",
                                format_eta(Some(rem))
                            ))
                        .size(13.0)
                            .color(palette.text_primary),
                        );
                    }
                } else {
                    let size_str = match dl.total_size {
                        Some(total) => format!(
                            "{} of {}",
                            format_bytes(dl.downloaded_bytes),
                            format_bytes(total)
                        ),
                        None => format_bytes(dl.downloaded_bytes),
                    };
                    ui.label(
                        RichText::new(size_str)
                            .size(13.5)
                            .color(palette.text_secondary),
                    );

                    if dl.status == DownloadStatus::Downloading {
                        ui.label(RichText::new("|").size(13.5).color(palette.border_strong));
                        ui.label(
                            RichText::new(format_speed(dl.speed_bps))
                                .size(13.0)
                                .strong()
                                .color(palette.accent),
                        );
                        ui.label(RichText::new("|").size(13.5).color(palette.border_strong));
                        ui.label(
                            RichText::new(format_eta(dl.eta_seconds))
                                .size(13.0)
                                .color(palette.text_secondary),
                        );
                    } else if let DownloadStatus::Failed(ref err) = dl.status {
                        ui.label(RichText::new("|").size(13.5).color(palette.border_strong));
                        ui.add(
                            egui::Label::new(
                                RichText::new(err).size(13.0).color(palette.danger),
                            )
                            .truncate(),
                        );
                    }
                }

                // Right side: Large, unmistakable, 100% clickable action buttons (NO outer click overlay!)
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let remove_btn = Button::new(
                        RichText::new("Remove")
                            .size(13.0)
                            .color(palette.danger),
                    )
                    .min_size(Vec2::new(72.0, 32.0));
                    if ui
                        .add(remove_btn)
                        .on_hover_text("Remove this download from the list")
                        .clicked()
                    {
                        action = Some(RowAction::RequestDelete(dl.id));
                    }

                    let folder_btn = Button::new(RichText::new("Folder").size(13.0))
                        .min_size(Vec2::new(64.0, 30.0));
                    if ui
                        .add(folder_btn)
                        .on_hover_text("Open the folder where this file is saved")
                        .clicked()
                    {
                        action = Some(RowAction::OpenFolder(dl.id));
                    }

                    let details_lbl = if selected { "Less" } else { "Details" };
                    let details_btn = Button::new(RichText::new(details_lbl).size(13.0))
                        .min_size(Vec2::new(64.0, 30.0));
                    if ui
                        .add(details_btn)
                        .on_hover_text("Show or hide download speed graph and file details")
                        .clicked()
                    {
                        action = Some(RowAction::Select(dl.id));
                    }

                    // Primary semantic action button
                    match dl.status {
                        DownloadStatus::Downloading
                        | DownloadStatus::Probing
                        | DownloadStatus::Queued => {
                            let btn = Button::new(
                                RichText::new("Pause")
                                    .size(13.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.warning_bg)
                            .min_size(Vec2::new(72.0, 30.0));
                            if ui
                                .add(btn)
                                .on_hover_text("Pause this download (you can resume anytime)")
                                .clicked()
                            {
                                action = Some(RowAction::Pause(dl.id));
                            }
                        }
                        DownloadStatus::Scheduled => {
                            let btn = Button::new(
                                RichText::new("Start Now")
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent_bg)
                            .min_size(Vec2::new(90.0, 32.0));
                            if ui.add(btn).clicked() {
                                action = Some(RowAction::Resume(dl.id));
                            }
                        }
                        DownloadStatus::Paused => {
                            let btn = Button::new(
                                RichText::new("Resume")
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent_bg)
                            .min_size(Vec2::new(82.0, 32.0));
                            if ui
                                .add(btn)
                                .on_hover_text("Continue downloading from where it stopped")
                                .clicked()
                            {
                                action = Some(RowAction::Resume(dl.id));
                            }
                        }
                        DownloadStatus::Failed(_) => {
                            let btn = Button::new(
                                RichText::new("Try Again")
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent_bg)
                            .min_size(Vec2::new(88.0, 32.0));
                            if ui.add(btn).clicked() {
                                action = Some(RowAction::Resume(dl.id));
                            }
                        }
                        DownloadStatus::Completed => {
                            let btn = Button::new(
                                RichText::new("Open File")
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.success_bg)
                            .min_size(Vec2::new(88.0, 32.0));
                            if ui.add(btn).clicked() {
                                action = Some(RowAction::OpenFile(dl.id));
                            }
                        }
                    }

                    // Priority buttons only when multiple non-completed downloads exist
                    if show_priority_controls && dl.status != DownloadStatus::Completed {
                        if ui
                            .add(Button::new("Down").min_size(Vec2::new(50.0, 32.0)))
                            .on_hover_text("Move lower in download queue")
                            .clicked()
                        {
                            action = Some(RowAction::MoveDown(dl.id));
                        }
                        if ui
                            .add(Button::new("Up").min_size(Vec2::new(40.0, 32.0)))
                            .on_hover_text("Move higher in download queue")
                            .clicked()
                        {
                            action = Some(RowAction::MoveUp(dl.id));
                        }
                    }
                });
            },
        );
    });

    action
}

pub fn status_badge(status: &DownloadStatus, p: &Palette) -> (&'static str, Color32) {
    match status {
        DownloadStatus::Scheduled => ("Scheduled", p.schedule),
        DownloadStatus::Queued => ("Waiting", p.text_secondary),
        DownloadStatus::Probing => ("Preparing...", p.accent),
        DownloadStatus::Downloading => ("Downloading", p.accent),
        DownloadStatus::Paused => ("Paused", p.warning),
        DownloadStatus::Completed => ("Completed", p.success),
        DownloadStatus::Failed(_) => ("Failed", p.danger),
    }
}
