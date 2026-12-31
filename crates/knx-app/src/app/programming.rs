//! The part of the app that programs devices.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use eframe::egui;
use egui::{Context, Ui};
use knx_project::{Device, Error, GroupAddressStyle, Loaded, ProjectFile};

use super::{App, Command, Dialog, Open};
use crate::model::device_label;
use crate::program::{
    Answer, Check, Checked, Event, Item, Mark, Plan, ProgramForm, Progress, RowState, State,
    Status, check, program,
};
use crate::style::main_button;
use crate::texts::Texts;

/// What is known about the devices, besides the project itself.
#[derive(Default)]
pub struct Devices {
    /// What ETS or KnxCraft had loaded when the project was opened.
    original: HashMap<String, Loaded>,
    /// The same for the version that is shown.
    loaded: HashMap<String, Loaded>,
    /// What devices have in memory that were programmed or checked since then.
    programmed: HashMap<String, State>,
    /// Attempts that have failed halfway.
    interrupted: HashMap<String, Box<Plan>>,
    /// The file on disk does not say yet what the devices have now.
    is_unsaved: bool,
}

impl Devices {
    pub fn new(file: &ProjectFile) -> Self {
        let original = file.loaded_parts();
        Self {
            loaded: original.clone(),
            original,
            ..Self::default()
        }
    }

    pub fn is_unsaved(&self) -> bool {
        self.is_unsaved
    }

    pub fn is_saved(&mut self) {
        self.is_unsaved = false;
    }

    /// Whether a file has to be saved differently because of the devices.
    pub fn have_news(&self) -> bool {
        !self.programmed.is_empty() || !self.interrupted.is_empty()
    }

    /// Names of the devices that do not work and that KnxCraft can only repair
    /// as long as the project is open. New devices can always be loaded again.
    fn not_repeatable(&self) -> impl Iterator<Item = String> {
        let plans = self.interrupted.values().filter(|plan| !plan.is_new());
        plans.map(|plan| plan.label.clone())
    }

    pub fn show(&mut self, file: &ProjectFile) {
        self.loaded = file.loaded_parts();
    }

    /// Whether the settings and the links in the device are those of the project.
    /// `original` is the device when the project was opened.
    pub fn loaded(&self, device: &Device, original: Option<&Device>) -> Option<Loaded> {
        let mut loaded = *self.loaded.get(&device.id)?;
        if self.interrupted.contains_key(&device.id) {
            loaded.application |= self.programmed.contains_key(&device.id);
            (loaded.parameters, loaded.group_objects) = (false, false);
        } else if let Some(state) = self.programmed.get(&device.id) {
            // Only now if the device was a new one.
            (loaded.address, loaded.application) = (true, true);
            loaded.parameters = device.has_same_settings(&state.device);
            loaded.group_objects = device.has_same_objects(&state.device);
        } else if let (Some(was_loaded), Some(original)) = (self.original.get(&device.id), original)
        {
            // An edit clears the notes in the file. They are right again when the
            // user has set everything back.
            loaded.parameters |= was_loaded.parameters && device.has_same_settings(original);
            loaded.group_objects |= was_loaded.group_objects && device.has_same_objects(original);
        }
        Some(loaded)
    }

    /// Whether nothing was loaded into this device yet.
    pub fn is_new(&self, id: &str) -> bool {
        let loaded = self.loaded.get(id);
        !self.programmed.contains_key(id) && loaded.is_some_and(|loaded| !loaded.application)
    }

    fn is_changed(&self, device: &Device, original: Option<&Device>) -> bool {
        let Some(loaded) = self.loaded(device, original) else {
            return false;
        };
        if loaded.application {
            return !(loaded.parameters && loaded.group_objects);
        }
        // Nothing is loaded into a new device, so the project does not count
        // that as a change, unless it was added just now.
        original.is_none_or(|original| {
            !(device.has_same_settings(original) && device.has_same_objects(original))
        })
    }
}

/// Devices that are being programmed in the background.
pub struct Running {
    progress: Progress,
    is_stopped: Arc<AtomicBool>,
}

impl Open {
    /// The project with the information which devices are up to date.
    pub(super) fn file_to_save(&self) -> Result<ProjectFile, Error> {
        let mut file = (*self.file).clone();
        let devices = &self.devices;
        for device in &self.model.devices {
            let id = &device.id;
            let Some(loaded) = devices.loaded(device, self.original_model.device(id)) else {
                continue;
            };
            if devices.loaded.get(id) == Some(&loaded) {
                continue;
            }
            let was_loaded = devices.loaded.get(id).is_some_and(|l| l.application);
            if loaded.application && !was_loaded {
                file.set_all_loaded(id)?;
            }
            file.set_not_loaded(id)?;
            if loaded.parameters {
                file.set_parameters_loaded(id)?;
            }
            if loaded.group_objects {
                file.set_links_loaded(id)?;
            }
        }
        Ok(file)
    }

    fn status(&self, running: Option<&Running>, device: &Device) -> Option<Status> {
        let id = &device.id;
        if let Some(running) = running {
            let row = running.progress.rows.iter().find(|row| row.id == *id);
            match row.map(|row| &row.state) {
                Some(RowState::Active(_) | RowState::Button(_)) => {
                    return Some(Status::Programming);
                }
                Some(RowState::Waiting) => return Some(Status::Queued),
                _ => {}
            }
        }
        if self.devices.interrupted.contains_key(id) {
            return Some(Status::Interrupted);
        }
        let is_changed = self
            .devices
            .is_changed(device, self.original_model.device(id));
        is_changed.then_some(Status::Changed)
    }
}

impl App {
    /// Shows in the trees what is going on with the devices.
    pub(super) fn mark_devices(&mut self) {
        let Some(open) = &mut self.open else { return };
        let devices = open.model.devices.iter().filter_map(|device| {
            let status = open.status(self.running.as_ref(), device)?;
            Some((device.id.clone(), status))
        });
        let statuses: HashMap<_, _> = devices.collect();
        for tree in [&mut open.buildings, &mut open.topology, &mut open.groups] {
            tree.mark(&statuses);
        }
        let loaded = self.editor.device().and_then(|id| {
            let device = open.model.device(id)?;
            open.devices.loaded(device, open.original_model.device(id))
        });
        if let Some(loaded) = loaded {
            self.editor.set_loaded(loaded);
        }
    }

    /// Asks how to reach the bus. After that, the devices are checked.
    pub(super) fn ask_for_programming(&mut self, ctx: &Context, ids: &[String]) {
        let Some(open) = &self.open else { return };
        if self.running.is_some() {
            return;
        }
        let wanted = |id: &&String| {
            let device = open.model.device(id);
            let is_marked = device.is_some_and(|device| open.status(None, device).is_some());
            is_marked || open.devices.is_new(id)
        };
        let ids = ids.iter().filter(wanted).map(|id| {
            let label = open.model.device(id).map(device_label);
            (id.clone(), label.unwrap_or_default())
        });
        let ids: Vec<_> = ids.collect();
        if ids.is_empty() {
            return;
        }
        let interfaces = open.model.devices.iter().filter(|device| {
            let tunnels = open.file.secure_tunnels(&device.address);
            tunnels.is_ok_and(|tunnels| !tunnels.is_empty())
        });
        let interfaces = interfaces.map(|device| (device.address.clone(), device_label(device)));
        let names = open.model.devices.iter();
        let names = names.map(|device| (device.address.clone(), device_label(device)));
        let mut form = ProgramForm::new(
            ids,
            self.connection.clone(),
            interfaces.collect(),
            names.collect(),
        );
        if let Some(finder) = &self.finder {
            form.search(ctx, Arc::clone(finder));
        }
        self.dialog = Some(Dialog::Program(Box::new(form)));
    }

    pub(super) fn answer_program(&mut self, ctx: &Context, answer: Answer) {
        match answer {
            Answer::Check => self.check_devices(ctx),
            Answer::Program(plans) => self.program_devices(ctx, plans),
            Answer::Close => {
                if let Some(Dialog::Program(form)) = &self.dialog {
                    form.is_cancelled.store(true, Ordering::Relaxed);
                }
                self.dialog = None;
                // News from the thread that still runs do not count any more.
                self.last_run += 1;
            }
        }
    }

    /// Runs `job` in the background. It reports through the function it gets.
    fn run_on_bus(&mut self, ctx: &Context, job: impl FnOnce(&dyn Fn(Event)) + Send + 'static) {
        self.last_run += 1;
        let run = self.last_run;
        let (sender, ctx) = (self.events_sender.clone(), ctx.clone());
        thread::spawn(move || {
            job(&move |event| {
                let _ = sender.send((run, event));
                ctx.request_repaint();
            });
        });
    }

    fn check_devices(&mut self, ctx: &Context) {
        let (Some(open), Some(Dialog::Program(form))) = (&mut self.open, &mut self.dialog) else {
            return;
        };
        let interface = match form.connection.interface(&open.file) {
            Ok(interface) => interface,
            Err(problem) => return form.ask_again(problem),
        };
        self.connection = form.connection.clone();
        let items = form.devices.iter().filter_map(|id| {
            let devices = &mut open.devices;
            let position = open.model.position(id)?;
            let device = &open.model.devices[position];
            let original = open.original_model.position(id);
            let original = original.map(|position| &open.original_model.devices[position]);
            let loaded = devices.loaded(device, original.map(|original| &**original));
            Some(Item {
                label: device_label(device),
                device: Arc::clone(device),
                loaded: loaded.unwrap_or_default(),
                original: original.map(Arc::clone),
                original_loaded: devices.original.get(id).copied().unwrap_or_default(),
                programmed: devices.programmed.get(id).cloned(),
                interrupted: devices.interrupted.get(id).cloned(),
            })
        });
        let items: Vec<_> = items.collect();
        let is_cancelled = Arc::clone(&form.is_cancelled);
        let (file, original) = (Arc::clone(&open.file), Arc::clone(&open.original_file));
        form.connecting();
        self.run_on_bus(ctx, move |send| {
            check(items, &file, &original, &interface, &is_cancelled, send);
        });
    }

    fn program_devices(&mut self, ctx: &Context, plans: Vec<Plan>) {
        let Some(Dialog::Program(form)) = self.dialog.take() else {
            return;
        };
        let Some(open) = &self.open else { return };
        // The keys were there for the check just now.
        let Ok(interface) = self.connection.interface(&open.file) else {
            return;
        };
        let is_stopped = Arc::new(AtomicBool::new(false));
        self.status.clear();
        self.running = Some(Running {
            progress: Progress::new(&plans, &form),
            is_stopped: Arc::clone(&is_stopped),
        });
        self.run_on_bus(ctx, move |send| {
            /// Reports the end even if the thread crashes.
            struct End<'a>(&'a dyn Fn(Event));
            impl Drop for End<'_> {
                fn drop(&mut self) {
                    (self.0)(Event::Ended);
                }
            }
            let _end = End(send);
            program(plans, &interface, &is_stopped, send);
        });
        self.dialog = Some(Dialog::Progress);
        self.mark_devices();
    }

    pub(super) fn handle_events(&mut self) {
        let mut has_news = false;
        while let Ok((run, event)) = self.events.try_recv() {
            if run == self.last_run {
                self.handle_event(event);
                has_news = true;
            }
        }
        if has_news {
            self.mark_devices();
        }
    }

    fn handle_event(&mut self, event: Event) {
        let t = self.language.texts();
        let form = match &mut self.dialog {
            Some(Dialog::Program(form)) => Some(form),
            _ => None,
        };
        match event {
            Event::Checking(index) => {
                if let Some(form) = form {
                    form.set_reading(index, Mark::Active);
                }
            }
            Event::Read(index, is_read) => {
                if let Some(form) = form {
                    form.set_reading(index, if is_read { Mark::Done } else { Mark::Failed });
                }
            }
            Event::NotConnected(problem) => {
                if let Some(form) = form {
                    form.ask_again(problem);
                }
            }
            Event::Checked(found) => {
                if let Some(open) = &mut self.open {
                    open.note_up_to_date(&found);
                }
                if let Some(form) = form {
                    form.checked(found);
                }
            }
            Event::Button(id, button) => self.set_row(&id, RowState::Button(button)),
            Event::Addressed(id) => self.set_row(&id, RowState::Waiting),
            Event::Started(id) => self.set_row(&id, RowState::Active(None)),
            Event::Step(step) => {
                if let Some(running) = &mut self.running {
                    running.progress.set_step(step);
                }
            }
            Event::Finished(plan, result) => {
                let (Some(open), Some(running)) = (&mut self.open, &mut self.running) else {
                    return;
                };
                let devices = &mut open.devices;
                match result {
                    Ok(()) => {
                        running.progress.set(&plan.id, RowState::Done);
                        devices.interrupted.remove(&plan.id);
                        devices.programmed.insert(plan.id, plan.state);
                        devices.is_unsaved = true;
                    }
                    Err(problem) => {
                        running.progress.set(&plan.id, RowState::Failed(problem));
                        if plan.started {
                            devices.interrupted.insert(plan.id.clone(), plan);
                            devices.is_unsaved = true;
                        }
                    }
                }
            }
            Event::Ended => {
                let Some(Running { mut progress, .. }) = self.running.take() else {
                    return;
                };
                progress.end();
                let (done, count) = (progress.count_done(), progress.rows.len());
                self.status = format!("{} {done} / {count}", t.programmed);
                if matches!(self.dialog, Some(Dialog::Progress)) {
                    self.dialog = Some(Dialog::Result(progress));
                } else {
                    self.results = Some(progress);
                }
            }
        }
    }

    fn set_row(&mut self, id: &str, state: RowState) {
        if let Some(running) = &mut self.running {
            running.progress.set(id, state);
        }
    }

    /// What is being done. Returns whether to go on without the dialog.
    pub(super) fn show_progress(ui: &mut Ui, t: &Texts, running: &Running) -> bool {
        running.progress.show(ui, t, None, (None, None), |ui| {
            let is_hidden = ui.button(t.in_background).clicked();
            running.stop_button(ui, t);
            is_hidden
        })
    }

    /// How it went. Returns what the user has chosen: to save, or only to close.
    pub(super) fn show_results(
        ui: &mut Ui,
        t: &Texts,
        progress: &Progress,
        style: Option<GroupAddressStyle>,
    ) -> Option<bool> {
        let done = progress.count_done();
        let heading = if done == progress.rows.len() {
            t.result_good
        } else {
            t.not_programmed
        };
        let hint = (done > 0).then_some(t.save_hint);
        progress.show(ui, t, style, (Some(heading), hint), |ui| {
            if done > 0 && ui.add(main_button(ui, t.save_project)).clicked() {
                return Some(true);
            }
            ui.button(t.close).clicked().then_some(false)
        })
    }

    /// Whether the project has to stay open. Tells the user why.
    pub(super) fn is_kept_open(&mut self, command: &Command) -> bool {
        let t = self.language.texts();
        if self.running.is_some() {
            self.message(t.still_programming, t.still_programming_text.to_owned());
            return true;
        }
        let Some(open) = &self.open else { return false };
        let mut labels: Vec<_> = open.devices.not_repeatable().collect();
        if self.may_leave_interrupted || labels.is_empty() {
            return false;
        }
        labels.sort();
        self.dialog = Some(Dialog::Interrupted {
            command: command.clone(),
            devices: labels,
        });
        true
    }

    pub(super) fn has_work_with_devices(&self) -> bool {
        let open = self.open.as_ref();
        self.running.is_some()
            || open.is_some_and(|open| open.devices.not_repeatable().next().is_some())
    }

    /// Returns whether the user wants to see more.
    pub(super) fn programming_bar(ui: &mut Ui, t: &Texts, running: &Running) -> bool {
        ui.spinner();
        let progress = &running.progress;
        let (index, label) = match progress.current() {
            Some((index, row)) => (index, row.label.as_str()),
            None => (0, ""),
        };
        let what = if progress.is_waiting_for_button() {
            t.waiting_for_button
        } else {
            t.programming
        };
        let count = progress.rows.len();
        ui.label(format!("{what} {label} ({} / {count})", index + 1));
        running.stop_button(ui, t);
        ui.button(t.details).clicked()
    }
}

impl Running {
    fn stop_button(&self, ui: &mut Ui, t: &Texts) {
        let is_waiting = self.progress.is_waiting_for_button();
        if self.is_stopped.load(Ordering::Relaxed) {
            ui.weak(if is_waiting { t.cancelling } else { t.stopping });
            return;
        }
        let is_clicked = if is_waiting {
            ui.button(t.cancel).clicked()
        } else {
            self.progress.has_waiting() && ui.button(t.stop).clicked()
        };
        if is_clicked {
            self.is_stopped.store(true, Ordering::Relaxed);
        }
    }
}

impl Open {
    fn note_up_to_date(&mut self, found: &[Checked]) {
        for checked in found {
            if let Ok(Check::UpToDate(state)) = &checked.result {
                let devices = &mut self.devices;
                devices.programmed.insert(checked.id.clone(), state.clone());
                devices.is_unsaved = true;
            }
        }
    }
}
