//! The pictures of the entries. They are drawn here, because fonts lack fitting
//! symbols on some systems.

use eframe::egui;
use egui::{Atom, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use knx_project::PlaceKind;

use crate::program::{Mark, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Building,
    BuildingPart,
    Floor,
    Stairway,
    Corridor,
    Room,
    DistributionBoard,
    Area,
    Ground,
    Line,
    Device,
    Folder,
    Group,
}

impl Icon {
    /// For the type of a place in the project.
    fn of_space(kind: &str) -> Self {
        match kind {
            "Building" => Self::Building,
            "BuildingPart" => Self::BuildingPart,
            "Floor" => Self::Floor,
            "Stairway" => Self::Stairway,
            "Corridor" => Self::Corridor,
            "DistributionBoard" => Self::DistributionBoard,
            "Area" => Self::Area,
            "Ground" => Self::Ground,
            _ => Self::Room,
        }
    }

    pub fn of_place(kind: &PlaceKind) -> Self {
        match kind {
            PlaceKind::Space(kind) => Self::of_space(kind),
            PlaceKind::Area | PlaceKind::Line => Self::Line,
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Building | Self::BuildingPart => Color32::from_rgb(0xF2, 0x7B, 0x35),
            Self::Floor | Self::Stairway => Color32::from_rgb(0xA8, 0x7B, 0x51),
            Self::Room | Self::Corridor => Color32::from_rgb(0x14, 0xA3, 0xA8),
            Self::DistributionBoard => Color32::from_rgb(0xD9, 0x4F, 0x5C),
            Self::Area | Self::Ground | Self::Line => Color32::from_rgb(0x2F, 0xAD, 0x55),
            Self::Device => Color32::from_rgb(0x5B, 0x6B, 0x84),
            Self::Folder => Color32::from_rgb(0x3C, 0x9F, 0xEE),
            Self::Group => Color32::from_rgb(0x8B, 0x5C, 0xD6),
        }
    }
}

/// Outlines in the color of the kind. On a colored background, `plain` replaces
/// that color.
pub fn paint_icon(ui: &Ui, rect: Rect, icon: Icon, plain: Option<Color32>) {
    let painter = ui.painter();
    let size = rect.width();
    let at = |(x, y): (f32, f32)| rect.min + vec2(x * size, y * size);
    let color = plain.unwrap_or_else(|| readable(ui, icon.color()));
    let line = Stroke::new((0.075 * size).max(1.2), color);
    let open = |points: &[(f32, f32)]| {
        let points = points.iter().copied().map(at).collect();
        painter.add(Shape::line(points, line));
    };
    let closed = |points: &[(f32, f32)]| {
        let points = points.iter().copied().map(at).collect();
        painter.add(Shape::closed_line(points, line));
    };
    let block = |from: (f32, f32), to: (f32, f32), corner: f32| {
        let area = Rect::from_min_max(at(from), at(to));
        painter.rect_stroke(area, corner * size, line, StrokeKind::Middle);
    };
    let circle = |center: (f32, f32), radius: f32| {
        painter.circle_stroke(at(center), radius * size, line);
    };
    match icon {
        Icon::Building => {
            open(&[(0.06, 0.5), (0.5, 0.1), (0.94, 0.5)]);
            open(&[(0.19, 0.4), (0.19, 0.9), (0.81, 0.9), (0.81, 0.4)]);
            open(&[(0.4, 0.9), (0.4, 0.62), (0.6, 0.62), (0.6, 0.9)]);
        }
        // A house with an extension.
        Icon::BuildingPart => {
            closed(&[
                (0.08, 0.9),
                (0.08, 0.36),
                (0.32, 0.12),
                (0.56, 0.36),
                (0.56, 0.9),
            ]);
            open(&[(0.56, 0.52), (0.92, 0.52), (0.92, 0.9), (0.56, 0.9)]);
        }
        // Two storeys, one above the other.
        Icon::Floor => {
            closed(&[(0.5, 0.14), (0.94, 0.37), (0.5, 0.6), (0.06, 0.37)]);
            open(&[(0.06, 0.62), (0.5, 0.85), (0.94, 0.62)]);
        }
        Icon::Stairway => open(&[
            (0.06, 0.88),
            (0.28, 0.88),
            (0.28, 0.64),
            (0.5, 0.64),
            (0.5, 0.4),
            (0.72, 0.4),
            (0.72, 0.16),
            (0.94, 0.16),
        ]),
        // The view along the walls to the other end.
        Icon::Corridor => {
            block((0.08, 0.1), (0.92, 0.9), 0.0);
            block((0.36, 0.34), (0.64, 0.66), 0.0);
            open(&[(0.08, 0.1), (0.36, 0.34)]);
            open(&[(0.92, 0.1), (0.64, 0.34)]);
            open(&[(0.08, 0.9), (0.36, 0.66)]);
            open(&[(0.92, 0.9), (0.64, 0.66)]);
        }
        // A cabinet with a flash.
        Icon::DistributionBoard => {
            block((0.14, 0.06), (0.86, 0.94), 0.1);
            open(&[(0.57, 0.24), (0.38, 0.52), (0.62, 0.52), (0.43, 0.78)]);
        }
        // The corners of a marked area.
        Icon::Area => {
            open(&[(0.1, 0.34), (0.1, 0.1), (0.34, 0.1)]);
            open(&[(0.66, 0.1), (0.9, 0.1), (0.9, 0.34)]);
            open(&[(0.9, 0.66), (0.9, 0.9), (0.66, 0.9)]);
            open(&[(0.34, 0.9), (0.1, 0.9), (0.1, 0.66)]);
        }
        // A tree.
        Icon::Ground => {
            circle((0.5, 0.36), 0.28);
            open(&[(0.5, 0.44), (0.5, 0.9)]);
            open(&[(0.16, 0.9), (0.84, 0.9)]);
        }
        // A door.
        Icon::Room => {
            open(&[(0.24, 0.9), (0.24, 0.1), (0.76, 0.1), (0.76, 0.9)]);
            open(&[(0.08, 0.9), (0.92, 0.9)]);
            painter.circle_filled(at((0.61, 0.52)), 0.06 * size, color);
        }
        Icon::Line => {
            block((0.35, 0.1), (0.65, 0.36), 0.06);
            block((0.07, 0.64), (0.37, 0.9), 0.06);
            block((0.63, 0.64), (0.93, 0.9), 0.06);
            open(&[(0.5, 0.36), (0.5, 0.5)]);
            open(&[(0.22, 0.64), (0.22, 0.5), (0.78, 0.5), (0.78, 0.64)]);
        }
        // A push button.
        Icon::Device => {
            block((0.1, 0.1), (0.9, 0.9), 0.16);
            circle((0.5, 0.5), 0.18);
        }
        Icon::Folder => closed(&[
            (0.06, 0.18),
            (0.36, 0.18),
            (0.47, 0.31),
            (0.94, 0.31),
            (0.94, 0.84),
            (0.06, 0.84),
        ]),
        Icon::Group => {
            open(&[(0.36, 0.43), (0.65, 0.28)]);
            open(&[(0.36, 0.57), (0.65, 0.72)]);
            circle((0.23, 0.5), 0.14);
            circle((0.78, 0.22), 0.14);
            circle((0.78, 0.78), 0.14);
        }
    }
}

/// To put before the text of a widget.
pub fn icon_atom(icon: Icon) -> Atom<'static> {
    Atom::paint(vec2(14.0, 14.0), move |ui, args| {
        paint_icon(ui, args.rect, icon, None);
    })
}

/// What a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Pause,
    Stop,
    Clear,
    ResetFilter,
}

/// To put before the text of a button. It has the color of the text, or `color`.
pub fn action_atom(action: Action, color: Option<Color32>) -> Atom<'static> {
    Atom::paint(vec2(12.0, 12.0), move |ui, args| {
        let color = color.unwrap_or(args.fallback_text_color);
        paint_action(ui.painter(), args.rect, action, color);
    })
}

fn paint_action(painter: &Painter, rect: Rect, action: Action, color: Color32) {
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * rect.width();
    let line = Stroke::new(1.3, color);
    let open = |points: &[(f32, f32)]| {
        let points = points.iter().map(|(x, y)| at(*x, *y)).collect();
        painter.add(Shape::line(points, line));
    };
    let fill = |from: Pos2, to: Pos2| {
        painter.rect_filled(Rect::from_min_max(from, to), 1.0, color);
    };
    match action {
        Action::Start => {
            let points = vec![at(0.2, 0.06), at(0.92, 0.5), at(0.2, 0.94)];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Action::Pause => {
            fill(at(0.16, 0.1), at(0.4, 0.9));
            fill(at(0.6, 0.1), at(0.84, 0.9));
        }
        Action::Stop => fill(at(0.12, 0.12), at(0.88, 0.88)),
        // A waste bin.
        Action::Clear => {
            open(&[(0.06, 0.24), (0.94, 0.24)]);
            open(&[(0.35, 0.24), (0.35, 0.06), (0.65, 0.06), (0.65, 0.24)]);
            open(&[(0.17, 0.24), (0.23, 0.96), (0.77, 0.96), (0.83, 0.24)]);
            open(&[(0.41, 0.42), (0.41, 0.78)]);
            open(&[(0.59, 0.42), (0.59, 0.78)]);
        }
        // A funnel with a cross.
        Action::ResetFilter => {
            open(&[
                (0.56, 0.62),
                (0.56, 0.52),
                (0.9, 0.08),
                (0.02, 0.08),
                (0.36, 0.52),
                (0.36, 0.94),
            ]);
            open(&[(0.62, 0.68), (0.94, 1.0)]);
            open(&[(0.94, 0.68), (0.62, 1.0)]);
        }
    }
}

/// Lighter on a dark background.
fn readable(ui: &Ui, color: Color32) -> Color32 {
    if ui.visuals().dark_mode {
        color.lerp_to_gamma(Color32::WHITE, 0.25)
    } else {
        color
    }
}

/// Small enough for the end of a row. `time` moves the one for programming.
pub fn paint_status(ui: &Ui, rect: Rect, status: Status, plain: Option<Color32>, time: f64) {
    let painter = ui.painter();
    let line_width = 1.3;
    let (center, radius) = (rect.center(), (rect.width() - line_width) / 2.0);
    let color = plain.unwrap_or_else(|| {
        let color = match status {
            Status::Changed => Color32::from_rgb(0xE8, 0x7A, 0x00),
            Status::Queued => Color32::from_rgb(0x7A, 0x83, 0x91),
            Status::Programming => Color32::from_rgb(0x0A, 0x7A, 0xFF),
            Status::Interrupted => Color32::from_rgb(0xE0, 0x35, 0x2B),
        };
        readable(ui, color)
    });
    let line = Stroke::new(line_width, color);
    let at = |x: f32, y: f32| center + vec2(x, y) * radius;
    if status != Status::Programming {
        painter.circle_stroke(center, radius, line);
    }
    match status {
        // An arrow down into the device.
        Status::Changed => {
            painter.line_segment([at(0.0, -0.52), at(0.0, 0.48)], line);
            let tip = vec![at(-0.4, 0.1), at(0.0, 0.5), at(0.4, 0.1)];
            painter.add(Shape::line(tip, line));
        }
        // A clock.
        Status::Queued => {
            let hands = vec![at(0.0, -0.55), at(0.0, 0.05), at(0.4, 0.28)];
            painter.add(Shape::line(hands, line));
        }
        // A ring with a gap that turns.
        Status::Programming => {
            let start = time as f32 * 5.0;
            let points = (0..=20).map(|step| {
                let angle = start + step as f32 * 0.24;
                at(angle.cos(), angle.sin())
            });
            painter.add(Shape::line(points.collect(), line));
            painter.circle_filled(center, 0.25 * radius, color);
        }
        Status::Interrupted => {
            painter.line_segment([at(0.0, -0.55), at(0.0, 0.12)], line);
            painter.circle_filled(at(0.0, 0.48), 0.9, color);
        }
    }
}

/// The result of a step.
pub fn paint_mark(ui: &Ui, rect: Rect, mark: Mark) {
    let painter = ui.painter();
    let (center, radius) = (rect.center(), rect.width() / 2.0 - 0.7);
    let at = |x: f32, y: f32| center + vec2(x, y) * radius;
    let color = match mark {
        Mark::Done => readable(ui, Color32::from_rgb(0x1F, 0x9D, 0x45)),
        Mark::Failed => readable(ui, Color32::from_rgb(0xE0, 0x35, 0x2B)),
        Mark::Current => ui.visuals().selection.bg_fill,
        Mark::Waiting | Mark::Active => ui.visuals().weak_text_color(),
    };
    let line = Stroke::new(1.3, color);
    painter.circle_stroke(center, radius, line);
    match mark {
        Mark::Done => {
            let check = vec![at(-0.42, 0.05), at(-0.1, 0.38), at(0.45, -0.32)];
            painter.add(Shape::line(check, line));
        }
        Mark::Failed => {
            painter.line_segment([at(-0.35, -0.35), at(0.35, 0.35)], line);
            painter.line_segment([at(-0.35, 0.35), at(0.35, -0.35)], line);
        }
        Mark::Current => {
            painter.circle_filled(center, 0.45 * radius, color);
        }
        Mark::Waiting | Mark::Active => {}
    }
}

pub fn paint_arrow(painter: &Painter, center: Pos2, is_open: bool, color: Color32) {
    let points = if is_open {
        [pos2(-3.5, -1.8), pos2(0.0, 1.8), pos2(3.5, -1.8)]
    } else {
        [pos2(-1.8, -3.5), pos2(1.8, 0.0), pos2(-1.8, 3.5)]
    };
    let points = points.map(|point| center + point.to_vec2()).to_vec();
    painter.add(Shape::line(points, Stroke::new(1.5, color)));
}

/// A frame around the icon of a button that is on.
pub fn paint_choice(painter: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    painter.rect(rect, 6.0, fill, stroke, StrokeKind::Inside);
}
