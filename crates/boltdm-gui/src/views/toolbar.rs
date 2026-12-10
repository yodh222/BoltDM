use crate::theme::Palette;
use egui::{Align, Button, Color32, Layout, RichText, TextEdit, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarAction {
    OpenAddDialog,
    ResumeAll,
    PauseAll,
    ClearCompleted,
    ToggleTheme,
    OpenSettings,
}

pub fn show_toolbar(
    ui: &mut Ui,
    search_query: &mut String,
    dark_mode: bool,
    palette: &Palette,
) -> Option<ToolbarAction> {
    let mut action = None;

    ui.horizontal_centered(|ui| {
        // Primary accent CTA: + Add URL
        let add_btn = Button::new(RichText::new("+ Add URL").strong().color(Color32::WHITE))
            .fill(palette.accent)
            .min_size(Vec2::new(96.0, 30.0));
        if ui
            .add(add_btn)
            .on_hover_text("Add new download (Ctrl+N)")
            .clicked()
        {
            action = Some(ToolbarAction::OpenAddDialog);
        }

        ui.add_space(4.0);

        if ui
            .add(Button::new("Resume All").min_size(Vec2::new(0.0, 30.0)))
            .clicked()
        {
            action = Some(ToolbarAction::ResumeAll);
        }

        if ui
            .add(Button::new("Pause All").min_size(Vec2::new(0.0, 30.0)))
            .clicked()
        {
            action = Some(ToolbarAction::PauseAll);
        }

        if ui
            .add(Button::new("Clear Done").min_size(Vec2::new(0.0, 30.0)))
            .on_hover_text("Remove completed entries from list (keeps files on disk)")
            .clicked()
        {
            action = Some(ToolbarAction::ClearCompleted);
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(Button::new("Settings").min_size(Vec2::new(0.0, 30.0)))
                .clicked()
            {
                action = Some(ToolbarAction::OpenSettings);
            }

            let theme_lbl = if dark_mode { "Light" } else { "Dark" };
            if ui
                .add(Button::new(theme_lbl).min_size(Vec2::new(0.0, 30.0)))
                .on_hover_text("Toggle Dark / Light Theme")
                .clicked()
            {
                action = Some(ToolbarAction::ToggleTheme);
            }

            ui.add_space(4.0);
            ui.add_sized(
                Vec2::new(210.0, 28.0),
                TextEdit::singleline(search_query).hint_text("Search downloads..."),
            );
        });
    });

    action
}
