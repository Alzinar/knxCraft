//! Input fields that make an edit when the user leaves them.

use std::collections::HashMap;

use eframe::egui;
use egui::{ComboBox, Context, Id, Key, TextEdit, Ui};

use crate::edit::Edit;

/// What the user has entered and the project does not have yet, by field.
#[derive(Default)]
pub struct Fields {
    drafts: HashMap<String, Draft>,
}

struct Draft {
    text: String,
    state: State,
    edit: Edit,
    /// Value when the user began.
    before: String,
    /// When the field was shown the last time.
    frame: u64,
}

#[derive(PartialEq, Eq)]
enum State {
    Typing,
    /// The edit is being made.
    Sent,
    /// Why the value is not allowed.
    Invalid(String),
}

impl Fields {
    /// A field for text. With more than one row, it takes line breaks. `label`
    /// is the text that names it. `check` gives the reason if the value is not
    /// allowed.
    #[expect(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        ui: &mut Ui,
        key: &str,
        label: Id,
        current: &str,
        (width, rows): (f32, usize),
        make: impl Fn(String) -> Edit,
        check: impl Fn(&str) -> Option<String>,
    ) -> Option<Edit> {
        let frame = ui.ctx().cumulative_frame_nr();
        let draft = self.drafts.get(key);
        let mut text = draft.map_or(current, |draft| &draft.text).to_owned();
        let field = match rows {
            0 | 1 => TextEdit::singleline(&mut text),
            _ => TextEdit::multiline(&mut text).desired_rows(rows),
        };
        let field = field.id_salt(key).desired_width(width);
        let response = ui.add(field).labelled_by(label);
        if response.changed() {
            // An edit that is still being made counts as made.
            let before = match draft {
                Some(draft) if draft.state == State::Sent => &draft.text,
                Some(draft) => &draft.before,
                None => current,
            };
            let draft = Draft {
                before: before.to_owned(),
                edit: make(text.clone()),
                text,
                state: State::Typing,
                frame,
            };
            self.drafts.insert(key.to_owned(), draft);
        }
        let draft = self.drafts.get_mut(key)?;
        draft.frame = frame;
        let mut edit = None;
        if response.lost_focus() {
            if ui.input(|input| input.key_pressed(Key::Escape)) || draft.text == draft.before {
                self.drafts.remove(key);
                return None;
            }
            if draft.state == State::Typing {
                draft.state = match check(&draft.text) {
                    Some(reason) => State::Invalid(reason),
                    None => {
                        edit = Some(draft.edit.clone());
                        State::Sent
                    }
                };
            }
        }
        if let State::Invalid(reason) = &draft.state {
            ui.colored_label(ui.visuals().error_fg_color, reason);
        }
        edit
    }

    pub fn check_box(
        &mut self,
        ui: &mut Ui,
        key: &str,
        label: Id,
        current: bool,
        make: impl Fn(String) -> Edit,
    ) -> Option<Edit> {
        let draft = self.drafts.get(key);
        let mut is_set = draft.map_or(current, |draft| draft.text == "1");
        let response = ui.checkbox(&mut is_set, "").labelled_by(label);
        let value = if is_set { "1" } else { "0" };
        let is_changed = response.changed();
        is_changed.then(|| self.send(ui, key, value, make(value.to_owned())))
    }

    /// `choices` are pairs of value and text. `current` is the shown text.
    #[expect(clippy::too_many_arguments)]
    pub fn choice(
        &mut self,
        ui: &mut Ui,
        key: &str,
        label: Id,
        current: &str,
        choices: &[(String, String)],
        width: f32,
        make: impl Fn(String) -> Edit,
    ) -> Option<Edit> {
        let shown = self.drafts.get(key).map_or(current, |draft| &draft.text);
        let mut chosen = None;
        ComboBox::from_id_salt(key)
            .width(width)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (value, text) in choices {
                    let is_current = text == shown;
                    if ui.selectable_label(is_current, text).clicked() && !is_current {
                        chosen = Some((value, text));
                    }
                }
            })
            .response
            .labelled_by(label);
        let (value, text) = chosen?;
        Some(self.send(ui, key, text, make(value.clone())))
    }

    /// Shows the new value until the edit is made.
    fn send(&mut self, ui: &Ui, key: &str, text: &str, edit: Edit) -> Edit {
        let draft = Draft {
            text: text.to_owned(),
            state: State::Sent,
            edit: edit.clone(),
            before: String::new(),
            frame: ui.ctx().cumulative_frame_nr(),
        };
        self.drafts.insert(key.to_owned(), draft);
        edit
    }

    /// The edits of fields that the user did not leave, but that are not shown
    /// any more. Call this at the end of each frame.
    pub fn leave_hidden(&mut self, ctx: &Context) -> Vec<Edit> {
        let frame = ctx.cumulative_frame_nr();
        self.drafts
            .retain(|_, draft| draft.frame == frame || !matches!(draft.state, State::Invalid(_)));
        self.take(|draft| draft.frame != frame)
    }

    /// The edits of all fields, also of the one in which the user types.
    pub fn leave_all(&mut self) -> Vec<Edit> {
        self.take(|_| true)
    }

    fn take(&mut self, test: impl Fn(&Draft) -> bool) -> Vec<Edit> {
        let drafts = self.drafts.values_mut();
        drafts
            .filter(|draft| draft.state == State::Typing && draft.text != draft.before)
            .filter(|draft| test(draft))
            .map(|draft| {
                draft.state = State::Sent;
                draft.edit.clone()
            })
            .collect()
    }

    /// The edits have been made or have failed, so show the project again.
    pub fn settle(&mut self) {
        self.drafts.retain(|_, draft| draft.state != State::Sent);
    }

    /// Whether the user has entered something that would get lost.
    pub fn has_input(&self) -> bool {
        self.drafts
            .values()
            .any(|draft| draft.state == State::Typing && draft.text != draft.before)
    }
}
