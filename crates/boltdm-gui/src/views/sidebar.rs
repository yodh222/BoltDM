use crate::theme::{format_speed, Palette};
use boltdm_core::{DownloadStatus, ManagerSnapshot};
use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2};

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
            Self::All => "All Downloads",
            Self::Active => "Downloading",
            Self::Scheduled => "Scheduled",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Failed => "Failed",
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

        // Brand header
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new("BOLTDM")
                    .strong()
                    .size(18.0)
                    .color(palette.accent),
            );
            ui.label(
                RichText::new("v0.2")
                    .small()
                    .color(palette.text_secondary),
            );
        });
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Native Rust Engine")
                    .small()
                    .color(palette.text_secondary),
            );
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // Filter navigation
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
                palette.accent.linear_multiply(0.16)
            } else {
                Color32::TRANSPARENT
            };
            let stroke = if is_sel {
                Stroke::new(1.0_f32, palette.accent.linear_multiply(0.5))
            } else {
                Stroke::NONE
            };

            let resp = Frame::new()
                .fill(bg)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let text_color = if is_sel {
                            palette.accent
                        } else {
                            palette.text_primary
                        };
                        ui.label(RichText::new(cat.label()).size(13.0).color(text_color));

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            Frame::new()
                                .fill(palette.bg_card)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(7, 1))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(count.to_string())
                                            .small()
                                            .color(palette.text_secondary),
                                    );
                                });
                        });
                    });
                });

            if resp.response.interact(egui::Sense::click()).clicked() {
                *selected = cat;
            }
            ui.add_space(2.0);
        }

        // Anchor bottom telemetry card using bottom_up, then switch inner layout back to top_down!
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            ui.add_space(4.0);
            Frame::new()
                .fill(palette.bg_card)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("GLOBAL SPEED")
                                .small()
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
                                .size(19.0)
                                .color(speed_color),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Active: {}", snap.active_count))
                                    .small()
                                    .color(palette.text_secondary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let cap = if snap.config.global_speed_limit_bps == 0 {
                                    "Unlimited".to_string()
                                } else {
                                    format!(
                                        "Cap {}",
                                        format_speed(snap.config.global_speed_limit_bps)
                                    )
                                };
                                ui.label(RichText::new(cap).small().color(palette.text_secondary));
                            });
                        });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // Browser Extension IPC indicator
                        ui.horizontal(|ui| {
                            let (dot_color, label) = match snap.ipc_listening_port {
                                Some(port) => (palette.success, format!("Browser IPC :{port}")),
                                None => (palette.text_secondary, "Browser IPC Off".to_string()),
                            };
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.5, dot_color);
                            ui.label(RichText::new(label).small().color(palette.text_secondary));
                        });
                    });
                });
            ui.allocate_space(Vec2::new(1.0, 6.0));
        });
    });
}
