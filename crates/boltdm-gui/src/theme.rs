use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_card_hover: Color32,
    pub bg_card_selected: Color32,
    pub bg_input: Color32,
    pub border: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_dim: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub track: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(13, 17, 23),
            bg_sidebar: Color32::from_rgb(17, 22, 31),
            bg_card: Color32::from_rgb(22, 28, 39),
            bg_card_hover: Color32::from_rgb(27, 35, 49),
            bg_card_selected: Color32::from_rgb(26, 39, 58),
            bg_input: Color32::from_rgb(15, 20, 28),
            border: Color32::from_rgb(38, 48, 66),
            text_primary: Color32::from_rgb(232, 238, 245),
            text_secondary: Color32::from_rgb(139, 152, 171),
            accent: Color32::from_rgb(56, 189, 248),
            accent_dim: Color32::from_rgb(14, 116, 144),
            success: Color32::from_rgb(16, 185, 129),
            warning: Color32::from_rgb(245, 158, 11),
            danger: Color32::from_rgb(244, 63, 94),
            track: Color32::from_rgb(33, 41, 56),
        }
    }

    pub fn light() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(244, 246, 250),
            bg_sidebar: Color32::from_rgb(236, 240, 246),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_card_hover: Color32::from_rgb(246, 249, 253),
            bg_card_selected: Color32::from_rgb(232, 244, 254),
            bg_input: Color32::from_rgb(255, 255, 255),
            border: Color32::from_rgb(214, 222, 234),
            text_primary: Color32::from_rgb(20, 27, 38),
            text_secondary: Color32::from_rgb(95, 109, 128),
            accent: Color32::from_rgb(2, 132, 199),
            accent_dim: Color32::from_rgb(186, 230, 253),
            success: Color32::from_rgb(5, 150, 105),
            warning: Color32::from_rgb(217, 119, 6),
            danger: Color32::from_rgb(225, 29, 72),
            track: Color32::from_rgb(224, 231, 240),
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) -> Palette {
    let p = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };

    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_card;
    visuals.faint_bg_color = p.bg_sidebar;
    visuals.extreme_bg_color = p.bg_input;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.selection.bg_fill = p.accent.linear_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = p.bg_card_hover;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = p.bg_card_selected;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(16);
    ctx.set_style(style);

    p
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_speed(bps: u64) -> String {
    if bps == 0 {
        return "0 B/s".to_string();
    }
    format!("{}/s", format_bytes(bps))
}

pub fn format_eta(seconds: Option<u64>) -> String {
    let Some(s) = seconds else {
        return "--:--".to_string();
    };
    if s >= 86400 * 7 {
        return "> 7d".to_string();
    }
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{h}h {m:02}m {sec:02}s")
    } else if m > 0 {
        format!("{m}m {sec:02}s")
    } else {
        format!("{sec}s")
    }
}

pub fn file_type_badge(filename: &str) -> (&'static str, Color32) {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" | "bz2" => {
            ("ARC", Color32::from_rgb(245, 158, 11))
        }
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" => {
            ("VID", Color32::from_rgb(168, 85, 247))
        }
        "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" => {
            ("AUD", Color32::from_rgb(236, 72, 153))
        }
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" => {
            ("IMG", Color32::from_rgb(20, 184, 166))
        }
        "exe" | "msi" | "dmg" | "deb" | "rpm" | "appimage" | "apk" => {
            ("APP", Color32::from_rgb(59, 130, 246))
        }
        "iso" | "img" | "vhd" | "vhdx" => ("ISO", Color32::from_rgb(99, 102, 241)),
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" => {
            ("DOC", Color32::from_rgb(16, 185, 129))
        }
        _ => ("BIN", Color32::from_rgb(100, 116, 139)),
    }
}

pub fn open_downloaded_file(path: &Path) {
    let _ = open::that_detached(path);
}

pub fn reveal_in_folder(path: &Path) {
    #[cfg(windows)]
    {
        if path.exists() {
            let arg = format!("/select,{}", path.display());
            if std::process::Command::new("explorer.exe")
                .arg(arg)
                .spawn()
                .is_ok()
            {
                return;
            }
        }
    }
    if let Some(parent) = path.parent() {
        let _ = open::that_detached(parent);
    }
}
