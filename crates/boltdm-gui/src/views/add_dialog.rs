use crate::theme::{format_bytes, Palette};
use boltdm_core::{AddDownloadRequest, AppConfig, DownloadManager, DownloadSnapshot, ProbeResult};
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
    source: Option<String>,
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
            source: None,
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
        self.source = None;

        let candidate = initial_url.or_else(try_read_clipboard_url);
        if let Some(u) = candidate {
            self.url = u;
            self.trigger_probe(manager, rt, ctx);
        } else {
            self.url.clear();
        }
    }

    /// Opens the standard confirmation dialog for a browser handoff. The same
    /// controls are used for manually added downloads, so destination, filename
    /// and connection mode are always chosen in one place.
    pub fn open_from_browser(
        &mut self,
        download: &DownloadSnapshot,
        config: &AppConfig,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        ctx: &egui::Context,
    ) {
        self.open_with_url(Some(download.final_url.clone()), config, manager, rt, ctx);
        self.filename = download.filename.clone();
        self.referer = download
            .custom_headers
            .get("Referer")
            .cloned()
            .unwrap_or_default();
        self.cookie = download
            .custom_headers
            .get("Cookie")
            .cloned()
            .unwrap_or_default();
        self.source = Some("browser".to_string());
        // Re-probe once with the forwarded browser credentials.
        self.trigger_probe(manager, rt, ctx);
    }

    pub fn trigger_probe(
        &mut self,
        manager: &DownloadManager,
        rt: &tokio::runtime::Handle,
        ctx: &egui::Context,
    ) {
        let trimmed = self.url.trim().to_string();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            self.probe_error = Some("Please paste a link starting with http:// or https://".to_string());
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

        egui::Window::new("New Download")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(620.0, 0.0))
            .show(ctx, |ui| {
                // Friendly mode tabs
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.mode, AddMode::Single, "One File");
                    ui.selectable_value(&mut self.mode, AddMode::Batch, "Multiple Links (Batch)");
                });
                ui.separator();
                ui.add_space(6.0);

                match self.mode {
                    AddMode::Single => {
                        ui.label(
                            RichText::new("1. Paste your download link")
                                .strong()
                                .size(15.0)
                                .color(palette.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 36.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                let url_w = (ui.available_width() - 200.0).max(240.0);
                                let url_edit = ui.add_sized(
                                    Vec2::new(url_w, 34.0),
                                    TextEdit::singleline(&mut self.url)
                                        .hint_text("https://example.com/file.zip")
                                        .margin(Margin::symmetric(10, 7))
                                        .vertical_align(Align::Center),
                                );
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
                                if url_edit.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    self.trigger_probe(manager, rt, ctx);
                                }

                                if ui
                                    .add(Button::new("Paste").min_size(Vec2::new(82.0, 34.0)))
                                    .clicked()
                                {
                                    if let Some(clip) = try_read_clipboard_text() {
                                        self.url = clip.trim().to_string();
                                        self.filename.clear();
                                        self.trigger_probe(manager, rt, ctx);
                                    }
                                }

                                let check_btn = ui.add_enabled(
                                    !self.probing,
                                    Button::new("Check File").min_size(Vec2::new(98.0, 34.0)),
                                );
                                if check_btn.clicked() {
                                    self.trigger_probe(manager, rt, ctx);
                                }
                            },
                        );

                        ui.add_space(8.0);

                        // Friendly File Check Status Box
                        if self.probing {
                            Frame::new()
                                .fill(palette.bg_input)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            RichText::new("Checking file name and size...")
                                                .size(14.0)
                                                .color(palette.text_secondary),
                                        );
                                    });
                                });
                        } else if let Some(ref p) = self.probe_result {
                            Frame::new()
                                .fill(palette.bg_input)
                                .stroke(Stroke::new(1.2_f32, palette.success.linear_multiply(0.7)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let size_txt = p
                                            .total_size
                                            .map(format_bytes)
                                            .unwrap_or_else(|| "Unknown size".to_string());
                                        ui.label(
                                            RichText::new(format!("File Size: {size_txt}"))
                                                .strong()
                                                .size(14.0)
                                                .color(palette.text_primary),
                                        );
                                        ui.label(RichText::new("|").color(palette.border_strong));
                                        if p.supports_range {
                                            ui.label(
                                                RichText::new(
                                                    "Turbo Download Ready (Pause & Resume Safe)",
                                                )
                                                .strong()
                                                .size(14.0)
                                                .color(palette.success),
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new("Standard Download (Single Stream)")
                                                    .size(14.0)
                                                    .color(palette.warning),
                                            );
                                        }
                                    });
                                });
                        } else if let Some(ref err) = self.probe_error {
                            Frame::new()
                                .fill(palette.bg_input)
                                .stroke(Stroke::new(1.2_f32, palette.danger.linear_multiply(0.7)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("Could not pre-check file: {err}"))
                                            .size(13.5)
                                            .color(palette.danger),
                                    );
                                });
                        }

                        ui.add_space(10.0);

                        ui.label(
                            RichText::new("File Name (auto-filled, you can rename it)")
                                .size(14.0)
                                .color(palette.text_secondary),
                        );
                        ui.add_sized(
                            Vec2::new(ui.available_width(), 34.0),
                            TextEdit::singleline(&mut self.filename)
                                .hint_text("Automatically detected from link")
                                .margin(Margin::symmetric(10, 7))
                                .vertical_align(Align::Center),
                        );
                    }
                    AddMode::Batch => {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("1. Paste multiple links (one per line)")
                                    .strong()
                                    .size(15.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(Button::new("Paste from Clipboard").min_size(Vec2::new(0.0, 30.0)))
                                    .clicked()
                                {
                                    if let Some(clip) = try_read_clipboard_text() {
                                        self.batch_urls_text = clip;
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.add_sized(
                            Vec2::new(ui.available_width(), 116.0),
                            TextEdit::multiline(&mut self.batch_urls_text).hint_text(
                                "https://example.com/file1.zip\nhttps://example.com/file2.iso",
                            ),
                        );
                        let valid_count = parse_batch_urls(&self.batch_urls_text).len();
                        ui.label(
                            RichText::new(format!("{valid_count} valid download link(s) found"))
                                .size(13.5)
                                .color(palette.accent),
                        );
                    }
                }

                ui.add_space(12.0);

                // Step 2: Save Location
                ui.label(
                    RichText::new("2. Where to save the file")
                        .strong()
                        .size(15.0)
                        .color(palette.text_primary),
                );
                ui.add_space(4.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 36.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let mut dir_str = self.save_dir.to_string_lossy().to_string();
                        let dir_w = (ui.available_width() - 140.0).max(240.0);
                        let resp = ui.add_sized(
                            Vec2::new(dir_w, 34.0),
                            TextEdit::singleline(&mut dir_str)
                                .margin(Margin::symmetric(10, 7))
                                .vertical_align(Align::Center),
                        );
                        if resp.changed() {
                            self.save_dir = PathBuf::from(dir_str);
                        }
                        if ui
                            .add(Button::new("Choose Folder...").min_size(Vec2::new(130.0, 34.0)))
                            .clicked()
                        {
                            if let Some(picked) = rfd::FileDialog::new()
                                .set_directory(&self.save_dir)
                                .pick_folder()
                            {
                                self.save_dir = picked;
                            }
                        }
                    },
                );

                ui.add_space(12.0);

                // Step 3: Simple Speed Mode selector (beginners don't need to guess segment numbers!)
                ui.label(
                    RichText::new("3. Download Speed Mode")
                        .strong()
                        .size(15.0)
                        .color(palette.text_primary),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (label, conns) in [
                        ("Standard (4)", 4u8),
                        ("Fast (8)", 8u8),
                        ("Turbo (16)", 16u8),
                        ("Turbo+ (32)", 32u8),
                    ] {
                        let active = self.connections == conns;
                        let btn = if active {
                            Button::new(RichText::new(label).strong().color(Color32::WHITE))
                                .fill(palette.accent_bg)
                                .min_size(Vec2::new(0.0, 32.0))
                        } else {
                            Button::new(label).min_size(Vec2::new(0.0, 32.0))
                        };
                        if ui.add(btn).clicked() {
                            self.connections = conns;
                        }
                    }
                });

                ui.add_space(8.0);

                // Collapsible Advanced Options (Schedule + Custom Connections + Custom Headers)
                egui::CollapsingHeader::new(
                    RichText::new("More Options (Schedule Later / Custom Headers)")
                        .size(13.5)
                        .color(palette.text_secondary),
                )
                .default_open(false)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Exact connections:");
                        ui.add(egui::Slider::new(&mut self.connections, 1..=32));
                    });

                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.schedule_enabled, "Start later automatically:");
                        if self.schedule_enabled {
                            ui.add(
                                egui::DragValue::new(&mut self.schedule_delay_mins)
                                    .range(1..=1440)
                                    .suffix(" min"),
                            );
                            for (lbl, mins) in [("5m", 5), ("15m", 15), ("30m", 30), ("1h", 60)] {
                                if ui.small_button(lbl).clicked() {
                                    self.schedule_delay_mins = mins;
                                }
                            }
                        }
                    });

                    ui.add_space(4.0);
                    egui::Grid::new("add_dialog_headers_grid")
                        .num_columns(2)
                        .spacing(Vec2::new(8.0, 6.0))
                        .show(ui, |ui| {
                            ui.label("Referer (optional):");
                            ui.add_sized(
                                Vec2::new(400.0, 28.0),
                                TextEdit::singleline(&mut self.referer)
                                    .hint_text("https://website.com/page"),
                            );
                            ui.end_row();

                            ui.label("Cookie (optional):");
                            ui.add_sized(
                                Vec2::new(400.0, 28.0),
                                TextEdit::singleline(&mut self.cookie)
                                    .hint_text("session=..."),
                            );
                            ui.end_row();
                        });
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                // Footer action buttons (large, clear, well-spaced)
                let can_submit = match self.mode {
                    AddMode::Single => {
                        self.url.trim().starts_with("http://")
                            || self.url.trim().starts_with("https://")
                    }
                    AddMode::Batch => !parse_batch_urls(&self.batch_urls_text).is_empty(),
                };

                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 38.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui
                            .add(Button::new("Cancel").min_size(Vec2::new(88.0, 36.0)))
                            .clicked()
                        {
                            should_close = true;
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let primary_label = if self.schedule_enabled {
                                format!("Schedule (+{} min)", self.schedule_delay_mins)
                            } else if self.mode == AddMode::Batch {
                                "Start All Downloads".to_string()
                            } else {
                                "Start Download".to_string()
                            };

                            let start_btn = Button::new(
                                RichText::new(primary_label)
                                    .size(14.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent_bg)
                            .min_size(Vec2::new(150.0, 36.0));

                            if ui.add_enabled(can_submit, start_btn).clicked() {
                                submitted = Some(self.build_submit(true));
                                should_close = true;
                            }

                            if !self.schedule_enabled
                                && ui
                                    .add_enabled(
                                        can_submit,
                                        Button::new("Save as Paused")
                                            .min_size(Vec2::new(124.0, 36.0)),
                                    )
                                    .clicked()
                            {
                                submitted = Some(self.build_submit(false));
                                should_close = true;
                            }
                        });
                    },
                );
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
                    source: self.source.clone(),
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
