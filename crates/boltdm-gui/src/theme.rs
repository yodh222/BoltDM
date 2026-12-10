use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, Style, TextStyle, Visuals};
use std::collections::BTreeMap;
use std::path::Path;

/// A restrained slate palette: neutral surfaces do most of the work while one
/// cool blue accent communicates focus and progress.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_card_selected: Color32,
    pub bg_input: Color32,
    pub bg_button: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_bg: Color32,
    pub accent_dim: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub schedule: Color32,
    pub track: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(16, 18, 22),
            bg_sidebar: Color32::from_rgb(22, 25, 30),
            bg_card: Color32::from_rgb(28, 32, 38),
            bg_card_selected: Color32::from_rgb(33, 42, 52),
            bg_input: Color32::from_rgb(19, 22, 27),
            bg_button: Color32::from_rgb(39, 44, 52),
            border: Color32::from_rgb(54, 60, 70),
            border_strong: Color32::from_rgb(77, 86, 99),
            text_primary: Color32::from_rgb(235, 237, 241),
            text_secondary: Color32::from_rgb(161, 170, 181),
            accent: Color32::from_rgb(100, 181, 246),
            accent_bg: Color32::from_rgb(37, 99, 165),
            accent_dim: Color32::from_rgb(48, 82, 112),
            success: Color32::from_rgb(80, 200, 145),
            success_bg: Color32::from_rgb(31, 126, 87),
            warning: Color32::from_rgb(244, 183, 64),
            warning_bg: Color32::from_rgb(161, 104, 24),
            danger: Color32::from_rgb(241, 113, 113),
            danger_bg: Color32::from_rgb(172, 56, 63),
            schedule: Color32::from_rgb(167, 139, 250),
            track: Color32::from_rgb(46, 52, 62),
        }
    }

    pub fn light() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(246, 247, 249),
            bg_sidebar: Color32::from_rgb(240, 242, 245),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_card_selected: Color32::from_rgb(232, 241, 250),
            bg_input: Color32::from_rgb(255, 255, 255),
            bg_button: Color32::from_rgb(238, 241, 245),
            border: Color32::from_rgb(218, 222, 228),
            border_strong: Color32::from_rgb(190, 197, 206),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_secondary: Color32::from_rgb(64, 78, 98),
            accent: Color32::from_rgb(38, 116, 184),
            accent_bg: Color32::from_rgb(38, 116, 184),
            accent_dim: Color32::from_rgb(175, 205, 233),
            success: Color32::from_rgb(4, 120, 87),
            success_bg: Color32::from_rgb(4, 120, 87),
            warning: Color32::from_rgb(180, 83, 9),
            warning_bg: Color32::from_rgb(180, 83, 9),
            danger: Color32::from_rgb(190, 18, 60),
            danger_bg: Color32::from_rgb(190, 18, 60),
            schedule: Color32::from_rgb(126, 34, 206),
            track: Color32::from_rgb(214, 224, 236),
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, dark: bool, ui_scale_percent: u16) -> Palette {
    let p = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };

    let scale = (ui_scale_percent.clamp(90, 140) as f32) / 100.0;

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
    visuals.selection.bg_fill = p.accent_bg.linear_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = p.bg_button;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = p.bg_card_selected;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = p.accent_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    // Clear, generous, senior-friendly typography scale (no microscopic 10px text!)
    let mut text_styles = BTreeMap::new();
    text_styles.insert(
        TextStyle::Small,
        FontId::new(13.0 * scale, FontFamily::Proportional),
    );
    text_styles.insert(
        TextStyle::Body,
        FontId::new(15.0 * scale, FontFamily::Proportional),
    );
    text_styles.insert(
        TextStyle::Button,
        FontId::new(14.5 * scale, FontFamily::Proportional),
    );
    text_styles.insert(
        TextStyle::Heading,
        FontId::new(19.0 * scale, FontFamily::Proportional),
    );
    text_styles.insert(
        TextStyle::Monospace,
        FontId::new(13.5 * scale, FontFamily::Monospace),
    );

    let mut style = Style {
        visuals,
        text_styles,
        ..Style::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(40.0, 30.0);
    style.spacing.window_margin = Margin::same(18);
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
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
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

/// Beginner-friendly human-readable time remaining (e.g. "18m 30s left", "45s left").
pub fn format_eta(seconds: Option<u64>) -> String {
    let Some(s) = seconds else {
        return "Calculating...".to_string();
    };
    if s >= 86400 * 7 {
        return "> 7 days".to_string();
    }
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{h}h {m}m left")
    } else if m > 0 {
        format!("{m}m {sec:02}s left")
    } else {
        format!("{sec}s left")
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
            ("ZIP", Color32::from_rgb(245, 158, 11))
        }
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" => {
            ("VIDEO", Color32::from_rgb(192, 132, 252))
        }
        "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" => {
            ("AUDIO", Color32::from_rgb(244, 114, 182))
        }
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" => {
            ("IMAGE", Color32::from_rgb(45, 212, 191))
        }
        "exe" | "msi" | "dmg" | "deb" | "rpm" | "appimage" | "apk" => {
            ("APP", Color32::from_rgb(96, 165, 250))
        }
        "iso" | "img" | "vhd" | "vhdx" => ("ISO", Color32::from_rgb(129, 140, 248)),
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" => {
            ("DOC", Color32::from_rgb(52, 211, 153))
        }
        _ => ("FILE", Color32::from_rgb(148, 163, 184)),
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
