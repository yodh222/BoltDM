use crate::theme::Palette;
use boltdm_core::AppConfig;
use egui::{Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit, Vec2};
use std::path::PathBuf;

pub struct SettingsDialogState {
    pub open: bool,
    pub draft: AppConfig,
    pub speed_limit_kbps_text: String,
    pub ipc_port_text: String,
}

impl SettingsDialogState {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            open: false,
            draft: config.clone(),
            speed_limit_kbps_text: (config.global_speed_limit_bps / 1024).to_string(),
            ipc_port_text: config.ipc_port.to_string(),
        }
    }

    pub fn open_with(&mut self, config: &AppConfig) {
        self.open = true;
        self.draft = config.clone();
        self.speed_limit_kbps_text = (config.global_speed_limit_bps / 1024).to_string();
        self.ipc_port_text = config.ipc_port.to_string();
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        ipc_listening_port: Option<u16>,
        palette: &Palette,
    ) -> Option<AppConfig> {
        if !self.open {
            return None;
        }

        let mut saved: Option<AppConfig> = None;
        let mut should_close = false;

        egui::Window::new("BoltDM Settings")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(580.0, 0.0))
            .show(ctx, |ui| {
                // Card 1: Display & Readability (extra friendly for older eyes!)
                section_card(ui, "Display & Text Size", palette, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Text size:");
                        for (label, pct) in [
                            ("Normal (100%)", 100u16),
                            ("Large (115%)", 115u16),
                            ("Extra Large (130%)", 130u16),
                        ] {
                            let active = self.draft.ui_scale_percent == pct;
                            let btn = if active {
                                Button::new(RichText::new(label).strong().color(Color32::WHITE))
                                    .fill(palette.accent_bg)
                                    .min_size(Vec2::new(0.0, 32.0))
                            } else {
                                Button::new(label).min_size(Vec2::new(0.0, 32.0))
                            };
                            if ui.add(btn).clicked() {
                                self.draft.ui_scale_percent = pct;
                            }
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.draft.dark_mode, "Use Dark Mode");
                        ui.add_space(16.0);
                        ui.checkbox(
                            &mut self.draft.minimize_to_tray,
                            "Keep in System Tray when closing window",
                        );
                    });
                });

                ui.add_space(10.0);

                // Card 2: Default Save Folder
                section_card(ui, "Where Downloaded Files Are Saved", palette, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 36.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let mut dir_str = self
                                .draft
                                .default_download_dir
                                .to_string_lossy()
                                .to_string();
                            let w = (ui.available_width() - 140.0).max(220.0);
                            if ui
                                .add_sized(
                                    Vec2::new(w, 34.0),
                                    TextEdit::singleline(&mut dir_str)
                                        .margin(Margin::symmetric(10, 7))
                                        .vertical_align(Align::Center),
                                )
                                .changed()
                            {
                                self.draft.default_download_dir = PathBuf::from(dir_str);
                            }
                            if ui
                                .add(Button::new("Choose Folder...").min_size(Vec2::new(130.0, 34.0)))
                                .clicked()
                            {
                                if let Some(picked) = rfd::FileDialog::new()
                                    .set_directory(&self.draft.default_download_dir)
                                    .pick_folder()
                                {
                                    self.draft.default_download_dir = picked;
                                }
                            }
                        },
                    );
                });

                ui.add_space(10.0);

                // Card 3: Speed & Concurrency
                section_card(ui, "Download Speed & Limits", palette, |ui| {
                    if ui
                        .checkbox(
                            &mut self.draft.turbo_mode,
                            "Turbo mode — up to 32 connections for new downloads",
                        )
                        .changed()
                        && self.draft.turbo_mode
                    {
                        self.draft.default_connections = 32;
                        self.speed_limit_kbps_text = "0".to_string();
                    }
                    ui.label(
                        RichText::new(
                            "Uses parallel connections when supported. Actual speed still depends on the server and your network.",
                        )
                        .size(12.0)
                        .color(palette.text_secondary),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Default speed mode:");
                        for (lbl, c) in [("Standard (4)", 4), ("Fast (8)", 8), ("Turbo (16)", 16), ("Turbo+ (32)", 32)] {
                            let active = self.draft.default_connections == c;
                            let btn = if active {
                                Button::new(RichText::new(lbl).strong().color(Color32::WHITE))
                                    .fill(palette.accent_bg)
                                    .min_size(Vec2::new(0.0, 30.0))
                            } else {
                                Button::new(lbl).min_size(Vec2::new(0.0, 30.0))
                            };
                            if ui.add(btn).clicked() {
                                self.draft.default_connections = c;
                                self.draft.turbo_mode = c == 32;
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Simultaneous downloads:");
                        ui.add(
                            egui::Slider::new(&mut self.draft.max_concurrent_downloads, 1..=10)
                                .text("files at once"),
                        );
                    });

                    ui.horizontal(|ui| {
                        ui.label("Speed limit (KB/s, 0 = No Limit):");
                        ui.add_sized(
                            Vec2::new(90.0, 28.0),
                            TextEdit::singleline(&mut self.speed_limit_kbps_text),
                        );
                        for (lbl, val) in [
                            ("No Limit", "0"),
                            ("2 MB/s", "2048"),
                            ("5 MB/s", "5120"),
                            ("10 MB/s", "10240"),
                        ] {
                            if ui.add(Button::new(lbl).min_size(Vec2::new(0.0, 28.0))).clicked() {
                                self.speed_limit_kbps_text = val.to_string();
                            }
                        }
                    });
                });

                ui.add_space(10.0);

                // Card 4: Browser Auto-Capture
                section_card(ui, "Browser Auto-Capture (Chrome / Edge / Brave)", palette, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 30.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.checkbox(
                                &mut self.draft.ipc_enabled,
                                "Catch downloads from browser extension",
                            );
                            ui.label("Port:");
                            ui.add_sized(
                                Vec2::new(72.0, 28.0),
                                TextEdit::singleline(&mut self.ipc_port_text),
                            );
                            match ipc_listening_port {
                                Some(p) => {
                                    ui.label(
                                        RichText::new(format!("Ready (:{p})"))
                                            .strong()
                                            .color(palette.success),
                                    );
                                }
                                None => {
                                    ui.label(
                                        RichText::new("Off")
                                            .color(palette.text_secondary),
                                    );
                                }
                            }
                        },
                    );
                    ui.label(
                        RichText::new(
                            "Tip: Open chrome://extensions -> Load unpacked -> select the 'extensions/chromium' folder.",
                        )
                        .size(12.5)
                        .color(palette.text_secondary),
                    );
                });

                ui.add_space(14.0);

                // Footer buttons
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 38.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui
                            .add(Button::new("Cancel").min_size(Vec2::new(92.0, 36.0)))
                            .clicked()
                        {
                            should_close = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let save_btn = Button::new(
                                RichText::new("Save Settings")
                                    .size(14.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent_bg)
                            .min_size(Vec2::new(132.0, 36.0));
                            if ui.add(save_btn).clicked() {
                                let kbps = self
                                    .speed_limit_kbps_text
                                    .trim()
                                    .parse::<u64>()
                                    .unwrap_or(0);
                                self.draft.global_speed_limit_bps = kbps.saturating_mul(1024);
                                let port = self
                                    .ipc_port_text
                                    .trim()
                                    .parse::<u16>()
                                    .unwrap_or(16888);
                                self.draft.ipc_port = port;
                                self.draft.sanitize();
                                saved = Some(self.draft.clone());
                                should_close = true;
                            }
                        });
                    },
                );
            });

        if should_close {
            self.open = false;
        }
        saved
    }
}

fn section_card(
    ui: &mut egui::Ui,
    title: &str,
    palette: &Palette,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(palette.bg_sidebar)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(14.5)
                    .color(palette.text_primary),
            );
            ui.add_space(6.0);
            add_contents(ui);
        });
}
