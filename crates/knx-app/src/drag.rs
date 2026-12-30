//! Links a group object by dragging it from the page of its device onto a group
//! address in the tree.

use std::sync::Arc;

use eframe::egui;
use egui::{Area, Context, CursorIcon, DragAndDrop, Frame, Id, Order, Response, RichText, vec2};

use crate::edit::{Edit, LinkId};
use crate::forms::fits;
use crate::model::{Model, Selection};
use crate::texts::Texts;
use crate::tree::Node;

/// The group object that hangs on the pointer.
pub struct DraggedObject {
    pub device: String,
    pub object: String,
    pub size: String,
    pub label: String,
}

/// What the pointer is above while something is dragged.
#[derive(Default)]
pub struct Drop {
    /// The user has let go here.
    pub edit: Option<Edit>,
    is_allowed: bool,
    /// Why it cannot be dropped here.
    reason: Option<&'static str>,
}

impl Drop {
    /// Returns whether the object can be dropped on this row.
    pub fn check(&mut self, t: &Texts, model: &Model, row: &Response, node: &Node) -> bool {
        let Some(Selection::Group(group)) = &node.target else {
            return false;
        };
        let Some(dragged) = row.dnd_hover_payload::<DraggedObject>() else {
            return false;
        };
        let mut uses = model.uses(group).iter().map(|usage| model.object(*usage));
        let is_linked =
            uses.any(|(device, object)| device.id == dragged.device && object.id == dragged.object);
        self.reason = if is_linked {
            Some(t.already_linked)
        } else if !fits(model.group_size(group), &dragged.size) {
            Some(t.other_size)
        } else {
            None
        };
        self.is_allowed = self.reason.is_none();
        if self.is_allowed && row.dnd_release_payload::<DraggedObject>().is_some() {
            self.edit = Some(Edit::Link(LinkId {
                device: dragged.device.clone(),
                object: dragged.object.clone(),
                group: group.clone(),
            }));
        }
        self.is_allowed
    }

    /// Shows the dragged object next to the pointer.
    pub fn show(&self, ctx: &Context) {
        let dragged: Option<Arc<DraggedObject>> = DragAndDrop::payload(ctx);
        let (Some(dragged), Some(pointer)) = (dragged, ctx.pointer_interact_pos()) else {
            return;
        };
        ctx.set_cursor_icon(match (self.is_allowed, self.reason) {
            (true, _) => CursorIcon::Copy,
            (_, Some(_)) => CursorIcon::NotAllowed,
            _ => CursorIcon::Grabbing,
        });
        Area::new(Id::unique("dragged object"))
            .order(Order::Tooltip)
            .interactable(false)
            .fixed_pos(pointer + vec2(14.0, 10.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.label(&dragged.label);
                    if let Some(reason) = self.reason {
                        let color = ui.visuals().warn_fg_color;
                        ui.label(RichText::new(reason).small().color(color));
                    }
                });
            });
    }
}
