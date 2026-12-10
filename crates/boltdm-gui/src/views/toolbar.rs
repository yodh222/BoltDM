use crate::theme::Palette;
use egui::{Align, Button, Color32, Layout, Margin, RichText, TextEdit, Ui, Vec2};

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
    ui_scale_percent: u16,
    palette: &Palette,
) -> Option<ToolbarAction> {
    let mut action = None;
    let h = 34.0;

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), h),
        Layout::left_to_right(Align::Center),
        |ui| {
            // One calm primary action; batch controls deliberately remain secondary.
            let add_btn = Button::new(
                RichText::new("New download")
                    .size(14.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(palette.accent_bg)
            .min_size(Vec2::new(132.0, h));
            if ui
                .add(add_btn)
                .on_hover_text("Add a new download link (Shortcut: Ctrl+N)")
                .clicked()
            {
                action = Some(ToolbarAction::OpenAddDialog);
            }

            if ui
                .add(Button::new(RichText::new("Start all").size(13.5)).min_size(Vec2::new(78.0, h)))
                .on_hover_text("Resume all paused downloads")
                .clicked()
            {
                action = Some(ToolbarAction::ResumeAll);
            }

            if ui
                .add(Button::new(RichText::new("Pause all").size(13.5)).min_size(Vec2::new(80.0, h)))
                .on_hover_text("Pause all running downloads")
                .clicked()
            {
                action = Some(ToolbarAction::PauseAll);
            }

            if ui
                .add(
                    Button::new(RichText::new("Clear done").size(13.5))
                        .min_size(Vec2::new(92.0, h)),
                )
                .on_hover_text("Clear finished items from this list (your files stay safe on disk)")
                .clicked()
            {
                action = Some(ToolbarAction::ClearCompleted);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::new(RichText::new("Settings").size(13.5))
                            .min_size(Vec2::new(78.0, h)),
                    )
                    .on_hover_text("Open folder, speed, browser sync, and text size settings")
                    .clicked()
                {
                    action = Some(ToolbarAction::OpenSettings);
                }

                let theme_lbl = if dark_mode { "Light" } else { "Dark" };
                if ui
                    .add(Button::new(RichText::new(theme_lbl).size(13.5)).min_size(Vec2::new(64.0, h)))
                    .on_hover_text("Switch between Dark and Light screen colors")
                    .clicked()
                {
                    action = Some(ToolbarAction::ToggleTheme);
                }

                // Text sizing is available in Settings; the command bar remains uncluttered.
                let _ = ui_scale_percent;
                let search_w = (ui.available_width() - 12.0).clamp(170.0, 250.0);
                ui.add_sized(
                    Vec2::new(search_w, h),
                    TextEdit::singleline(search_query)
                        .hint_text("Search files...")
                        .margin(Margin::symmetric(10, 8))
                        .vertical_align(Align::Center),
                );
            });
        },
    );

    action
}
