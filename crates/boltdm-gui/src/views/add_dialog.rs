use crate::theme::{format_bytes, Palette};
use boltdm_core::{AddDownloadRequest, AppConfig, DownloadManager, ProbeResult};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use egui::{
    Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit, Vec2,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddMode {
    Single,
    Batch,
}

pub enum AddDialogSubmit {
    Single(Box<AddDownloadRequest>),
    Batch {
        urls: Vec<String>,
        save_dir: PathBuf,
        connections: u8,
        start_immediately: bool,
        scheduled_at: Option<DateTime<Utc>>,
        custom_headers: HashMap<String, String>,
    },
}

pub struct AddDialogState {
    pub open: bool,
    mode: AddMode,
    pub url: String,
    last_probed_url: String,
    pub batch_urls_text: String,
    pub filename: String,
    pub save_dir: PathBuf,
    pub connections: u8,
    pub schedule_enabled: bool,
    pub schedule_delay_mins: u32,
    pub referer: String,
    pub cookie: String,
    pub probing: bool,
    pub probe_result: Option<ProbeResult>,
    pub probe_error: Option<String>,
    probe_rx: Option<mpsc::Receiver<Result<ProbeResult, String>>>,
}

impl AddDialogState {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            open: false,
            mode: AddMode::Single,
            url: String::new(),
            last_probed_url: String::new(),
            batch_urls_text: String::new(),
            filename: String::new(),
            save_dir: config.default_download_dir.clone(),
            connections: config.default_connections,
            schedule_enabled: false,
            schedule_delay_mins: 15,
            referer: String::new(),
            cookie: String::new(),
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
        self.mode = AddMode::Single;
        self.save_dir = config.default_download_dir.clone();
        self.connections = config.default_connections;
        self.filename.clear();
        self.batch_urls_text.clear();
        self.schedule_enabled = false;
        self.schedule_delay_mins = 15;
        self.referer.clear();
        self.cookie.clear();
        self.probe_result = None;
        self.probe_error = None;
        self.probing = false;
        self.probe_rx = None;
        self.last_probed_url.clear();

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

        self.last_probed_url = trimmed.clone();
        self.probing = true;
        self.probe_error = None;
        self.probe_result = None;

        let headers = self.collect_headers();
        let (tx, rx) = mpsc::channel();
        self.probe_rx = Some(rx);

        let mgr = manager.clone();
        let ctx_clone = ctx.clone();
        rt.spawn(async move {
            let res = mgr
                .probe_with_headers(&trimmed, &headers)
                .await
                .map_err(|e| e.to_string());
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

    /// Render the modal dialog. Returns `Some(AddDialogSubmit)` if the user submitted.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        palette: &Palette,
    ) -> Option<AddDialogSubmit> {
        if !self.open {
            return None;
        }
        self.poll_probe();

        let mut submitted: Option<AddDialogSubmit> = None;
        let mut should_close = false;

        egui::Window::new("Add New Download")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(560.0, 0.0))
            .show(ctx, |ui| {
                // Mode tabs: Single URL vs Batch URLs
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.mode, AddMode::Single, "Single URL");
                    ui.selectable_value(&mut self.mode, AddMode::Batch, "Batch URLs (Multi-line)");
                });
                ui.separator();
                ui.add_space(4.0);

                match self.mode {
                    AddMode::Single => {
                        ui.label(
                            RichText::new("Download URL")
                                .strong()
                                .color(palette.text_primary),
                        );
                        ui.horizontal(|ui| {
                            let url_edit = ui.add_sized(
                                Vec2::new(405.0, 28.0),
                                TextEdit::singleline(&mut self.url)
                                    .hint_text("https://example.com/file.zip"),
                            );
                            // Auto-probe when a valid HTTP(S) URL is pasted via Ctrl+V!
                            if url_edit.changed() {
                                let t = self.url.trim();
                                if (t.starts_with("http://") || t.starts_with("https://"))
                                    && t.len() > 12
                                    && t != self.last_probed_url
                                    && !self.probing
                                {
                                    self.filename.clear();
                                    self.trigger_probe(manager, rt, ctx);
                                }
                            }
                            if url_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                self.trigger_probe(manager, rt, ctx);
                            }

                            if ui.button("Paste").clicked() {
                                if let Some(clip) = try_read_clipboard_text() {
                                    self.url = clip.trim().to_string();
                                    self.filename.clear();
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

                        ui.label(RichText::new("File Name (optional)").strong());
                        ui.add_sized(
                            Vec2::new(ui.available_width(), 28.0),
                            TextEdit::singleline(&mut self.filename)
                                .hint_text("Auto-detected from server"),
                        );
                    }
                    AddMode::Batch => {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Download URLs (one HTTP/HTTPS URL per line)")
                                    .strong(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Paste Clipboard").clicked() {
                                    if let Some(clip) = try_read_clipboard_text() {
                                        self.batch_urls_text = clip;
                                    }
                                }
                            });
                        });
                        ui.add_sized(
                            Vec2::new(ui.available_width(), 104.0),
                            TextEdit::multiline(&mut self.batch_urls_text)
                                .hint_text("https://example.com/file1.zip\nhttps://example.com/file2.iso"),
                        );
                        let valid_count = parse_batch_urls(&self.batch_urls_text).len();
                        ui.label(
                            RichText::new(format!("{valid_count} valid URL(s) detected"))
                                .small()
                                .color(palette.text_secondary),
                        );
                    }
                }

                ui.add_space(8.0);

                // Save folder
                ui.label(RichText::new("Save To").strong());
                ui.horizontal(|ui| {
                    let mut dir_str = self.save_dir.to_string_lossy().to_string();
                    let resp = ui.add_sized(
                        Vec2::new(455.0, 28.0),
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

                ui.add_space(6.0);

                // Schedule controls
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.schedule_enabled, "Schedule start later");
                    if self.schedule_enabled {
                        ui.add(
                            egui::DragValue::new(&mut self.schedule_delay_mins)
                                .range(1..=1440)
                                .suffix(" min"),
                        );
                        for (lbl, mins) in [("5m", 5), ("15m", 15), ("30m", 30), ("1h", 60), ("2h", 120)] {
                            if ui.small_button(lbl).clicked() {
                                self.schedule_delay_mins = mins;
                            }
                        }
                    }
                });

                ui.add_space(4.0);

                // Collapsible custom HTTP headers (for protected / authenticated links)
                egui::CollapsingHeader::new("Advanced Headers (Referer / Cookie)")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Referer:");
                            ui.add_sized(
                                Vec2::new(ui.available_width(), 24.0),
                                TextEdit::singleline(&mut self.referer)
                                    .hint_text("https://origin-site.com/page"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Cookie: ");
                            ui.add_sized(
                                Vec2::new(ui.available_width(), 24.0),
                                TextEdit::singleline(&mut self.cookie)
                                    .hint_text("session=...; token=..."),
                            );
                        });
                    });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                // Footer buttons
                let can_submit = match self.mode {
                    AddMode::Single => {
                        self.url.trim().starts_with("http://")
                            || self.url.trim().starts_with("https://")
                    }
                    AddMode::Batch => !parse_batch_urls(&self.batch_urls_text).is_empty(),
                };

                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        should_close = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let primary_label = if self.schedule_enabled {
                            format!("Schedule (+{}m)", self.schedule_delay_mins)
                        } else if self.mode == AddMode::Batch {
                            "Start Batch".to_string()
                        } else {
                            "Start Download".to_string()
                        };

                        let start_btn =
                            Button::new(RichText::new(primary_label).strong().color(Color32::WHITE))
                                .fill(palette.accent)
                                .min_size(Vec2::new(130.0, 30.0));

                        if ui.add_enabled(can_submit, start_btn).clicked() {
                            submitted = Some(self.build_submit(true));
                            should_close = true;
                        }

                        if !self.schedule_enabled
                            && ui
                                .add_enabled(
                                    can_submit,
                                    Button::new("Add Paused").min_size(Vec2::new(0.0, 30.0)),
                                )
                                .clicked()
                        {
                            submitted = Some(self.build_submit(false));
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

    fn collect_headers(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if !self.referer.trim().is_empty() {
            map.insert("Referer".to_string(), self.referer.trim().to_string());
        }
        if !self.cookie.trim().is_empty() {
            map.insert("Cookie".to_string(), self.cookie.trim().to_string());
        }
        map
    }

    fn build_submit(&self, start_immediately: bool) -> AddDialogSubmit {
        let scheduled_at = if self.schedule_enabled {
            Some(Utc::now() + ChronoDuration::minutes(self.schedule_delay_mins as i64))
        } else {
            None
        };
        let headers = self.collect_headers();

        match self.mode {
            AddMode::Single => {
                let filename = if self.filename.trim().is_empty() {
                    None
                } else {
                    Some(self.filename.trim().to_string())
                };
                AddDialogSubmit::Single(Box::new(AddDownloadRequest {
                    url: self.url.trim().to_string(),
                    save_dir: Some(self.save_dir.clone()),
                    filename,
                    connections: Some(self.connections),
                    start_immediately: start_immediately && scheduled_at.is_none(),
                    probe: self.probe_result.clone(),
                    custom_headers: headers,
                    scheduled_at,
                    source: None,
                }))
            }
            AddMode::Batch => AddDialogSubmit::Batch {
                urls: parse_batch_urls(&self.batch_urls_text),
                save_dir: self.save_dir.clone(),
                connections: self.connections,
                start_immediately: start_immediately && scheduled_at.is_none(),
                scheduled_at,
                custom_headers: headers,
            },
        }
    }
}

fn parse_batch_urls(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("http://") || l.starts_with("https://"))
        .map(String::from)
        .collect()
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
