use crate::theme::{apply_theme, open_downloaded_file, reveal_in_folder, Palette};
use crate::tray::{SystemTrayHandle, TrayCommand};
use crate::views::add_dialog::{AddDialogState, AddDialogSubmit};
use crate::views::inspector::{show_inspector, InspectorAction};
use crate::views::settings::SettingsDialogState;
use crate::views::sidebar::{show_sidebar, FilterCategory};
use crate::views::toolbar::{show_toolbar, ToolbarAction};
use crate::widgets::download_row::{show_download_row, RowAction};
use boltdm_core::{DownloadId, DownloadManager, ManagerSnapshot};
use chrono::{Duration as ChronoDuration, Utc};
use egui::{Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Vec2};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

struct ToastMessage {
    text: String,
    is_error: bool,
    expires_at: Instant,
}

pub struct BoltDmApp {
    manager: DownloadManager,
    rt: tokio::runtime::Handle,
    snapshot_rx: watch::Receiver<ManagerSnapshot>,
    snapshot: ManagerSnapshot,
    palette: Palette,
    applied_dark_mode: Option<bool>,
    tray: Option<SystemTrayHandle>,
    allow_quit: bool,
    last_seen_browser_seq: u64,

    filter: FilterCategory,
    search_query: String,
    selected_id: Option<DownloadId>,
    expected_sha256: String,
    hashing_id: Option<DownloadId>,
    hash_rx: Option<mpsc::Receiver<(DownloadId, Result<String, String>)>>,

    add_dialog: AddDialogState,
    settings_dialog: SettingsDialogState,
    delete_confirm_id: Option<DownloadId>,
    toast: Option<ToastMessage>,
}

impl BoltDmApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        manager: DownloadManager,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let snapshot_rx = manager.subscribe();
        let snapshot = snapshot_rx.borrow().clone();
        let dark = snapshot.config.dark_mode;
        let palette = apply_theme(&cc.egui_ctx, dark);
        let tray = SystemTrayHandle::try_create(cc.egui_ctx.clone(), manager.clone());

        let add_dialog = AddDialogState::new(&snapshot.config);
        let settings_dialog = SettingsDialogState::new(&snapshot.config);
        let last_seen_browser_seq = snapshot.browser_capture_seq;

        Self {
            manager,
            rt,
            snapshot_rx,
            snapshot,
            palette,
            applied_dark_mode: Some(dark),
            tray,
            allow_quit: false,
            last_seen_browser_seq,
            filter: FilterCategory::All,
            search_query: String::new(),
            selected_id: None,
            expected_sha256: String::new(),
            hashing_id: None,
            hash_rx: None,
            add_dialog,
            settings_dialog,
            delete_confirm_id: None,
            toast: None,
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, text: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastMessage {
            text: text.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(3),
        });
        ctx.request_repaint_after(Duration::from_secs(3));
    }

    fn handle_tray_and_close(&mut self, ctx: &egui::Context) {
        if let Some(ref tray) = self.tray {
            for cmd in tray.poll_commands() {
                match cmd {
                    TrayCommand::ShowWindow => {}
                    TrayCommand::OpenAddDialog => {
                        self.add_dialog.open_with_url(
                            None,
                            &self.snapshot.config,
                            &self.manager,
                            &self.rt,
                            ctx,
                        );
                    }
                    TrayCommand::QuitApp => {
                        self.allow_quit = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }

        // Ctrl+Q cleanly quits even if minimize_to_tray is enabled.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Q)) {
            self.allow_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // Intercept window close button when minimize-to-tray is active.
        if ctx.input(|i| i.viewport().close_requested())
            && self.snapshot.config.minimize_to_tray
            && self.tray.is_some()
            && !self.allow_quit
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    fn handle_shortcuts_and_drops(&mut self, ctx: &egui::Context) {
        // Ctrl+N opens Add URL dialog
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
            self.add_dialog.open_with_url(
                None,
                &self.snapshot.config,
                &self.manager,
                &self.rt,
                ctx,
            );
        }

        // Escape closes open dialogs
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.add_dialog.open = false;
            self.settings_dialog.open = false;
            self.delete_confirm_id = None;
        }

        // Handle dropped .url files or text files containing an HTTP(S) URL
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Some(url) = extract_url_from_text(&content) {
                        self.add_dialog.open_with_url(
                            Some(url),
                            &self.snapshot.config,
                            &self.manager,
                            &self.rt,
                            ctx,
                        );
                        break;
                    }
                }
            }
        }
    }

    fn poll_background_results(&mut self, ctx: &egui::Context) {
        if let Some(ref rx) = self.hash_rx {
            if let Ok((_id, res)) = rx.try_recv() {
                self.hashing_id = None;
                self.hash_rx = None;
                match res {
                    Ok(_) => self.show_toast(ctx, "SHA-256 checksum computed", false),
                    Err(e) => self.show_toast(ctx, format!("SHA-256 error: {e}"), true),
                }
            }
        }
    }

    fn render_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(target_id) = self.delete_confirm_id else {
            return;
        };

        let filename = self
            .snapshot
            .downloads
            .iter()
            .find(|d| d.id == target_id)
            .map(|d| d.filename.clone())
            .unwrap_or_else(|| "this download".to_string());

        let mut close = false;
        egui::Window::new("Remove Download")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(400.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!("Remove \"{filename}\" from BoltDM?"));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let del_disk = Button::new(
                            RichText::new("Remove & Delete File")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(self.palette.danger);
                        if ui.add(del_disk).clicked() {
                            if let Err(e) = self.manager.remove(target_id, true) {
                                self.show_toast(ctx, format!("Remove failed: {e}"), true);
                            } else {
                                if self.selected_id == Some(target_id) {
                                    self.selected_id = None;
                                }
                                self.show_toast(ctx, "Removed download and deleted file", false);
                            }
                            close = true;
                        }
                        if ui.button("Remove from List").clicked() {
                            if let Err(e) = self.manager.remove(target_id, false) {
                                self.show_toast(ctx, format!("Remove failed: {e}"), true);
                            } else {
                                if self.selected_id == Some(target_id) {
                                    self.selected_id = None;
                                }
                                self.show_toast(ctx, "Removed from list", false);
                            }
                            close = true;
                        }
                    });
                });
            });

        if close {
            self.delete_confirm_id = None;
        }
    }
}

impl eframe::App for BoltDmApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Pull newest engine snapshot only when updated (zero polling / 0% idle CPU).
        if self.snapshot_rx.has_changed().unwrap_or(false) {
            self.snapshot = self.snapshot_rx.borrow_and_update().clone();
            if let Some(ref mut tray) = self.tray {
                tray.update_tooltip(self.snapshot.active_count, self.snapshot.global_speed_bps);
            }
            if self.snapshot.browser_capture_seq != self.last_seen_browser_seq {
                self.last_seen_browser_seq = self.snapshot.browser_capture_seq;
                if let Some((cap_id, ref name)) = self.snapshot.last_browser_capture {
                    self.selected_id = Some(cap_id);
                    let msg = format!("Captured from Browser: {name}");
                    self.show_toast(ctx, msg, false);
                }
            }
        }

        // Keep theme synced with config.
        if self.applied_dark_mode != Some(self.snapshot.config.dark_mode) {
            self.palette = apply_theme(ctx, self.snapshot.config.dark_mode);
            self.applied_dark_mode = Some(self.snapshot.config.dark_mode);
        }

        self.handle_tray_and_close(ctx);
        self.handle_shortcuts_and_drops(ctx);
        self.poll_background_results(ctx);

        // Expire toast if needed
        if let Some(ref toast) = self.toast {
            if Instant::now() >= toast.expires_at {
                self.toast = None;
            }
        }

        let palette = self.palette;

        // Top Toolbar
        egui::TopBottomPanel::top("toolbar")
            .exact_height(50.0)
            .frame(
                Frame::new()
                    .fill(palette.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                if let Some(action) = show_toolbar(
                    ui,
                    &mut self.search_query,
                    self.snapshot.config.dark_mode,
                    &palette,
                ) {
                    match action {
                        ToolbarAction::OpenAddDialog => {
                            self.add_dialog.open_with_url(
                                None,
                                &self.snapshot.config,
                                &self.manager,
                                &self.rt,
                                ctx,
                            );
                        }
                        ToolbarAction::ResumeAll => {
                            self.manager.resume_all();
                            self.show_toast(ctx, "Resumed all downloads", false);
                        }
                        ToolbarAction::PauseAll => {
                            self.manager.pause_all();
                            self.show_toast(ctx, "Paused all downloads", false);
                        }
                        ToolbarAction::ClearCompleted => {
                            self.manager.clear_completed();
                            self.show_toast(ctx, "Cleared completed entries", false);
                        }
                        ToolbarAction::ToggleTheme => {
                            let mut cfg = self.snapshot.config.clone();
                            cfg.dark_mode = !cfg.dark_mode;
                            self.manager.update_config(cfg);
                        }
                        ToolbarAction::OpenSettings => {
                            self.settings_dialog.open_with(&self.snapshot.config);
                        }
                    }
                }
            });

        // Left Sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(210.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(Margin::same(10)),
            )
            .show(ctx, |ui| {
                show_sidebar(ui, &self.snapshot, &mut self.filter, &palette);
            });

        // Bottom Inspector Panel (when a download is selected)
        let selected_dl = self
            .selected_id
            .and_then(|id| self.snapshot.downloads.iter().find(|d| d.id == id))
            .cloned();

        if let Some(dl) = selected_dl {
            egui::TopBottomPanel::bottom("inspector")
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(palette.bg_canvas)
                        .inner_margin(Margin::symmetric(12, 8)),
                )
                .show(ctx, |ui| {
                    let hashing = self.hashing_id == Some(dl.id);
                    if let Some(act) = show_inspector(
                        ui,
                        &dl,
                        &mut self.expected_sha256,
                        hashing,
                        &palette,
                    ) {
                        match act {
                            InspectorAction::Close => self.selected_id = None,
                            InspectorAction::OpenFile(_) => open_downloaded_file(&dl.dest_path),
                            InspectorAction::OpenFolder(_) => reveal_in_folder(&dl.dest_path),
                            InspectorAction::CopyUrl(_) => {
                                copy_to_clipboard(&dl.final_url);
                                self.show_toast(ctx, "Copied download URL", false);
                            }
                            InspectorAction::CopySha256(_) => {
                                if let Some(ref hash) = dl.sha256 {
                                    copy_to_clipboard(hash);
                                    self.show_toast(ctx, "Copied SHA-256 hash", false);
                                }
                            }
                            InspectorAction::StartNow(id) => {
                                let _ = self.manager.resume(id);
                                self.show_toast(ctx, "Starting download now", false);
                            }
                            InspectorAction::SchedulePlus15m(id) => {
                                let ts = Utc::now() + ChronoDuration::minutes(15);
                                let _ = self.manager.set_schedule(id, Some(ts));
                                self.show_toast(ctx, "Scheduled to start in 15 minutes", false);
                            }
                            InspectorAction::ClearSchedule(id) => {
                                let _ = self.manager.set_schedule(id, None);
                                self.show_toast(ctx, "Schedule cleared", false);
                            }
                            InspectorAction::VerifySha256(id) => {
                                self.hashing_id = Some(id);
                                let (tx, rx) = mpsc::channel();
                                self.hash_rx = Some(rx);
                                let mgr = self.manager.clone();
                                let ctx_c = ctx.clone();
                                self.rt.spawn(async move {
                                    let res = mgr.verify_sha256(id).await.map_err(|e| e.to_string());
                                    let _ = tx.send((id, res));
                                    ctx_c.request_repaint();
                                });
                            }
                        }
                    }
                });
        }

        // Main Central Panel: Download List
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.bg_canvas)
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                // Optional toast banner
                if let Some(ref toast) = self.toast {
                    let stroke_col = if toast.is_error {
                        palette.danger
                    } else {
                        palette.accent
                    };
                    Frame::new()
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.0_f32, stroke_col))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(&toast.text).small().color(stroke_col));
                        });
                    ui.add_space(8.0);
                }

                let query = self.search_query.trim().to_ascii_lowercase();
                let filtered: Vec<_> = self
                    .snapshot
                    .downloads
                    .iter()
                    .filter(|d| self.filter.matches(&d.status))
                    .filter(|d| {
                        query.is_empty()
                            || d.filename.to_ascii_lowercase().contains(&query)
                            || d.url.to_ascii_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();

                if filtered.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(60.0);
                            ui.label(
                                RichText::new("No downloads here yet")
                                    .strong()
                                    .size(18.0)
                                    .color(palette.text_primary),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "Press Ctrl+N, click '+ Add URL', or trigger a download in Chrome/Edge with the BoltDM extension.",
                                )
                                .color(palette.text_secondary),
                            );
                            ui.add_space(14.0);
                            let cta = Button::new(
                                RichText::new("+ Add Download URL")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.accent)
                            .min_size(Vec2::new(160.0, 34.0));
                            if ui.add(cta).clicked() {
                                self.add_dialog.open_with_url(
                                    None,
                                    &self.snapshot.config,
                                    &self.manager,
                                    &self.rt,
                                    ctx,
                                );
                            }
                        });
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for dl in &filtered {
                                let is_sel = self.selected_id == Some(dl.id);
                                if let Some(act) = show_download_row(ui, dl, is_sel, &palette) {
                                    match act {
                                        RowAction::Select(id) => {
                                            if self.selected_id != Some(id) {
                                                self.selected_id = Some(id);
                                                self.expected_sha256.clear();
                                            }
                                        }
                                        RowAction::Pause(id) => {
                                            let _ = self.manager.pause(id);
                                        }
                                        RowAction::Resume(id) => {
                                            let _ = self.manager.resume(id);
                                        }
                                        RowAction::OpenFile(_) => {
                                            open_downloaded_file(&dl.dest_path);
                                        }
                                        RowAction::OpenFolder(_) => {
                                            reveal_in_folder(&dl.dest_path);
                                        }
                                        RowAction::MoveUp(id) => {
                                            self.manager.move_download(id, true);
                                        }
                                        RowAction::MoveDown(id) => {
                                            self.manager.move_download(id, false);
                                        }
                                        RowAction::RequestDelete(id) => {
                                            self.delete_confirm_id = Some(id);
                                        }
                                    }
                                }
                                ui.add_space(6.0);
                            }
                        });
                }
            });

        // Modals
        if let Some(submit) = self
            .add_dialog
            .show(ctx, &self.manager, &self.rt, &palette)
        {
            match submit {
                AddDialogSubmit::Single(req) => match self.manager.add_download(*req) {
                    Ok(id) => {
                        self.selected_id = Some(id);
                        self.expected_sha256.clear();
                        self.show_toast(ctx, "Download added", false);
                    }
                    Err(e) => {
                        self.show_toast(ctx, format!("Failed to add download: {e}"), true);
                    }
                },
                AddDialogSubmit::Batch {
                    urls,
                    save_dir,
                    connections,
                    start_immediately,
                    scheduled_at,
                    custom_headers,
                } => {
                    let results = self.manager.add_batch_downloads(
                        urls,
                        Some(save_dir),
                        Some(connections),
                        start_immediately,
                        scheduled_at,
                        custom_headers,
                    );
                    let ok_count = results.iter().filter(|r| r.is_ok()).count();
                    if let Some(Ok(first_id)) = results.into_iter().find(|r| r.is_ok()) {
                        self.selected_id = Some(first_id);
                    }
                    self.show_toast(ctx, format!("Added {ok_count} batch download(s)"), false);
                }
            }
        }

        if let Some(new_cfg) =
            self.settings_dialog
                .show(ctx, self.snapshot.ipc_listening_port, &palette)
        {
            self.manager.update_config(new_cfg);
            self.show_toast(ctx, "Settings saved", false);
        }

        self.render_delete_modal(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Gracefully flush active download buffers, stop IPC, and save state.json on exit.
        self.tray = None;
        self.rt.block_on(self.manager.shutdown());
    }
}

fn copy_to_clipboard(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_string());
    }
}

fn extract_url_from_text(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("URL=") {
            if rest.starts_with("http://") || rest.starts_with("https://") {
                return Some(rest.trim().to_string());
            }
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return Some(trimmed.to_string());
        }
    }
    None
}
