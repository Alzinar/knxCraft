//! A tree that draws only its visible rows, so that large projects stay fast.

use std::collections::HashSet;

use eframe::egui;
use egui::{
    Align, Color32, EventFilter, Id, Key, Modifiers, Painter, Pos2, Rect, Response, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, WidgetInfo, pos2, vec2,
};

use crate::model::Selection;

const INDENT: f32 = 14.0;
const ARROW: f32 = 16.0;
const ICON: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Building,
    Room,
    Line,
    Device,
    Folder,
    Group,
}

pub struct Node {
    /// Unique within the tree.
    pub key: String,
    /// `None` if there is nothing to show in the editor.
    pub target: Option<Selection>,
    pub label: String,
    pub icon: Icon,
    pub children: Vec<Node>,
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    open: HashSet<String>,
    /// The row that the user chose last. A device can have several rows.
    current: Option<String>,
    scroll_to_current: bool,
}

struct Row<'a> {
    node: &'a Node,
    depth: usize,
    is_open: bool,
}

impl Tree {
    pub fn open(&mut self, key: &str) {
        self.open.insert(key.to_owned());
    }

    /// Opens the entries above the target and scrolls to it.
    pub fn reveal(&mut self, target: &Selection) {
        let mut path = Vec::new();
        if find(&self.nodes, target, &mut path) {
            self.current = path.pop();
            self.open.extend(path);
            self.scroll_to_current = true;
        }
    }

    /// Gives the new selection, if the user made one. `menu` adds the entries of
    /// the context menu for a row, or for the empty part.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id_salt: &str,
        selection: &Selection,
        menu: &mut dyn FnMut(&mut Ui, Option<&Selection>),
    ) -> Option<Selection> {
        let id = ui.scope_id().with(id_salt);
        let mut rows = Vec::new();
        visible_rows(&self.nodes, &self.open, 0, &mut rows);
        let current = rows.iter().position(|row| {
            row.node.target.as_ref().is_none_or(|t| t == selection)
                && Some(&row.node.key) == self.current.as_ref()
        });

        let area = ui.available_rect_before_wrap();
        // Behind the rows, for the context menu in the empty part.
        let background = ui.interact(area, id, Sense::click());
        background.context_menu(|ui| menu(ui, None));

        let mut chosen = None;
        let mut toggled = None;
        if background.has_focus() {
            let filter = EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
            let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
            let last = rows.len().saturating_sub(1);
            if pressed(Key::ArrowDown) {
                chosen = Some(current.map_or(0, |index| (index + 1).min(last)));
            }
            if pressed(Key::ArrowUp) {
                chosen = Some(current.map_or(0, |index| index.saturating_sub(1)));
            }
            if let Some(index) = current {
                let row = &rows[index];
                if pressed(Key::ArrowRight) && !row.node.children.is_empty() {
                    if row.is_open {
                        chosen = Some(index + 1);
                    } else {
                        toggled = Some(index);
                    }
                }
                if pressed(Key::ArrowLeft) {
                    if row.is_open {
                        toggled = Some(index);
                    } else {
                        chosen = rows[..index].iter().rposition(|r| r.depth < row.depth);
                    }
                }
            }
            if chosen.is_some() {
                self.scroll_to_current = true;
            }
        }

        let height = ui.text_style_height(&TextStyle::Body) + 6.0;
        let to_show = if self.scroll_to_current {
            chosen.or(current)
        } else {
            None
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(id_salt)
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                ui.set_height(height * rows.len() as f32);
                let origin = ui.max_rect().min;
                let width = ui.max_rect().width();
                let place = |index: usize| {
                    let top = origin + vec2(0.0, height * index as f32);
                    Rect::from_min_size(top, vec2(width, height))
                };
                if let Some(index) = to_show.filter(|index| *index < rows.len()) {
                    ui.scroll_to_rect(place(index), None::<Align>);
                    self.scroll_to_current = false;
                }
                let first = (viewport.min.y / height).max(0.0) as usize;
                let last = (viewport.max.y / height).ceil().max(0.0) as usize;
                for (index, row) in rows.iter().enumerate().take(last).skip(first) {
                    let is_selected = row.node.target.as_ref() == Some(selection);
                    let (response, on_arrow) =
                        show_row(ui, id.with(&row.node.key), place(index), row, is_selected);
                    response.context_menu(|ui| menu(ui, row.node.target.as_ref()));
                    let has_children = !row.node.children.is_empty();
                    if response.clicked() {
                        ui.memory_mut(|memory| memory.request_focus(id));
                        if has_children && (on_arrow || row.node.target.is_none()) {
                            toggled = Some(index);
                        } else {
                            chosen = Some(index);
                        }
                    }
                    if response.double_clicked() && has_children && !on_arrow {
                        toggled = Some(index);
                    }
                }
            });
        if rows.is_empty() {
            return None;
        }

        if let Some(index) = toggled {
            let key = &rows[index].node.key;
            if !self.open.remove(key) {
                self.open.insert(key.clone());
            }
        }
        let node = rows[chosen?].node;
        self.current = Some(node.key.clone());
        node.target.clone()
    }
}

fn find(nodes: &[Node], target: &Selection, path: &mut Vec<String>) -> bool {
    for node in nodes {
        path.push(node.key.clone());
        if node.target.as_ref() == Some(target) || find(&node.children, target, path) {
            return true;
        }
        path.pop();
    }
    false
}

fn visible_rows<'a>(
    nodes: &'a [Node],
    open: &HashSet<String>,
    depth: usize,
    rows: &mut Vec<Row<'a>>,
) {
    for node in nodes {
        let is_open = !node.children.is_empty() && open.contains(&node.key);
        rows.push(Row {
            node,
            depth,
            is_open,
        });
        if is_open {
            visible_rows(&node.children, open, depth + 1, rows);
        }
    }
}

/// Also tells whether the pointer is on the arrow.
fn show_row(ui: &Ui, id: Id, rect: Rect, row: &Row, is_selected: bool) -> (Response, bool) {
    let response = ui.interact(rect, id, Sense::CLICK);
    response.widget_info(|| {
        WidgetInfo::selected(
            egui::accesskit::Role::TreeItem,
            ui.is_enabled(),
            is_selected,
            &row.node.label,
        )
    });
    let visuals = ui.visuals();
    let color = if is_selected {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    let painter = ui.painter();
    if is_selected {
        painter.rect_filled(rect, 3.0, visuals.selection.bg_fill);
    } else if response.hovered() {
        painter.rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
    }

    let left = rect.left() + 2.0 + INDENT * row.depth as f32;
    let arrow = Rect::from_min_size(pos2(left, rect.top()), vec2(ARROW, rect.height()));
    if !row.node.children.is_empty() {
        paint_arrow(painter, arrow.center(), row.is_open, color);
    }
    let icon = Rect::from_center_size(
        pos2(arrow.right() + ICON / 2.0, rect.center().y),
        vec2(ICON, ICON),
    );
    paint_icon(painter, icon, row.node.icon, color);

    let start = icon.right() + 5.0;
    let font = TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple_singleline(row.node.label.clone(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - start).max(0.0));
    let galley = painter.layout_job(job);
    let is_cut = galley.elided;
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(start, top), galley, color);

    let on_arrow = response
        .interact_pointer_pos()
        .is_some_and(|pointer| arrow.contains(pointer));
    let response = if is_cut {
        response.on_hover_text(&row.node.label)
    } else {
        response
    };
    (response, on_arrow)
}

fn paint_arrow(painter: &Painter, center: Pos2, is_open: bool, color: Color32) {
    let points = if is_open {
        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
    };
    let points = points.map(|offset| center + offset).to_vec();
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Drawn here, because fonts lack fitting symbols on some systems.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.2, color);
    let at = |x: f32, y: f32| rect.min + vec2(x * rect.width(), y * rect.height());
    let outline = |points: Vec<Pos2>| {
        painter.add(Shape::closed_line(points, stroke));
    };
    let square = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let square = Rect::from_min_max(at(x0, y0), at(x1, y1));
        painter.rect_stroke(square, 1.0, stroke, StrokeKind::Middle);
    };
    match icon {
        Icon::Building => {
            outline(vec![
                at(0.5, 0.05),
                at(0.95, 0.45),
                at(0.82, 0.45),
                at(0.82, 0.95),
                at(0.18, 0.95),
                at(0.18, 0.45),
                at(0.05, 0.45),
            ]);
            painter.line_segment([at(0.5, 0.65), at(0.5, 0.95)], stroke);
        }
        Icon::Room => {
            square(0.2, 0.08, 0.8, 0.92);
            painter.circle_filled(at(0.64, 0.52), 1.2, color);
        }
        Icon::Line => {
            square(0.35, 0.05, 0.65, 0.32);
            square(0.05, 0.68, 0.35, 0.95);
            square(0.65, 0.68, 0.95, 0.95);
            painter.line_segment([at(0.5, 0.32), at(0.5, 0.5)], stroke);
            painter.line_segment([at(0.2, 0.5), at(0.8, 0.5)], stroke);
            painter.line_segment([at(0.2, 0.5), at(0.2, 0.68)], stroke);
            painter.line_segment([at(0.8, 0.5), at(0.8, 0.68)], stroke);
        }
        Icon::Device => {
            square(0.12, 0.12, 0.88, 0.88);
            painter.circle_stroke(rect.center(), rect.width() * 0.17, stroke);
        }
        Icon::Folder => outline(vec![
            at(0.05, 0.15),
            at(0.4, 0.15),
            at(0.5, 0.3),
            at(0.95, 0.3),
            at(0.95, 0.88),
            at(0.05, 0.88),
        ]),
        Icon::Group => {
            painter.circle_stroke(at(0.25, 0.5), rect.width() * 0.17, stroke);
            painter.circle_stroke(at(0.75, 0.5), rect.width() * 0.17, stroke);
            painter.line_segment([at(0.42, 0.5), at(0.58, 0.5)], stroke);
        }
    }
}
