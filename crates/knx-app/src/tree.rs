//! A tree that draws only its visible rows, so that large projects stay fast.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use eframe::egui;
use egui::{
    Align, Color32, DragAndDrop, EventFilter, Id, Key, Modifiers, Rect, Response, ScrollArea,
    Sense, Stroke, StrokeKind, TextStyle, Ui, WidgetInfo, pos2, vec2,
};

use crate::drag::DraggedObject;
use crate::icons::{Icon, paint_arrow, paint_icon, paint_status};
use crate::model::Selection;
use crate::program::Status;
use crate::style::inactive_selection;
use crate::texts::Texts;

const INDENT: f32 = 14.0;
const ARROW: f32 = 16.0;
const ICON: f32 = 16.0;
const STATUS: f32 = 14.0;
/// Next to the rows.
const MARGIN: f32 = 6.0;
/// Seconds until a row opens while something is held above it.
const HOLD: f64 = 0.6;
/// Height of the part at the edge that scrolls while something is held there.
const EDGE: f32 = 24.0;
const SCROLL_STEP: f32 = 8.0;

pub struct Node {
    /// Unique within the tree.
    pub key: String,
    /// `None` if there is nothing to show in the editor.
    pub target: Option<Selection>,
    pub label: String,
    pub icon: Icon,
    /// The device itself, or those that use the group address, by ID.
    pub devices: Vec<(String, Option<Status>)>,
    /// The one that matters most of these devices and of those below.
    pub status: Option<Status>,
    pub children: Vec<Node>,
}

impl Node {
    /// The IDs of the devices here and below that have a status, each once.
    pub fn marked_devices(&self) -> Vec<&str> {
        let (mut found, mut known) = (Vec::new(), HashSet::new());
        self.collect(&mut |id, _| {
            if known.insert(id) {
                found.push(id);
            }
        });
        found
    }

    fn collect<'a>(&'a self, found: &mut dyn FnMut(&'a str, Status)) {
        for (id, status) in &self.devices {
            if let Some(status) = status {
                found(id, *status);
            }
        }
        for child in &self.children {
            child.collect(found);
        }
    }

    fn mark(&mut self, statuses: &HashMap<String, Status>) -> Option<Status> {
        for (id, status) in &mut self.devices {
            *status = statuses.get(id).copied();
        }
        let own = self.devices.iter().map(|(_, status)| *status);
        let below = self.children.iter_mut().map(|child| child.mark(statuses));
        self.status = own.chain(below).max().flatten();
        self.status
    }
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    open: HashSet<String>,
    /// The row that the user chose last. A device can have several rows.
    current: Option<String>,
    scroll_to_current: bool,
    /// The closed row that something is held above, and since when.
    held_above: Option<(String, f64)>,
}

/// What the user can do with the rows of a tree besides selecting them.
pub trait Actions {
    /// Whether the context menu of a row, or of the empty part, has entries.
    fn has_menu(&self, node: Option<&Node>) -> bool;

    fn show_menu(&mut self, ui: &mut Ui, node: Option<&Node>);

    /// Whether something that is being dragged can be dropped on a row.
    fn can_drop(&mut self, _row: &Response, _node: &Node) -> bool {
        false
    }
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

    /// Shows these statuses next to the devices and everything above them.
    pub fn mark(&mut self, statuses: &HashMap<String, Status>) {
        for node in &mut self.nodes {
            node.mark(statuses);
        }
    }

    /// Gives the new selection, if the user made one.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        id_salt: &str,
        selection: &Selection,
        actions: &mut dyn Actions,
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
        if actions.has_menu(None) {
            background.context_menu(|ui| actions.show_menu(ui, None));
        }

        let mut chosen = None;
        let mut toggled = None;
        let is_dragging = DragAndDrop::has_payload_of_type::<DraggedObject>(ui.ctx());
        let mut held_above = None;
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

        let height = ui.text_style_height(&TextStyle::Body) + 8.0;
        let has_focus = background.has_focus();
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
                if is_dragging {
                    scroll_at_edge(ui, area);
                }
                let first = (viewport.min.y / height).max(0.0) as usize;
                let last = (viewport.max.y / height).ceil().max(0.0) as usize;
                for (index, row) in rows.iter().enumerate().take(last).skip(first) {
                    let look = match row.node.target.as_ref() == Some(selection) {
                        false => Look::Plain,
                        true if has_focus => Look::Focused,
                        true => Look::Selected,
                    };
                    let (response, on_arrow) =
                        show_row(ui, t, id.with(&row.node.key), place(index), row, look);
                    if actions.has_menu(Some(row.node)) {
                        response.context_menu(|ui| actions.show_menu(ui, Some(row.node)));
                    }
                    let has_children = !row.node.children.is_empty();
                    if is_dragging && response.contains_pointer() && has_children && !row.is_open {
                        held_above = Some(index);
                    }
                    if actions.can_drop(&response, row.node) {
                        let place = place(index).shrink2(vec2(MARGIN, 1.0));
                        let stroke = Stroke::new(2.0, ui.visuals().selection.bg_fill);
                        ui.painter()
                            .rect_stroke(place, 6.0, stroke, StrokeKind::Inside);
                    }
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

        // Opens a row while something is held above it.
        let now = ui.input(|input| input.time);
        self.held_above = held_above.map(|index| {
            let key = &rows[index].node.key;
            let old = self.held_above.take().filter(|(old, _)| old == key);
            old.unwrap_or_else(|| (key.clone(), now))
        });
        if let Some((_, since)) = &self.held_above {
            if now - since >= HOLD {
                toggled = held_above;
                self.held_above = None;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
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

/// Scrolls while something is held near the upper or lower edge.
fn scroll_at_edge(ui: &Ui, area: Rect) {
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    if !area.contains(pointer) {
        return;
    }
    let delta = if pointer.y < area.top() + EDGE {
        SCROLL_STEP
    } else if pointer.y > area.bottom() - EDGE {
        -SCROLL_STEP
    } else {
        return;
    };
    ui.scroll_with_delta(vec2(0.0, delta));
    ui.ctx().request_repaint_after(Duration::from_millis(20));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    /// Selected, while the user works somewhere else.
    Selected,
    Focused,
}

/// Also tells whether the pointer is on the arrow.
fn show_row(ui: &Ui, t: &Texts, id: Id, rect: Rect, row: &Row, look: Look) -> (Response, bool) {
    let node = row.node;
    let response = ui.interact(rect, id, Sense::CLICK);
    response.widget_info(|| {
        let (role, is_enabled) = (egui::accesskit::Role::TreeItem, ui.is_enabled());
        WidgetInfo::selected(role, is_enabled, look != Look::Plain, &node.label)
    });
    let visuals = ui.visuals();
    let (color, arrow_color) = if look == Look::Focused {
        let color = visuals.selection.stroke.color;
        (color, color)
    } else {
        (visuals.text_color(), visuals.weak_text_color())
    };
    let plain = (look == Look::Focused).then_some(color);
    let painter = ui.painter();
    let fill = match look {
        Look::Focused => Some(visuals.selection.bg_fill),
        Look::Selected => Some(inactive_selection(visuals)),
        Look::Plain => None,
    };
    if let Some(fill) = fill {
        painter.rect_filled(rect.shrink2(vec2(MARGIN, 0.0)), 6.0, fill);
    }

    let left = rect.left() + MARGIN + 2.0 + INDENT * row.depth as f32;
    let arrow = Rect::from_min_size(pos2(left, rect.top()), vec2(ARROW, rect.height()));
    if !node.children.is_empty() {
        paint_arrow(painter, arrow.center(), row.is_open, arrow_color);
    }
    let center = pos2(arrow.right() + ICON / 2.0, rect.center().y);
    paint_icon(
        ui,
        Rect::from_center_size(center, vec2(ICON, ICON)),
        node.icon,
        plain,
    );

    let mut right = rect.right() - MARGIN - 6.0;
    if let Some(status) = node.status {
        let center = pos2(right - STATUS / 2.0, rect.center().y);
        let place = Rect::from_center_size(center, vec2(STATUS, STATUS));
        right = place.left() - 5.0;
        show_status(ui, t, id.with("status"), place, node, status, plain);
    }

    let start = arrow.right() + ICON + 6.0;
    let font = TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple_singleline(node.label.clone(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - start).max(0.0));
    let galley = painter.layout_job(job);
    let is_cut = galley.elided;
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(start, top), galley, color);

    let on_arrow = response
        .interact_pointer_pos()
        .is_some_and(|pointer| arrow.contains(pointer));
    let on_status = ui.rect_contains_pointer(Rect::everything_right_of(right));
    let response = if is_cut && !on_status {
        response.on_hover_text(&node.label)
    } else {
        response
    };
    (response, on_arrow)
}

fn show_status(
    ui: &Ui,
    t: &Texts,
    id: Id,
    place: Rect,
    node: &Node,
    status: Status,
    plain: Option<Color32>,
) {
    let time = ui.input(|input| input.time);
    if status == Status::Programming {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    paint_status(ui, place, status, plain, time);
    let text = t.status(status);
    let response = ui.interact(place.expand(3.0), id, Sense::hover());
    response
        .widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Image, ui.is_enabled(), text));
    response.on_hover_ui(|ui| {
        if matches!(node.target, Some(Selection::Device(_))) {
            ui.label(text);
            return;
        }
        // How many of the devices below have which status.
        let mut counts: BTreeMap<Status, HashSet<&str>> = BTreeMap::new();
        node.collect(&mut |id, status| {
            counts.entry(status).or_default().insert(id);
        });
        for (status, devices) in counts.iter().rev() {
            let count = t.device_count(devices.len());
            ui.label(format!("{}: {count}", t.status(*status)));
        }
    });
}
