//! Colors and fonts. The look follows the Finder: a gray sidebar, white content,
//! and blue for what is selected.

use eframe::egui;
use egui::style::WidgetVisuals;
use egui::{
    Color32, Context, CornerRadius, FontFamily, IntoAtoms, Stroke, TextStyle, Theme, Ui, Visuals,
    vec2,
};

use crate::icons::{Action, action_atom};

/// Of the sidebar, which is not white.
pub fn sidebar(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(0x2A, 0x2A, 0x2D)
    } else {
        Color32::from_rgb(0xEE, 0xEF, 0xF2)
    }
}

/// Behind a selected row while the user works somewhere else.
pub fn inactive_selection(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_white_alpha(32)
    } else {
        Color32::from_black_alpha(26)
    }
}

/// Bold text, in the font of the system where that is possible.
pub fn title(ui: &Ui, text: &str, size: f32) -> egui::RichText {
    let family = FontFamily::Name("bold".into());
    let is_there = ui.fonts(|fonts| fonts.definitions().families.contains_key(&family));
    let text = egui::RichText::new(text).size(size).strong();
    if is_there { text.family(family) } else { text }
}

/// For the button that a dialog is about.
pub fn main_button(ui: &Ui, text: &str) -> egui::Button<'static> {
    let text = egui::RichText::new(text).color(ui.visuals().selection.stroke.color);
    main_button_with(ui, text)
}

/// The same with an icon before the text.
pub fn main_action(ui: &Ui, action: Action, text: &str) -> egui::Button<'static> {
    let color = ui.visuals().selection.stroke.color;
    let text = egui::RichText::new(text).color(color);
    main_button_with(ui, (action_atom(action, Some(color)), text))
}

fn main_button_with(ui: &Ui, content: impl IntoAtoms<'static>) -> egui::Button<'static> {
    let selection = &ui.visuals().selection;
    egui::Button::new(content)
        .fill(selection.bg_fill)
        .stroke(Stroke::NONE)
}

/// Shows which text field gets what the user types.
pub fn mark_focus(ctx: &Context) {
    let field = ctx
        .memory(|memory| memory.focused())
        .filter(|_| ctx.text_edit_focused());
    let Some(field) = field.and_then(|id| ctx.read_response(id)) else {
        return;
    };
    let color = ctx
        .global_style()
        .visuals
        .selection
        .bg_fill
        .gamma_multiply(0.7);
    let painter = ctx.layer_painter(field.layer_id);
    let painter = painter.with_clip_rect(field.interact_rect.expand(3.0));
    let (rect, stroke) = (field.rect.expand(1.0), Stroke::new(2.0, color));
    painter.rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Middle);
}

pub fn apply(ctx: &Context) {
    #[cfg(target_os = "macos")]
    if let Some(fonts) = system_fonts() {
        ctx.set_fonts(fonts);
    }
    for (theme, visuals) in [(Theme::Light, light()), (Theme::Dark, dark())] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals;
            style.spacing.button_padding = vec2(8.0, 3.0);
            style.spacing.interact_size.y = 22.0;
            style.spacing.menu_margin = egui::Margin::same(5);
            for (name, size) in [
                (TextStyle::Body, 13.0),
                (TextStyle::Button, 13.0),
                (TextStyle::Small, 11.0),
                (TextStyle::Heading, 19.0),
            ] {
                if let Some(font) = style.text_styles.get_mut(&name) {
                    font.size = size;
                }
            }
        });
    }
}

struct Palette {
    content: Color32,
    text: Color32,
    strong: Color32,
    line: Color32,
    button: Color32,
    button_line: Color32,
    hovered: Color32,
    pressed: Color32,
    field: Color32,
    accent: Color32,
}

fn light() -> Visuals {
    let gray = Color32::from_gray;
    let palette = Palette {
        content: Color32::WHITE,
        text: gray(0x26),
        strong: gray(0x0A),
        line: gray(0xDC),
        button: Color32::WHITE,
        button_line: gray(0xCB),
        hovered: gray(0xF0),
        pressed: gray(0xE2),
        field: Color32::WHITE,
        accent: Color32::from_rgb(0x0A, 0x64, 0xDC),
    };
    let mut visuals = visuals(Visuals::light(), &palette);
    visuals.warn_fg_color = Color32::from_rgb(0xA8, 0x55, 0x00);
    visuals.error_fg_color = Color32::from_rgb(0xC6, 0x28, 0x1E);
    visuals
}

fn dark() -> Visuals {
    let gray = Color32::from_gray;
    let palette = Palette {
        content: gray(0x1E),
        text: gray(0xDE),
        strong: gray(0xFA),
        line: gray(0x3A),
        button: gray(0x3C),
        button_line: gray(0x50),
        hovered: gray(0x48),
        pressed: gray(0x55),
        field: gray(0x28),
        accent: Color32::from_rgb(0x0A, 0x5F, 0xD0),
    };
    let mut visuals = visuals(Visuals::dark(), &palette);
    visuals.warn_fg_color = Color32::from_rgb(0xFF, 0xB3, 0x40);
    visuals.error_fg_color = Color32::from_rgb(0xFF, 0x6B, 0x60);
    visuals
}

fn visuals(mut visuals: Visuals, palette: &Palette) -> Visuals {
    let rounded = CornerRadius::same(5);
    let set = |widget: &mut WidgetVisuals, fill, line, text| {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, line);
        widget.fg_stroke = Stroke::new(1.0, text);
        widget.corner_radius = rounded;
        widget.expansion = 0.0;
    };
    let widgets = &mut visuals.widgets;
    let Palette { text, strong, .. } = *palette;
    set(
        &mut widgets.noninteractive,
        palette.content,
        palette.line,
        text,
    );
    set(
        &mut widgets.inactive,
        palette.button,
        palette.button_line,
        text,
    );
    set(
        &mut widgets.hovered,
        palette.hovered,
        palette.button_line,
        strong,
    );
    set(
        &mut widgets.active,
        palette.pressed,
        palette.button_line,
        strong,
    );
    set(
        &mut widgets.open,
        palette.hovered,
        palette.button_line,
        strong,
    );
    visuals.selection.bg_fill = palette.accent;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.hyperlink_color = if visuals.dark_mode {
        Color32::from_rgb(0x5A, 0xA9, 0xFF)
    } else {
        palette.accent
    };
    visuals.panel_fill = palette.content;
    visuals.window_fill = palette.content;
    visuals.window_stroke = Stroke::new(1.0, palette.line);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(7);
    visuals.text_edit_bg_color = Some(palette.field);
    visuals.extreme_bg_color = palette.field;
    visuals.faint_bg_color = if visuals.dark_mode {
        Color32::from_white_alpha(8)
    } else {
        Color32::from_rgb(0xF5, 0xF6, 0xF8)
    };
    visuals
}

/// The font of macOS, with the ones of egui for symbols that it lacks.
#[cfg(target_os = "macos")]
fn system_fonts() -> Option<egui::FontDefinitions> {
    use std::sync::Arc;

    use egui::FontData;
    use egui::epaint::text::VariationCoords;

    let content = std::fs::read("/System/Library/Fonts/SFNS.ttf").ok()?;
    let regular = FontData::from_owned(content);
    let mut bold = regular.clone();
    bold.tweak.coords = VariationCoords::new([(b"wght", 600.0)]);
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("system".to_owned(), Arc::new(regular));
    fonts
        .font_data
        .insert("system bold".to_owned(), Arc::new(bold));
    let family = fonts.families.get_mut(&FontFamily::Proportional)?;
    let others = family.clone();
    family.insert(0, "system".to_owned());
    let bold = [vec!["system bold".to_owned()], others].concat();
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    Some(fonts)
}
