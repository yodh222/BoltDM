use crate::theme::{format_bytes, Palette};
use boltdm_core::{AddDownloadRequest, AppConfig, DownloadManager, ProbeResult};
use egui::{Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit, Vec2};
use std::path::PathBuf;
use std::sync::mpsc;

pub struct AddDialogState {
    pub open: bool,
    pub url: String,
    pub filename: String,
    pub save_dir: PathBuf,
    pub connections: u8,
    pub probing: bool,
    pub probe_result: Option<ProbeResult>,
    pub probe_error: Option<String>,
    probe_rx: Option<mpsc::Receiver<Result<ProbeResult, String>>>,
}

impl AddDialogState {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            open: false,
            url: String::new(),
            filename: String::new(),
            save_dir: config.default_download_dir.clone(),
            connections: config.default_connections,
            probing: false,
            probe_result: None,
            probe_error: None,
            probe_rx: None,
        }
    }

    pub fn open_with_url(
        &mut self,
        initial_url: Option<String>,
        config: &AppConfig,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        ctx: &egui::Context,
    ) {
        self.open = true;
        self.save_dir = config.default_download_dir.clone();
        self.connections = config.default_connections;
        self.filename.clear();
        self.probe_result = None;
        self.probe_error = None;
        self.probing = false;
        self.probe_rx = None;

        let candidate = initial_url.or_else(try_read_clipboard_url);
        if let Some(u) = candidate {
            self.url = u;
            self.trigger_probe(manager, rt, ctx);
        } else {
            self.url.clear();
        }
    }

    pub fn trigger_probe(
        &mut self,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        ctx: &egui::Context,
    ) {
        let trimmed = self.url.trim().to_string();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            self.probe_error = Some("Enter a valid http:// or https:// URL".to_string());
            self.probe_result = None;
            return;
        }

        self.probing = true;
        self.probe_error = None;
        self.probe_result = None;

        let (tx, rx) = mpsc::channel();
        self.probe_rx = Some(rx);

        let mgr = manager.clone();
        let ctx_clone = ctx.clone();
        rt.spawn(async move {
            let res = mgr.probe(&trimmed).await.map_err(|e| e.to_string());
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub fn poll_probe(&mut self) {
        if let Some(ref rx) = self.probe_rx {
            if let Ok(res) = rx.try_recv() {
                self.probing = false;
                self.probe_rx = None;
                match res {
                    Ok(p) => {
                        if self.filename.trim().is_empty() {
                            self.filename = p.filename.clone();
                        }
                        self.probe_result = Some(p);
                        self.probe_error = None;
                    }
                    Err(e) => {
                        self.probe_error = Some(e);
                        self.probe_result = None;
                    }
                }
            }
        }
    }

    /// Render the modal dialog. Returns `Some(AddDownloadRequest)` if the user submitted.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        palette: &Palette,
    ) -> Option<AddDownloadRequest> {
        if !self.open {
            return None;
        }
        self.poll_probe();

        let mut submitted: Option<AddDownloadRequest> = None;
        let mut should_close = false;

        egui::Window::new("Add New Download")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(540.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Download URL")
                        .strong()
                        .color(palette.text_primary),
                );
                ui.horizontal(|ui| {
                    let url_edit = ui.add_sized(
                        Vec2::new(385.0, 28.0),
                        TextEdit::singleline(&mut self.url)
                            .hint_text("https://example.com/file.zip"),
                    );
                    if url_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.trigger_probe(manager, rt, ctx);
                    }

                    if ui.button("Paste").clicked() {
                        if let Some(clip) = try_read_clipboard_text() {
                            self.url = clip.trim().to_string();
                            self.trigger_probe(manager, rt, ctx);
                        }
                    }

                    let probe_btn = ui.add_enabled(!self.probing, Button::new("Probe"));
                    if probe_btn.clicked() {
                        self.trigger_probe(manager, rt, ctx);
                    }
                });

                ui.add_space(6.0);

                // Probe status banner
                if self.probing {
                    Frame::new()
                        .fill(palette.bg_input)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    RichText::new("Probing remote server metadata...")
                                        .color(palette.text_secondary),
                                );
                            });
                        });
                } else if let Some(ref p) = self.probe_result {
                    Frame::new()
                        .fill(palette.bg_input)
                        .stroke(Stroke::new(1.0_f32, palette.success.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let size_txt = p
                                    .total_size
                                    .map(format_bytes)
                                    .unwrap_or_else(|| "Unknown size".to_string());
                                ui.label(
                                    RichText::new(format!("Size: {size_txt}"))
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                ui.label(RichText::new("•").color(palette.text_secondary));
                                if p.supports_range {
                                    ui.label(
                                        RichText::new("Multi-Segment Resume Supported")
                                            .strong()
                                            .color(palette.success),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Single-Stream Only (No Range)")
                                            .color(palette.warning),
                                    );
                                }
                            });
                        });
                } else if let Some(ref err) = self.probe_error {
                    Frame::new()
                        .fill(palette.bg_input)
                        .stroke(Stroke::new(1.0_f32, palette.danger.linear_multiply(0.6)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Probe note: {err}"))
                                    .small()
                                    .color(palette.danger),
                            );
                        });
                }

                ui.add_space(8.0);

                // Filename
                ui.label(RichText::new("File Name (optional)").strong());
                ui.add_sized(
                    Vec2::new(ui.available_width(), 28.0),
                    TextEdit::singleline(&mut self.filename)
                        .hint_text("Auto-detected from server"),
                );

                ui.add_space(8.0);

                // Save folder
                ui.label(RichText::new("Save To").strong());
                ui.horizontal(|ui| {
                    let mut dir_str = self.save_dir.to_string_lossy().to_string();
                    let resp = ui.add_sized(
                        Vec2::new(435.0, 28.0),
                        TextEdit::singleline(&mut dir_str),
                    );
                    if resp.changed() {
                        self.save_dir = PathBuf::from(dir_str);
                    }
                    if ui.button("Browse...").clicked() {
                        if let Some(picked) = rfd::FileDialog::new()
                            .set_directory(&self.save_dir)
                            .pick_folder()
                        {
                            self.save_dir = picked;
                        }
                    }
                });

                ui.add_space(8.0);

                // Connections slider
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Parallel Connections:").strong());
                    ui.add(egui::Slider::new(&mut self.connections, 1..=32).text("segments"));
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                // Footer buttons
                let valid_url = self.url.trim().starts_with("http://")
                    || self.url.trim().starts_with("https://");

                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        should_close = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let start_btn = Button::new(
                            RichText::new("Start Download").strong().color(Color32::WHITE),
                        )
                        .fill(palette.accent)
                        .min_size(Vec2::new(124.0, 30.0));

                        if ui.add_enabled(valid_url, start_btn).clicked() {
                            submitted = Some(self.build_request(true));
                            should_close = true;
                        }

                        if ui
                            .add_enabled(
                                valid_url,
                                Button::new("Add Paused").min_size(Vec2::new(0.0, 30.0)),
                            )
                            .clicked()
                        {
                            submitted = Some(self.build_request(false));
                            should_close = true;
                        }
                    });
                });
            });

        if should_close {
            self.open = false;
        }
        submitted
    }

    fn build_request(&self, start_immediately: bool) -> AddDownloadRequest {
        let filename = if self.filename.trim().is_empty() {
            None
        } else {
            Some(self.filename.trim().to_string())
        };
        AddDownloadRequest {
            url: self.url.trim().to_string(),
            save_dir: Some(self.save_dir.clone()),
            filename,
            connections: Some(self.connections),
            start_immediately,
            probe: self.probe_result.clone(),
        }
    }
}

fn try_read_clipboard_text() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    cb.get_text().ok()
}

fn try_read_clipboard_url() -> Option<String> {
    let txt = try_read_clipboard_text()?;
    let trimmed = txt.trim();
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains('\n')
        && trimmed.len() < 2048
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}
