use crate::theme::format_speed;
use boltdm_core::DownloadManager;
use std::sync::mpsc::{self, Receiver};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    ShowWindow,
    OpenAddDialog,
    QuitApp,
}

pub struct SystemTrayHandle {
    tray: TrayIcon,
    rx: Receiver<TrayCommand>,
    last_tooltip: String,
}

impl SystemTrayHandle {
    pub fn try_create(ctx: egui::Context, manager: DownloadManager) -> Option<Self> {
        let menu = Menu::new();
        let show_item = MenuItem::new("Show BoltDM", true, None);
        let add_item = MenuItem::new("Add Download URL...", true, None);
        let resume_item = MenuItem::new("Resume All", true, None);
        let pause_item = MenuItem::new("Pause All", true, None);
        let quit_item = MenuItem::new("Quit BoltDM", true, None);

        let show_id: MenuId = show_item.id().clone();
        let add_id: MenuId = add_item.id().clone();
        let resume_id: MenuId = resume_item.id().clone();
        let pause_id: MenuId = pause_item.id().clone();
        let quit_id: MenuId = quit_item.id().clone();

        let _ = menu.append(&show_item);
        let _ = menu.append(&add_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&resume_item);
        let _ = menu.append(&pause_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let rgba = generate_bolt_icon_rgba(32);
        let icon = Icon::from_rgba(rgba, 32, 32).ok()?;

        let initial_tooltip = "BoltDM — Idle".to_string();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(&initial_tooltip)
            .with_icon(icon)
            .build()
            .ok()?;

        let (tx, rx) = mpsc::channel();

        // Handle menu clicks immediately from the tray event thread (works even when window is hidden).
        let tx_menu = tx.clone();
        let ctx_menu = ctx.clone();
        let mgr_menu = manager;
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id == show_id {
                reveal_window(&ctx_menu);
                let _ = tx_menu.send(TrayCommand::ShowWindow);
            } else if event.id == add_id {
                reveal_window(&ctx_menu);
                let _ = tx_menu.send(TrayCommand::OpenAddDialog);
            } else if event.id == resume_id {
                mgr_menu.resume_all();
            } else if event.id == pause_id {
                mgr_menu.pause_all();
            } else if event.id == quit_id {
                let _ = tx_menu.send(TrayCommand::QuitApp);
                reveal_window(&ctx_menu);
                ctx_menu.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx_menu.request_repaint();
            }
        }));

        // Left-click or double-click on tray icon restores the BoltDM window.
        let tx_icon = tx;
        let ctx_icon = ctx;
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let should_show = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if should_show {
                reveal_window(&ctx_icon);
                let _ = tx_icon.send(TrayCommand::ShowWindow);
            }
        }));

        Some(Self {
            tray,
            rx,
            last_tooltip: initial_tooltip,
        })
    }

    pub fn poll_commands(&self) -> Vec<TrayCommand> {
        let mut cmds = Vec::new();
        while let Ok(c) = self.rx.try_recv() {
            cmds.push(c);
        }
        cmds
    }

    pub fn update_tooltip(&mut self, active_count: usize, global_speed_bps: u64) {
        let next = if active_count > 0 {
            format!(
                "BoltDM — {} active ({})",
                active_count,
                format_speed(global_speed_bps)
            )
        } else {
            "BoltDM — Idle".to_string()
        };
        if next != self.last_tooltip {
            let _ = self.tray.set_tooltip(Some(&next));
            self.last_tooltip = next;
        }
    }
}

fn reveal_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Build an embedded 32x32 RGBA window icon for the native titlebar and Windows taskbar.
pub fn build_viewport_icon() -> egui::IconData {
    egui::IconData {
        rgba: generate_bolt_icon_rgba(32),
        width: 32,
        height: 32,
    }
}

/// Procedurally render a crisp cyan lightning bolt inside a dark-slate rounded tile.
fn generate_bolt_icon_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.22;

    // Lightning bolt polygon normalized in [0..1]
    let bolt: [(f32, f32); 6] = [
        (0.58, 0.12),
        (0.24, 0.54),
        (0.49, 0.54),
        (0.41, 0.88),
        (0.76, 0.44),
        (0.51, 0.44),
    ];

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let idx = ((y * size + x) * 4) as usize;

            // Signed distance to rounded rectangle
            let half = s * 0.5 - 1.0;
            let dx = (fx - s * 0.5).abs() - (half - radius);
            let dy = (fy - s * 0.5).abs() - (half - radius);
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - radius;

            if dist > 0.5 {
                // Transparent outside tile
                continue;
            }

            let nx = fx / s;
            let ny = fy / s;

            let color = if point_in_polygon(nx, ny, &bolt) {
                [56, 189, 248, 255] // Electric cyan bolt
            } else if dist > -1.3 {
                [38, 128, 178, 255] // Subtle glowing border
            } else {
                [15, 22, 34, 255] // Deep obsidian slate fill
            };

            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }

    rgba
}

fn point_in_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersect = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / (yj - yi + f32::EPSILON) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}
