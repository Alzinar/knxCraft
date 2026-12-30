//! The part of the app that programs devices.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use eframe::egui;
use egui::{Context, Ui};
use knx_project::{Device, Error, Loaded, ProjectFile};

use super::{App, Command, Dialog, Open};
use crate::model::device_label;
use crate::program::{
    Answer, Check, Checked, Event, Item, Plan, Problem, ProgramForm, State, Status, check, program,
};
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

    pub fn show(&mut self, file: &ProjectFile) {
        self.loaded = file.loaded_parts();
    }

    /// Whether the settings and the links in the device are those of the project.
    pub fn loaded(&self, device: &Device) -> Option<Loaded> {
        let mut loaded = *self.loaded.get(&device.id)?;
        if self.interrupted.contains_key(&device.id) {
            (loaded.parameters, loaded.group_objects) = (false, false);
        } else if let Some(state) = self.programmed.get(&device.id) {
            loaded.parameters = device.has_same_settings(&state.device);
            loaded.group_objects = device.has_same_objects(&state.device);
        }
        Some(loaded)
    }

    fn is_changed(&self, device: &Device, original: Option<&Device>) -> bool {
        let Some(loaded) = self.loaded(device) else {
            return false;
        };
        if loaded.application {
            return !(loaded.parameters && loaded.group_objects);
        }
        // Nothing is loaded into a new device, so the project does not count
        // that as a change.
        original.is_some_and(|original| {
            !(device.has_same_settings(original) && device.has_same_objects(original))
        })
    }
}

/// Devices that are being programmed in the background.
pub struct Running {
    waiting: VecDeque<String>,
    current: Option<String>,
    count: usize,
    done: usize,
    /// The devices that were not programmed, with the reason.
    failures: Vec<(String, Problem)>,
    is_stopped: Arc<AtomicBool>,
}

impl Open {
    /// The project with the information which devices are up to date.
    pub(super) fn file_to_save(&self) -> Result<ProjectFile, Error> {
        let mut file = (*self.file).clone();
        let devices = &self.devices;
        for id in devices.programmed.keys().chain(devices.interrupted.keys()) {
            let Some(device) = self.model.device(id) else {
                continue;
            };
            let Some(loaded) = devices.loaded(device) else {
                continue;
            };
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
            if running.current.as_ref() == Some(id) {
                return Some(Status::Programming);
            }
            if running.waiting.contains(id) {
                return Some(Status::Queued);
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
            open.devices.loaded(device)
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
            device.is_some_and(|device| open.status(None, device).is_some())
        };
        let ids: Vec<_> = ids.iter().filter(wanted).cloned().collect();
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
            let original = open.original_model.position(id)?;
            Some(Item {
                label: device_label(device),
                device: Arc::clone(device),
                loaded: devices.loaded.get(id).copied().unwrap_or_default(),
                original: Arc::clone(&open.original_model.devices[original]),
                original_loaded: devices.original.get(id).copied().unwrap_or_default(),
                programmed: devices.programmed.get(id).cloned(),
                interrupted: devices.interrupted.get(id).cloned(),
            })
        });
        let items: Vec<_> = items.collect();
        let is_cancelled = Arc::clone(&form.is_cancelled);
        let (file, original) = (Arc::clone(&open.file), Arc::clone(&open.original_file));
        form.checking(0);
        self.run_on_bus(ctx, move |send| {
            check(items, &file, &original, &interface, &is_cancelled, send);
        });
    }

    fn program_devices(&mut self, ctx: &Context, plans: Vec<Plan>) {
        self.dialog = None;
        let Some(open) = &self.open else { return };
        // The keys were there for the check just now.
        let Ok(interface) = self.connection.interface(&open.file) else {
            return;
        };
        let is_stopped = Arc::new(AtomicBool::new(false));
        self.status.clear();
        self.running = Some(Running {
            waiting: plans.iter().map(|plan| plan.id.clone()).collect(),
            current: None,
            count: plans.len(),
            done: 0,
            failures: Vec::new(),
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
                    form.checking(index);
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
            Event::Started(id) => {
                if let Some(running) = &mut self.running {
                    running.waiting.retain(|waiting| *waiting != id);
                    running.current = Some(id);
                }
            }
            Event::Finished(plan, result) => {
                let (Some(open), Some(running)) = (&mut self.open, &mut self.running) else {
                    return;
                };
                running.waiting.retain(|waiting| *waiting != plan.id);
                running.current = None;
                let devices = &mut open.devices;
                match result {
                    Ok(()) => {
                        running.done += 1;
                        devices.interrupted.remove(&plan.id);
                        devices.programmed.insert(plan.id, plan.state);
                        devices.is_unsaved = true;
                    }
                    Err(problem) => {
                        running.failures.push((plan.label.clone(), problem));
                        if plan.started {
                            devices.interrupted.insert(plan.id.clone(), plan);
                            devices.is_unsaved = true;
                        }
                    }
                }
            }
            Event::Ended => {
                let style = self.style();
                let Some(running) = self.running.take() else {
                    return;
                };
                self.status = format!("{} {} / {}", t.programmed, running.done, running.count);
                let lines = running
                    .failures
                    .iter()
                    .map(|(label, problem)| format!("{label}\n{}", t.problem(problem, style)));
                let mut lines: Vec<_> = lines.collect();
                if running.done + running.failures.len() < running.count {
                    // Only after a crash of the thread.
                    lines.push(t.unexpected_end.to_owned());
                }
                if !lines.is_empty() {
                    self.report = Some(lines.join("\n\n"));
                }
            }
        }
    }

    /// Whether the project has to stay open. Tells the user why.
    pub(super) fn is_kept_open(&mut self, command: &Command) -> bool {
        let t = self.language.texts();
        if self.running.is_some() {
            self.message(t.still_programming, t.still_programming_text.to_owned());
            return true;
        }
        let Some(open) = &self.open else { return false };
        if self.may_leave_interrupted || open.devices.interrupted.is_empty() {
            return false;
        }
        let interrupted = open.devices.interrupted.values();
        let mut labels: Vec<_> = interrupted.map(|plan| plan.label.clone()).collect();
        labels.sort();
        self.dialog = Some(Dialog::Interrupted {
            command: command.clone(),
            devices: labels,
        });
        true
    }

    pub(super) fn has_work_with_devices(&self) -> bool {
        let open = self.open.as_ref();
        self.running.is_some() || open.is_some_and(|open| !open.devices.interrupted.is_empty())
    }

    pub(super) fn programming_bar(&self, ui: &mut Ui, t: &Texts, running: &Running) {
        ui.spinner();
        let model = self.open.as_ref().map(|open| &open.model);
        let current = running.current.as_ref();
        let device = current.and_then(|id| model?.device(id));
        let label = device.map(device_label).unwrap_or_default();
        let position = running.done + running.failures.len() + 1;
        let position = position.min(running.count);
        ui.label(format!(
            "{} {label} ({position} / {})",
            t.programming, running.count
        ));
        if running.is_stopped.load(Ordering::Relaxed) {
            ui.weak(t.stopping);
        } else if ui.button(t.stop).clicked() {
            running.is_stopped.store(true, Ordering::Relaxed);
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
