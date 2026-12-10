use crate::theme::{format_bytes, Palette};
use boltdm_core::{DownloadSnapshot, DownloadStatus, SegmentStatus};
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Real-time multi-segment progress bar showing how BoltDM splits a download into parallel parts.
pub fn show_segment_map(ui: &mut Ui, dl: &DownloadSnapshot, palette: &Palette, height: f32) {
    let desired = Vec2::new(ui.available_width().max(140.0), height);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(8), palette.track);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, palette.border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink(3.0);
    let total = dl.total_size.unwrap_or(0);

    if total == 0 || dl.segments.is_empty() {
        let frac = dl.progress_fraction();
        let fill_w = inner.width() * frac;
        if fill_w > 0.5 {
            let fill_rect = Rect::from_min_size(inner.min, Vec2::new(fill_w, inner.height()));
            let color = match dl.status {
                DownloadStatus::Completed => palette.success,
                DownloadStatus::Paused => palette.warning,
                DownloadStatus::Failed(_) => palette.danger,
                _ => palette.accent,
            };
            painter.rect_filled(fill_rect, CornerRadius::same(5), color);
        }
        return;
    }

    let hover_pos = response.hover_pos();
    let mut hovered_info: Option<String> = None;

    for seg in &dl.segments {
        let x0 = inner.left() + inner.width() * (seg.start as f32 / total as f32);
        let x1 = inner.left() + inner.width() * (seg.end as f32 / total as f32);
        let x_cur = inner.left() + inner.width() * (seg.current as f32 / total as f32);

        let fill_color = match seg.status {
            SegmentStatus::Completed => palette.success,
            SegmentStatus::Active => palette.accent,
            SegmentStatus::Paused => palette.warning,
            SegmentStatus::Failed => palette.danger,
            SegmentStatus::Pending => palette.accent_dim,
        };

        if seg.status == SegmentStatus::Active && x1 > x_cur + 1.0 {
            let rem_rect = Rect::from_min_max(
                Pos2::new(x_cur, inner.top()),
                Pos2::new(x1, inner.bottom()),
            );
            painter.rect_filled(
                rem_rect,
                CornerRadius::ZERO,
                palette.accent.linear_multiply(0.18),
            );
        }

        if x_cur > x0 {
            let w = (x_cur - x0).max(2.0).min(x1 - x0);
            let seg_rect = Rect::from_min_max(
                Pos2::new(x0, inner.top()),
                Pos2::new(x0 + w, inner.bottom()),
            );
            painter.rect_filled(seg_rect, CornerRadius::same(2), fill_color);
        }

        if seg.status == SegmentStatus::Active && x_cur > x0 && x_cur < x1 {
            painter.line_segment(
                [Pos2::new(x_cur, inner.top()), Pos2::new(x_cur, inner.bottom())],
                Stroke::new(2.0_f32, Color32::WHITE),
            );
        }

        if seg.start > 0 {
            painter.line_segment(
                [Pos2::new(x0, inner.top()), Pos2::new(x0, inner.bottom())],
                Stroke::new(1.0_f32, palette.bg_canvas),
            );
        }

        if let Some(hp) = hover_pos {
            if hp.x >= x0 && hp.x <= x1 {
                let pct = if seg.length() > 0 {
                    (seg.downloaded() as f64 / seg.length() as f64) * 100.0
                } else {
                    100.0
                };
                hovered_info = Some(format!(
                    "Part #{} ({:?})\nDownloaded: {} of {} ({:.1}%)",
                    seg.id + 1,
                    seg.status,
                    format_bytes(seg.downloaded()),
                    format_bytes(seg.length()),
                    pct
                ));
            }
        }
    }

    if let Some(tip) = hovered_info {
        response.on_hover_text(tip);
    }
}
