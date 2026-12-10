use crate::theme::Palette;
use boltdm_core::AppConfig;
use egui::{Align, Button, Color32, Layout, RichText, TextEdit, Vec2};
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

    /// Show modal settings window. Returns `Some(AppConfig)` when user clicks Save.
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
            .fixed_size(Vec2::new(500.0, 0.0))
            .show(ctx, |ui| {
                // Default Download Folder
                ui.label(RichText::new("Default Download Directory").strong());
                ui.horizontal(|ui| {
                    let mut dir_str = self
                        .draft
                        .default_download_dir
                        .to_string_lossy()
                        .to_string();
                    if ui
                        .add_sized(Vec2::new(395.0, 28.0), TextEdit::singleline(&mut dir_str))
                        .changed()
                    {
                        self.draft.default_download_dir = PathBuf::from(dir_str);
                    }
                    if ui.button("Browse...").clicked() {
                        if let Some(picked) = rfd::FileDialog::new()
                            .set_directory(&self.draft.default_download_dir)
                            .pick_folder()
                        {
                            self.draft.default_download_dir = picked;
                        }
                    }
                });

                ui.add_space(10.0);

                // Performance tuning
                ui.label(RichText::new("Engine Concurrency").strong());
                ui.horizontal(|ui| {
                    ui.label("Default connections per download:");
                    ui.add(
                        egui::Slider::new(&mut self.draft.default_connections, 1..=32)
                            .text("segments"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Max simultaneous downloads:");
                    ui.add(
                        egui::Slider::new(&mut self.draft.max_concurrent_downloads, 1..=10)
                            .text("active"),
                    );
                });

                ui.add_space(10.0);

                // Global Speed Limiter
                ui.label(RichText::new("Global Speed Limit (KB/s, 0 = Unlimited)").strong());
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(130.0, 28.0),
                        TextEdit::singleline(&mut self.speed_limit_kbps_text),
                    );
                    for (lbl, val) in [
                        ("Unlimited", "0"),
                        ("2 MB/s", "2048"),
                        ("5 MB/s", "5120"),
                        ("10 MB/s", "10240"),
                        ("25 MB/s", "25600"),
                    ] {
                        if ui.small_button(lbl).clicked() {
                            self.speed_limit_kbps_text = val.to_string();
                        }
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                // Browser Extension Local IPC
                ui.label(RichText::new("Browser Extension Integration (Chrome / Edge / Brave)").strong());
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.draft.ipc_enabled, "Enable Local IPC Server");
                    ui.label("Port:");
                    ui.add_sized(
                        Vec2::new(72.0, 24.0),
                        TextEdit::singleline(&mut self.ipc_port_text),
                    );
                    match ipc_listening_port {
                        Some(p) => {
                            ui.label(
                                RichText::new(format!("Listening 127.0.0.1:{p}"))
                                    .small()
                                    .color(palette.success),
                            );
                        }
                        None => {
                            ui.label(
                                RichText::new("Stopped")
                                    .small()
                                    .color(palette.text_secondary),
                            );
                        }
                    }
                });
                ui.label(
                    RichText::new(
                        "Load extensions/chromium via chrome://extensions -> Load unpacked.",
                    )
                    .small()
                    .color(palette.text_secondary),
                );

                ui.add_space(10.0);

                // Window & Appearance
                ui.label(RichText::new("Window & Appearance").strong());
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut self.draft.minimize_to_tray,
                        "Minimize to System Tray on Close (Ctrl+Q to quit)",
                    );
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.draft.dark_mode, "Dark Mode");
                });

                ui.add_space(14.0);
                ui.separator();
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        should_close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let save_btn = Button::new(
                            RichText::new("Save Changes").strong().color(Color32::WHITE),
                        )
                        .fill(palette.accent)
                        .min_size(Vec2::new(112.0, 30.0));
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
                });
            });

        if should_close {
            self.open = false;
        }
        saved
    }
}
