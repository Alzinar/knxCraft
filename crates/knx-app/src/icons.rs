//! The pictures of the entries. They are drawn here, because fonts lack fitting
//! symbols on some systems.

use eframe::egui;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};

use crate::program::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Building,
    Floor,
    Room,
    Line,
    Device,
    Folder,
    Group,
}

impl Icon {
    /// For the type of a place in the project.
    pub fn of_space(kind: &str) -> Self {
        match kind {
            "Building" | "BuildingPart" => Self::Building,
            "Floor" | "Stairway" => Self::Floor,
            _ => Self::Room,
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Building => Color32::from_rgb(0xF2, 0x7B, 0x35),
            Self::Floor => Color32::from_rgb(0xA8, 0x7B, 0x51),
            Self::Room => Color32::from_rgb(0x14, 0xA3, 0xA8),
            Self::Line => Color32::from_rgb(0x2F, 0xAD, 0x55),
            Self::Device => Color32::from_rgb(0x5B, 0x6B, 0x84),
            Self::Folder => Color32::from_rgb(0x3C, 0x9F, 0xEE),
            Self::Group => Color32::from_rgb(0x8B, 0x5C, 0xD6),
        }
    }
}

/// White on a tile with the color of the kind. So it looks right on every
/// background.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon) {
    let size = rect.width();
    let at = |x: f32, y: f32| rect.min + vec2(x * size, y * size);
    let fill = icon.color();
    let area = |points: Vec<Pos2>, color| {
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let block = |x0: f32, y0: f32, x1: f32, y1: f32, color| {
        painter.rect_filled(
            Rect::from_min_max(at(x0, y0), at(x1, y1)),
            0.06 * size,
            color,
        );
    };
    if icon == Icon::Folder {
        let back = Color32::from_rgb(0x23, 0x82, 0xD6);
        block(0.04, 0.14, 0.46, 0.5, back);
        block(0.04, 0.22, 0.96, 0.6, back);
        painter.rect_filled(
            Rect::from_min_max(at(0.04, 0.32), at(0.96, 0.88)),
            0.1 * size,
            fill,
        );
        return;
    }
    painter.rect_filled(rect, 0.24 * size, fill);
    let white = Color32::WHITE;
    let line = Stroke::new((0.08 * size).max(1.0), white);
    match icon {
        Icon::Building => {
            area(vec![at(0.5, 0.18), at(0.86, 0.5), at(0.14, 0.5)], white);
            block(0.25, 0.48, 0.75, 0.82, white);
            block(0.43, 0.58, 0.57, 0.82, fill);
        }
        Icon::Floor => {
            for top in [0.24, 0.45, 0.66] {
                block(0.2, top, 0.8, top + 0.12, white);
            }
        }
        Icon::Room => {
            block(0.29, 0.16, 0.71, 0.84, white);
            painter.circle_filled(at(0.61, 0.51), 0.06 * size, fill);
        }
        Icon::Line => {
            painter.line_segment([at(0.5, 0.35), at(0.5, 0.52)], line);
            painter.line_segment([at(0.27, 0.52), at(0.73, 0.52)], line);
            painter.line_segment([at(0.27, 0.52), at(0.27, 0.7)], line);
            painter.line_segment([at(0.73, 0.52), at(0.73, 0.7)], line);
            block(0.37, 0.16, 0.63, 0.38, white);
            block(0.15, 0.62, 0.39, 0.83, white);
            block(0.61, 0.62, 0.85, 0.83, white);
        }
        Icon::Device => {
            block(0.2, 0.2, 0.8, 0.8, white);
            let green = Color32::from_rgb(0x34, 0xC7, 0x59);
            painter.circle_filled(at(0.65, 0.35), 0.08 * size, green);
            painter.circle_stroke(at(0.47, 0.55), 0.14 * size, Stroke::new(line.width, fill));
        }
        Icon::Group => {
            painter.line_segment([at(0.3, 0.5), at(0.72, 0.28)], line);
            painter.line_segment([at(0.3, 0.5), at(0.72, 0.72)], line);
            painter.circle_filled(at(0.28, 0.5), 0.13 * size, white);
            painter.circle_filled(at(0.72, 0.28), 0.12 * size, white);
            painter.circle_filled(at(0.72, 0.72), 0.12 * size, white);
        }
        Icon::Folder => {}
    }
}

/// Small enough for the end of a row. `time` moves the one for programming.
pub fn paint_status(painter: &Painter, rect: Rect, status: Status, time: f64) {
    let (center, radius) = (rect.center(), rect.width() / 2.0);
    let white = Color32::WHITE;
    // A rim keeps it visible on a selected row.
    let disc = |color| {
        painter.circle(center, radius, color, Stroke::new(1.0, white));
    };
    let line = Stroke::new(1.5, white);
    let at = |x: f32, y: f32| center + vec2(x, y) * radius;
    match status {
        // An arrow down into the device.
        Status::Changed => {
            disc(Color32::from_rgb(0xF5, 0x8B, 0x00));
            painter.line_segment([at(0.0, -0.55), at(0.0, 0.1)], line);
            let tip = vec![at(-0.45, 0.02), at(0.45, 0.02), at(0.0, 0.58)];
            painter.add(Shape::convex_polygon(tip, white, Stroke::NONE));
        }
        // A clock.
        Status::Queued => {
            disc(Color32::from_rgb(0x7A, 0x83, 0x91));
            painter.line_segment([at(0.0, -0.55), at(0.0, 0.05)], line);
            painter.line_segment([at(0.0, 0.05), at(0.4, 0.25)], line);
        }
        Status::Programming => {
            disc(Color32::from_rgb(0x0A, 0x7A, 0xFF));
            let start = time as f32 * 5.0;
            let points = (0..=12).map(|step| {
                let angle = start + step as f32 * 0.36;
                at(0.52 * angle.cos(), 0.52 * angle.sin())
            });
            painter.add(Shape::line(points.collect(), line));
        }
        Status::Interrupted => {
            disc(Color32::from_rgb(0xE0, 0x35, 0x2B));
            painter.line_segment([at(0.0, -0.55), at(0.0, 0.12)], line);
            painter.circle_filled(at(0.0, 0.48), 0.9, white);
        }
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
