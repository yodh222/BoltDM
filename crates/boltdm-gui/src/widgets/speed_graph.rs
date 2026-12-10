use crate::theme::{format_speed, Palette};
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

/// Real-time filled area sparkline showing recent download speed with clear readable labels.
pub fn show_speed_graph(ui: &mut Ui, history: &[u64], palette: &Palette, height: f32) {
    let desired = Vec2::new(ui.available_width().max(140.0), height);
    let (rect, _response) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(8), palette.bg_input);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, palette.border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(8.0, 8.0));
    let max_val = history.iter().copied().max().unwrap_or(0).max(1024);

    // Subtle mid gridline
    let mid_y = inner.center().y;
    painter.line_segment(
        [Pos2::new(inner.left(), mid_y), Pos2::new(inner.right(), mid_y)],
        Stroke::new(0.8_f32, palette.border.linear_multiply(0.65)),
    );

    // Crisp peak label top-right
    let peak_label = format!(
        "Peak: {}",
        format_speed(history.iter().copied().max().unwrap_or(0))
    );
    painter.text(
        Pos2::new(inner.right() - 2.0, inner.top()),
        Align2::RIGHT_TOP,
        peak_label,
        FontId::proportional(12.5),
        palette.text_secondary,
    );

    if history.len() < 2 {
        painter.text(
            inner.center(),
            Align2::CENTER_CENTER,
            "Speed graph will appear while downloading",
            FontId::proportional(13.0),
            palette.text_secondary,
        );
        return;
    }

    let n = history.len();
    let step_x = inner.width() / (n - 1) as f32;
    let mut line_pts = Vec::with_capacity(n);

    for (i, &val) in history.iter().enumerate() {
        let x = inner.left() + step_x * i as f32;
        let norm = (val as f32 / max_val as f32).clamp(0.0, 1.0);
        let y = inner.bottom() - norm * (inner.height() - 18.0);
        line_pts.push(Pos2::new(x, y));
    }

    let fill_color = Color32::from_rgba_unmultiplied(
        palette.accent.r(),
        palette.accent.g(),
        palette.accent.b(),
        52,
    );
    for pair in line_pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let poly = vec![
            p0,
            p1,
            Pos2::new(p1.x, inner.bottom()),
            Pos2::new(p0.x, inner.bottom()),
        ];
        painter.add(Shape::convex_polygon(poly, fill_color, Stroke::NONE));
    }

    painter.add(Shape::line(
        line_pts.clone(),
        Stroke::new(2.0_f32, palette.accent),
    ));

    if let Some(&last) = line_pts.last() {
        painter.circle_filled(last, 3.5, palette.accent);
        painter.circle_stroke(last, 5.0, Stroke::new(1.2_f32, Color32::WHITE));
    }
}
