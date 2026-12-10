use crate::theme::{format_speed, Palette};
use boltdm_core::{DownloadStatus, ManagerSnapshot};
use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterCategory {
    All,
    Active,
    Scheduled,
    Completed,
    Paused,
    Failed,
}

impl FilterCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Files",
            Self::Active => "Downloading",
            Self::Scheduled => "Scheduled",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Failed => "Needs Attention",
        }
    }

    pub fn matches(self, status: &DownloadStatus) -> bool {
        match self {
            Self::All => true,
            Self::Active => matches!(
                status,
                DownloadStatus::Queued | DownloadStatus::Probing | DownloadStatus::Downloading
            ),
            Self::Scheduled => matches!(status, DownloadStatus::Scheduled),
            Self::Completed => matches!(status, DownloadStatus::Completed),
            Self::Paused => matches!(status, DownloadStatus::Paused),
            Self::Failed => matches!(status, DownloadStatus::Failed(_)),
        }
    }
}

pub fn show_sidebar(
    ui: &mut Ui,
    snap: &ManagerSnapshot,
    selected: &mut FilterCategory,
    palette: &Palette,
) {
    ui.vertical(|ui| {
        ui.add_space(4.0);

        // Quiet brand header; it identifies the app without competing with content.
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("BoltDM")
                        .strong()
                        .size(20.0)
                        .color(palette.accent),
                );
                Frame::new()
                    .fill(palette.bg_button)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("v0.2")
                                .size(11.5)
                                .color(palette.text_secondary),
                        );
                    });
            },
        );
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Fast File Downloader")
                    .size(13.0)
                    .color(palette.text_secondary),
            );
        });

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(10.0);

        // Filter navigation with exact vertical centering on every row
        let categories = [
            FilterCategory::All,
            FilterCategory::Active,
            FilterCategory::Scheduled,
            FilterCategory::Completed,
            FilterCategory::Paused,
            FilterCategory::Failed,
        ];

        for cat in categories {
            let count = snap
                .downloads
                .iter()
                .filter(|d| cat.matches(&d.status))
                .count();
            let is_sel = *selected == cat;

            let bg = if is_sel {
                palette.accent_bg.linear_multiply(0.32)
            } else {
                Color32::TRANSPARENT
            };

            let resp = Frame::new()
                .fill(bg)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(11, 5))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let text_color = if is_sel {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            };
                            let lbl = RichText::new(cat.label()).size(14.5).color(text_color);
                            ui.label(if is_sel { lbl.strong() } else { lbl });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let pill_bg = if is_sel {
                                    palette.accent_bg
                                } else {
                                    palette.bg_button
                                };
                                let pill_fg = if is_sel {
                                    Color32::WHITE
                                } else {
                                    palette.text_secondary
                                };
                                Frame::new()
                                    .fill(pill_bg)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(count.to_string())
                                                .size(12.5)
                                                .strong()
                                                .color(pill_fg),
                                        );
                                    });
                            });
                        },
                    );
                });

            let click_resp = resp
                .response
                .interact(Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if click_resp.clicked() {
                *selected = cat;
            }
            ui.add_space(3.0);
        }

        // Bottom telemetry card (compact, snugly anchored to bottom with zero wasted space inside)
        let card_h = 124.0;
        let spare = (ui.available_height() - card_h - 6.0).max(8.0);
        ui.add_space(spare);

        Frame::new()
            .fill(palette.bg_card)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("DOWNLOAD SPEED")
                        .size(12.0)
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add_space(2.0);
                let speed_color = if snap.global_speed_bps > 0 {
                    palette.accent
                } else {
                    palette.text_primary
                };
                ui.label(
                    RichText::new(format_speed(snap.global_speed_bps))
                        .strong()
                        .size(22.0)
                        .color(speed_color),
                );
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new(format!("Active: {}", snap.active_count))
                                .size(13.0)
                                .color(palette.text_secondary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let cap = if snap.config.global_speed_limit_bps == 0 {
                                "Max Speed".to_string()
                            } else {
                                format!(
                                    "Cap {}",
                                    format_speed(snap.config.global_speed_limit_bps)
                                )
                            };
                            ui.label(
                                RichText::new(cap)
                                    .size(12.5)
                                    .color(palette.text_secondary),
                            );
                        });
                    },
                );

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // Browser Sync status indicator
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let (dot_color, label, tip) = match snap.ipc_listening_port {
                            Some(port) => (
                                palette.success,
                                "Browser Sync: Ready".to_string(),
                                format!("Chrome/Edge extension connected on localhost:{port}"),
                            ),
                            None => (
                                palette.warning,
                                "Browser Sync: Off".to_string(),
                                "Enable Browser Extension Integration in Settings".to_string(),
                            ),
                        };
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(dot_rect.center(), 4.5, dot_color);
                        ui.label(
                            RichText::new(label)
                                .size(13.0)
                                .color(palette.text_secondary),
                        )
                        .on_hover_text(tip);
                    },
                );
            });
    });
}
