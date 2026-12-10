use crate::theme::{apply_theme, open_downloaded_file, reveal_in_folder, Palette};
use crate::tray::{reveal_window, SystemTrayHandle, TrayCommand};
use crate::views::add_dialog::{AddDialogState, AddDialogSubmit};
use crate::views::inspector::{show_inspector, InspectorAction};
use crate::views::settings::SettingsDialogState;
use crate::views::sidebar::{show_sidebar, FilterCategory};
use crate::views::toolbar::{show_toolbar, ToolbarAction};
use crate::widgets::download_row::{show_download_row, RowAction};
use boltdm_core::{DownloadId, DownloadManager, DownloadStatus, ManagerSnapshot};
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
    applied_theme_key: Option<(bool, u16)>,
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
        let scale = snapshot.config.ui_scale_percent;
        let palette = apply_theme(&cc.egui_ctx, dark, scale);
        let tray = SystemTrayHandle::try_create(cc.egui_ctx.clone());

        let add_dialog = AddDialogState::new(&snapshot.config);
        let settings_dialog = SettingsDialogState::new(&snapshot.config);
        let last_seen_browser_seq = snapshot.browser_capture_seq;

        Self {
            manager,
            rt,
            snapshot_rx,
            snapshot,
            palette,
            applied_theme_key: Some((dark, scale)),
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
                    TrayCommand::ShowWindow => reveal_window(ctx),
                    TrayCommand::OpenAddDialog => {
                        reveal_window(ctx);
                        self.add_dialog.open_with_url(
                            None,
                            &self.snapshot.config,
                            &self.manager,
                            &self.rt,
                            ctx,
                        );
                    }
                    TrayCommand::ResumeAll => {
                        self.manager.resume_all();
                        self.show_toast(ctx, "Resumed all downloads", false);
                    }
                    TrayCommand::PauseAll => {
                        self.manager.pause_all();
                        self.show_toast(ctx, "Paused all downloads", false);
                    }
                    TrayCommand::QuitApp => {
                        self.allow_quit = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Q)) {
            self.allow_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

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
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
            self.add_dialog.open_with_url(
                None,
                &self.snapshot.config,
                &self.manager,
                &self.rt,
                ctx,
            );
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.add_dialog.open = false;
            self.settings_dialog.open = false;
            self.delete_confirm_id = None;
        }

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
                    Ok(_) => self.show_toast(ctx, "File checksum ready", false),
                    Err(e) => self.show_toast(ctx, format!("Checksum error: {e}"), true),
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
            .fixed_size(Vec2::new(460.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("What would you like to do with \"{filename}\"?"))
                        .size(15.0)
                        .color(self.palette.text_primary),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "You can remove it only from BoltDM's list, or also delete the file from your computer.",
                    )
                    .size(13.5)
                    .color(self.palette.text_secondary),
                );
                ui.add_space(16.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 38.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui
                            .add(Button::new("Cancel").min_size(Vec2::new(84.0, 34.0)))
                            .clicked()
                        {
                            close = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let del_disk = Button::new(
                                RichText::new("Delete File")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(self.palette.danger_bg)
                            .min_size(Vec2::new(104.0, 34.0));
                            if ui.add(del_disk).clicked() {
                                if let Err(e) = self.manager.remove(target_id, true) {
                                    self.show_toast(ctx, format!("Remove failed: {e}"), true);
                                } else {
                                    if self.selected_id == Some(target_id) {
                                        self.selected_id = None;
                                    }
                                    self.show_toast(ctx, "Removed and deleted file", false);
                                }
                                close = true;
                            }
                            if ui
                                .add(
                                    Button::new("Remove from List Only")
                                        .min_size(Vec2::new(158.0, 34.0)),
                                )
                                .clicked()
                            {
                                if let Err(e) = self.manager.remove(target_id, false) {
                                    self.show_toast(ctx, format!("Remove failed: {e}"), true);
                                } else {
                                    if self.selected_id == Some(target_id) {
                                        self.selected_id = None;
                                    }
                                    self.show_toast(ctx, "Removed from list (file kept)", false);
                                }
                                close = true;
                            }
                        });
                    },
                );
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
                    if let Some(download) = self
                        .snapshot
                        .downloads
                        .iter()
                        .find(|download| download.id == cap_id)
                        .cloned()
                    {
                        if download.source.as_deref() == Some("browser-confirm") {
                            // This is only a handoff envelope. Remove it before showing
                            // the actual user-controlled download dialog.
                            if let Err(error) = self.manager.remove(cap_id, false) {
                                self.show_toast(ctx, format!("Browser handoff failed: {error}"), true);
                            } else {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                                self.add_dialog.open_from_browser(
                                    &download,
                                    &self.snapshot.config,
                                    &self.manager,
                                    &self.rt,
                                    ctx,
                                );
                                self.show_toast(ctx, format!("Choose save location for: {name}"), false);
                            }
                        } else {
                            self.selected_id = Some(cap_id);
                            let msg = format!("Caught download from browser: {name}");
                            self.show_toast(ctx, msg, false);
                        }
                    }
                }
            }
        }

        let theme_key = (
            self.snapshot.config.dark_mode,
            self.snapshot.config.ui_scale_percent,
        );
        if self.applied_theme_key != Some(theme_key) {
            self.palette = apply_theme(ctx, theme_key.0, theme_key.1);
            self.applied_theme_key = Some(theme_key);
        }

        self.handle_tray_and_close(ctx);
        self.handle_shortcuts_and_drops(ctx);
        self.poll_background_results(ctx);

        if let Some(ref toast) = self.toast {
            if Instant::now() >= toast.expires_at {
                self.toast = None;
            }
        }

        let palette = self.palette;

        // A compact command bar keeps download content as the visual priority.
        egui::TopBottomPanel::top("toolbar")
            .exact_height(54.0)
            .frame(
                Frame::new()
                    .fill(palette.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(Margin::symmetric(16, 9)),
            )
            .show(ctx, |ui| {
                if let Some(action) = show_toolbar(
                    ui,
                    &mut self.search_query,
                    self.snapshot.config.dark_mode,
                    self.snapshot.config.ui_scale_percent,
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
                            self.show_toast(ctx, "Started all paused downloads", false);
                        }
                        ToolbarAction::PauseAll => {
                            self.manager.pause_all();
                            self.show_toast(ctx, "Paused all downloads", false);
                        }
                        ToolbarAction::ClearCompleted => {
                            self.manager.clear_completed();
                            self.show_toast(ctx, "Cleared finished items from list", false);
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

        // Navigation stays quiet, leaving the active download as the focal point.
        egui::SidePanel::left("sidebar")
            .exact_width(220.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                show_sidebar(ui, &self.snapshot, &mut self.filter, &palette);
            });

        // Bottom Details Panel (when a file is selected)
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
                    .inner_margin(Margin::symmetric(18, 12)),
                )
                .show(ctx, |ui| {
                    let hashing = self.hashing_id == Some(dl.id);
                    if let Some(act) =
                        show_inspector(ui, &dl, &mut self.expected_sha256, hashing, &palette)
                    {
                        match act {
                            InspectorAction::Close => self.selected_id = None,
                            InspectorAction::OpenFile(_) => open_downloaded_file(&dl.dest_path),
                            InspectorAction::OpenFolder(_) => reveal_in_folder(&dl.dest_path),
                            InspectorAction::CopyUrl(_) => {
                                copy_to_clipboard(&dl.final_url);
                                self.show_toast(ctx, "Download link copied", false);
                            }
                            InspectorAction::CopySha256(_) => {
                                if let Some(ref hash) = dl.sha256 {
                                    copy_to_clipboard(hash);
                                    self.show_toast(ctx, "SHA-256 hash copied", false);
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
                                self.show_toast(ctx, "Schedule cancelled", false);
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
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                // Friendly toast feedback banner
                if let Some(ref toast) = self.toast {
                    let stroke_col = if toast.is_error {
                        palette.danger
                    } else {
                        palette.accent
                    };
                    Frame::new()
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.5_f32, stroke_col))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(&toast.text)
                                    .size(14.0)
                                    .strong()
                                    .color(stroke_col),
                            );
                        });
                    ui.add_space(10.0);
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

                let non_completed_count = filtered
                    .iter()
                    .filter(|d| d.status != DownloadStatus::Completed)
                    .count();
                let show_priority = non_completed_count > 1;

                if filtered.is_empty() {
                    // Warm, beginner-friendly empty state with simple 3-step guide
                    ui.centered_and_justified(|ui| {
                        Frame::new()
                            .fill(palette.bg_card)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::same(28))
                            .show(ui, |ui| {
                                ui.set_max_width(480.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("Ready to Download")
                                            .strong()
                                            .size(22.0)
                                            .color(palette.text_primary),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(
                                            "Follow 3 easy steps to download any file at full speed:",
                                        )
                                        .size(14.5)
                                        .color(palette.text_secondary),
                                    );
                                    ui.add_space(14.0);
                                });

                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("1. Copy a download link from your browser.")
                                            .size(14.5)
                                            .color(palette.text_primary),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new("2. Click the blue '+ New Download' button below (or press Ctrl+N).")
                                            .size(14.5)
                                            .color(palette.text_primary),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new("3. Click 'Start Download' — you can pause and resume anytime.")
                                            .size(14.5)
                                            .color(palette.text_primary),
                                    );
                                });

                                ui.add_space(20.0);
                                ui.vertical_centered(|ui| {
                                    let cta = Button::new(
                                        RichText::new("+ New Download")
                                            .size(15.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(palette.accent_bg)
                                    .min_size(Vec2::new(190.0, 42.0));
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
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for dl in &filtered {
                                let is_sel = self.selected_id == Some(dl.id);
                                if let Some(act) =
                                    show_download_row(ui, dl, is_sel, show_priority, &palette)
                                {
                                    match act {
                                        RowAction::Select(id) => {
                                            if self.selected_id == Some(id) {
                                                self.selected_id = None;
                                            } else {
                                                self.selected_id = Some(id);
                                                self.expected_sha256.clear();
                                            }
                                        }
                                        RowAction::Pause(id) => {
                                            let _ = self.manager.pause(id);
                                            self.show_toast(ctx, "Download paused", false);
                                        }
                                        RowAction::Resume(id) => {
                                            let _ = self.manager.resume(id);
                                            self.show_toast(ctx, "Download resumed", false);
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
                                ui.add_space(10.0);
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
                        self.show_toast(ctx, "Download added!", false);
                    }
                    Err(e) => {
                        self.show_toast(ctx, format!("Could not add download: {e}"), true);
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
                    self.show_toast(ctx, format!("Added {ok_count} downloads!"), false);
                }
            }
        }

        if let Some(new_cfg) =
            self.settings_dialog
                .show(ctx, self.snapshot.ipc_listening_port, &palette)
        {
            self.manager.update_config(new_cfg);
            self.show_toast(ctx, "Settings saved!", false);
        }

        self.render_delete_modal(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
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
