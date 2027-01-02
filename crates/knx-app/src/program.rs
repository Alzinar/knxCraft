//! Programming devices: the connection, what a check of the devices has found,
//! and the work in the background.
//!
//! Nothing is written before the user has seen the changes of each device and
//! has agreed to them. If a device has other content than expected, it is left
//! alone.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;
use egui::accesskit::Role;
use egui::{Grid, ProgressBar, Response, RichText, ScrollArea, Ui, WidgetInfo};
use knx_ip::{
    Error as BusError, Interface, Tunnel, assign_address, check_new_device, format_address,
    in_programming_mode, is_used, parse_address,
};
use knx_load::{Block, Error as LoadError, FullDownload, Job, Kept, Step, format_place, jobs};
use knx_project::{
    Device, DeviceImage, Error, GroupAddressStyle, GroupObject, Loaded, ProjectFile,
    SettingInMemory,
};

use crate::connect::{Choice, ConnectForm};
use crate::icons::paint_mark;
use crate::model::join;
use crate::style::main_button;
use crate::texts::Texts;

/// What the icon next to a device says. The later ones matter more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// The project has other settings or links than the device.
    Changed,
    Queued,
    Programming,
    /// Writing has failed halfway. The device does not work until it is
    /// programmed again.
    Interrupted,
}

/// Why a device cannot be programmed, or was not.
#[derive(Debug)]
pub enum Problem {
    InvalidPort,
    /// The project has no keys for this tunnel.
    NoTunnel,
    /// The project has no key to check that it is the right interface.
    NoIdentity,
    Connection(knx_ip::Error),
    /// The same, but from the monitor.
    Monitor(Arc<knx_ip::Error>),
    /// A new device should get an address that another one has.
    Occupied,
    DataSecure,
    DeviceKey,
    Project(Error),
    Load(LoadError),
    /// It is not known how far it got.
    Crashed,
    /// Something else went wrong before it was the turn of this device, or the
    /// user has stopped.
    NotStarted,
    /// The same, but the device has its individual address already.
    OnlyAddress,
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self::Project(error)
    }
}

impl From<LoadError> for Problem {
    fn from(error: LoadError) -> Self {
        Self::Load(error)
    }
}

/// What a device has in its memory.
#[derive(Clone)]
pub struct State {
    pub device: Arc<Device>,
    image: Arc<DeviceImage>,
}

/// What the check needs to know about one device.
pub struct Item {
    pub label: String,
    pub device: Arc<Device>,
    pub loaded: Loaded,
    /// The device in the file as it was opened, if it was there.
    pub original: Option<Arc<Device>>,
    pub original_loaded: Loaded,
    /// Since then, if it was programmed.
    pub programmed: Option<State>,
    /// From an attempt that has failed halfway.
    pub interrupted: Option<Box<Plan>>,
}

/// A setting or a group object that differs.
#[derive(Clone)]
pub struct Difference {
    name: String,
    /// The pages that lead to a setting. Many settings have the same name.
    place: String,
    before: Option<String>,
    after: Option<String>,
}

/// A hidden setting that the device has with another value and that stays so.
#[derive(Clone)]
pub struct KeptSetting {
    name: String,
    address: u32,
    device: u8,
    project: u8,
}

/// What programming one device will do.
#[derive(Clone)]
pub struct Plan {
    pub id: String,
    pub label: String,
    /// What the device has afterwards.
    pub state: State,
    work: Work,
    /// Writing has begun.
    pub started: bool,
    settings: Vec<Difference>,
    objects: Vec<Difference>,
    /// Settings that the user has not changed, but that the device has with
    /// another value.
    foreign: Vec<Difference>,
    /// Something else is not as the project expects it.
    has_other_foreign: bool,
    kept: Vec<KeptSetting>,
    writes_links: bool,
    /// Group addresses that a coupler lets through now, or not any more.
    filter: Vec<(String, bool)>,
    /// The project tells what the device has now.
    is_known: bool,
}

#[derive(Clone)]
enum Work {
    Changes {
        job: Job,
        /// Memory of the device when it was checked.
        before: Vec<Block>,
    },
    /// Everything, for a new device.
    All {
        download: FullDownload,
        address: Address,
    },
}

/// The individual address of a new device.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Address {
    /// The user has to press the programming button.
    Missing(u16),
    /// Was given to it just now.
    Assigned,
    /// The device had it already when it was checked.
    Known,
}

impl Plan {
    /// ETS or KnxCraft can still load the device after the project was closed.
    pub fn is_new(&self) -> bool {
        matches!(self.work, Work::All { .. })
    }

    pub fn needs_button(&self) -> bool {
        let Work::All { address, .. } = &self.work else {
            return false;
        };
        matches!(address, Address::Missing(_))
    }

    /// For a device whose turn did not come.
    fn not_started(&self) -> Problem {
        match &self.work {
            Work::All {
                address: Address::Assigned,
                ..
            } => Problem::OnlyAddress,
            _ => Problem::NotStarted,
        }
    }
}

pub enum Check {
    Ready(Box<Plan>),
    /// The device has everything already.
    UpToDate(State, Vec<KeptSetting>),
}

pub struct Checked {
    pub id: String,
    label: String,
    pub result: Result<Check, Problem>,
}

/// News from the thread in the background.
pub enum Event {
    /// There is a connection, and the device with this position is being checked.
    Checking(usize),
    /// The device with this position was read, or could not be.
    Read(usize, bool),
    Checked(Vec<Checked>),
    NotConnected(Problem),
    /// The device with this ID needs its programming button.
    Button(String, Button),
    /// It has its address now, and waits until it is programmed.
    Addressed(String),
    /// Programming the device with this ID has begun.
    Started(String),
    Step(Step),
    Finished(Box<Plan>, Result<(), Problem>),
    /// Always the last one after programming, even if the thread has crashed.
    Ended,
}

/// What KnxCraft sees while it waits for the programming mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Button {
    NotPressed,
    /// More than one device is in programming mode.
    Several,
    /// The device in programming mode is not new, but has this address.
    Other(String),
    /// The device gets its address.
    Pressed,
}

/// Reads the devices. Nothing in them can change. `files` are the project now and
/// as it was opened.
pub fn check(
    items: Vec<Item>,
    files: (&ProjectFile, &ProjectFile),
    language: &str,
    interface: &Interface,
    is_cancelled: &AtomicBool,
    send: &dyn Fn(Event),
) {
    let mut tunnel = match interface.connect() {
        Ok(tunnel) => Some(tunnel),
        Err(error) => return send(Event::NotConnected(Problem::Connection(error))),
    };
    let mut found = Vec::new();
    for (index, mut item) in items.into_iter().enumerate() {
        if is_cancelled.load(Ordering::Relaxed) {
            return;
        }
        send(Event::Checking(index));
        let result = match item.interrupted.take() {
            Some(plan) => Ok(Check::Ready(plan)),
            None => check_device(&item, files, language, interface, &mut tunnel),
        };
        send(Event::Read(index, result.is_ok()));
        found.push(Checked {
            id: item.device.id.clone(),
            label: item.label,
            result,
        });
    }
    // Programming needs a connection of its own, and some interfaces have only one.
    drop(tunnel);
    send(Event::Checked(found));
}

fn check_device(
    item: &Item,
    (file, original): (&ProjectFile, &ProjectFile),
    language: &str,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
) -> Result<Check, Problem> {
    let device = &item.device;
    if file.is_data_secure(&device.id) {
        return Err(Problem::DataSecure);
    }
    if file.has_device_key() {
        return Err(Problem::DeviceKey);
    }
    let image = file.device_image(&device.id)?;
    if !item.loaded.application {
        return check_new(item, image, file.groups().style(), interface, tunnel);
    }
    let old_device = item.original.as_ref().unwrap_or(device);
    let was_loaded = item.original_loaded;
    let old = match &item.programmed {
        Some(state) => Some(state.clone()),
        None if was_loaded.parameters && was_loaded.group_objects => Some(State {
            device: Arc::clone(old_device),
            image: Arc::new(original.device_image(&device.id)?),
        }),
        None => None,
    };
    let (mut job, old_job) = match &old {
        Some(old) => {
            let (job, old_job) = jobs((device, &image), (&old.device, &old.image))?;
            (job, Some(old_job))
        }
        // The project was changed before it was opened. So it does not tell what
        // the device has now, and all of that part is written.
        None => {
            let has_new_links = !was_loaded.group_objects || !device.has_same_objects(old_device);
            let has_new_settings = !was_loaded.parameters || !device.has_same_settings(old_device);
            let job = if has_new_links {
                Job::with_links(&image, &image, has_new_settings)?
            } else {
                Job::new(&image)?
            };
            (job, None)
        }
    };
    let before = job.read(connected(tunnel, interface)?)?;
    let unexpected = old_job.map_or(Vec::new(), |old_job| old_job.unexpected(&before));
    if !unexpected.is_empty() {
        job.keep_only_unused();
    }
    let kept = kept_settings(file, &device.id, &job.kept(&before), language)?;
    let known = old.as_ref().map_or(old_device, |old| &old.device);
    let state = State {
        device: Arc::clone(device),
        image: Arc::new(image),
    };
    if job.changes(&before).is_empty() {
        return Ok(Check::UpToDate(state, kept));
    }
    // What the device really has counts, not what the project says about it.
    let stored = file.settings_in_memory(device, &|address| byte_at(&before, address))?;
    let (settings, foreign) = changed_settings(device, known, &stored);
    let listed = |address: u32| {
        let mut listed = stored.iter().filter(|setting| !setting.is_same);
        listed.any(|setting| setting.addresses.contains(&address))
    };
    let has_other_foreign = unexpected.iter().any(|change| !listed(change.address));
    let style = file.groups().style();
    Ok(Check::Ready(Box::new(Plan {
        id: device.id.clone(),
        label: item.label.clone(),
        settings,
        foreign,
        has_other_foreign,
        kept,
        objects: changed_objects(device, known, style),
        writes_links: job.writes_links(),
        filter: changed_filter(device, known, style),
        is_known: old.is_some(),
        state,
        work: Work::Changes { job, before },
        started: false,
    })))
}

/// Looks whether a new device can get its address, or has it already.
fn check_new(
    item: &Item,
    image: DeviceImage,
    style: GroupAddressStyle,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
) -> Result<Check, Problem> {
    let device = &item.device;
    let download = FullDownload::new(&image)?;
    let address = parse_address(&device.address);
    let address = address.ok_or_else(|| Error::InvalidDeviceAddress(device.address.clone()))?;
    let tunnel = connected(tunnel, interface)?;
    let has_address = is_used(tunnel, address).map_err(LoadError::Bus)?;
    if has_address {
        download.check(tunnel).map_err(|error| match error {
            LoadError::AlreadyLoaded => Problem::Occupied,
            error => error.into(),
        })?;
    }
    let mut empty = Device::clone(device);
    for object in &mut empty.objects {
        object.links.clear();
    }
    empty.filter_table = None;
    Ok(Check::Ready(Box::new(Plan {
        id: device.id.clone(),
        label: item.label.clone(),
        settings: Vec::new(),
        foreign: Vec::new(),
        has_other_foreign: false,
        kept: Vec::new(),
        objects: changed_objects(device, &empty, style),
        writes_links: false,
        filter: changed_filter(device, &empty, style),
        is_known: true,
        state: State {
            device: Arc::clone(device),
            image: Arc::new(image),
        },
        work: Work::All {
            download,
            address: if has_address {
                Address::Known
            } else {
                Address::Missing(address)
            },
        },
        started: false,
    })))
}

fn kept_settings(
    file: &ProjectFile,
    device_id: &str,
    kept: &[Kept],
    language: &str,
) -> Result<Vec<KeptSetting>, Error> {
    let ids: Vec<_> = kept.iter().flat_map(|k| k.settings.clone()).collect();
    let names = file.hidden_setting_names(device_id, &ids, language)?;
    let settings = kept.iter().map(|kept| {
        // Settings that share a place often have the same name.
        let mut found: Vec<&str> = Vec::new();
        for name in kept.settings.iter().filter_map(|id| names.get(id)) {
            if !found.contains(&name.as_str()) {
                found.push(name);
            }
        }
        KeptSetting {
            name: found.join(" / "),
            address: kept.address,
            device: kept.device,
            project: kept.project,
        }
    });
    Ok(settings.collect())
}

fn byte_at(memory: &[Block], address: u32) -> Option<u8> {
    memory.iter().find_map(|block| {
        let offset = address.checked_sub(block.address)?;
        block.data.get(offset as usize).copied()
    })
}

/// The tunnel, opened again if it is lost.
fn connected<'a>(
    tunnel: &'a mut Option<Tunnel>,
    interface: &Interface,
) -> Result<&'a mut Tunnel, Problem> {
    let open = match tunnel.take().filter(Tunnel::is_alive) {
        Some(open) => open,
        None => interface.connect().map_err(Problem::Connection)?,
    };
    Ok(tunnel.insert(open))
}

/// Writes to the devices, one after the other. After a failure that may concern
/// the others too, they are left alone. New devices get their addresses first,
/// so that the user does not have to wait in between.
pub fn program(
    plans: Vec<Plan>,
    interface: &Interface,
    is_stopped: &AtomicBool,
    send: &dyn Fn(Event),
) {
    let mut tunnel = None;
    let mut has_failed = false;
    let mut ready = Vec::new();
    for mut plan in plans {
        if let Work::All { address, .. } = &mut plan.work
            && let Address::Missing(wanted) = *address
        {
            let result = if has_failed {
                Err(Problem::NotStarted)
            } else {
                give_address(&plan.id, wanted, interface, &mut tunnel, is_stopped, send)
            };
            if let Err(problem) = result {
                has_failed |= matches!(problem, Problem::Connection(_));
                send(Event::Finished(Box::new(plan), Err(problem)));
                continue;
            }
            *address = Address::Assigned;
            send(Event::Addressed(plan.id.clone()));
        }
        ready.push(plan);
    }
    for mut plan in ready {
        if has_failed || is_stopped.load(Ordering::Relaxed) {
            let problem = plan.not_started();
            send(Event::Finished(Box::new(plan), Err(problem)));
            continue;
        }
        send(Event::Started(plan.id.clone()));
        let result = program_device(&mut plan, interface, &mut tunnel, send);
        has_failed = match &result {
            Ok(()) => false,
            Err(problem) => plan.started || matches!(problem, Problem::Connection(_)),
        };
        send(Event::Finished(Box::new(plan), result));
    }
}

/// Waits until exactly one new device is in programming mode, and gives it the
/// address. The user can stop that.
fn give_address(
    id: &str,
    address: u16,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
    is_stopped: &AtomicBool,
    send: &dyn Fn(Event),
) -> Result<(), Problem> {
    let mut failures = 0;
    send(Event::Button(id.to_owned(), Button::NotPressed));
    loop {
        if is_stopped.load(Ordering::Relaxed) {
            return Err(Problem::NotStarted);
        }
        let tunnel = connected(tunnel, interface)?;
        let found = match in_programming_mode(tunnel) {
            Ok(found) => found,
            // The user may take a while, so one lost telegram does not matter.
            Err(_) if failures < 3 => {
                failures += 1;
                continue;
            }
            Err(error) => return Err(Problem::Connection(error)),
        };
        failures = 0;
        let button = match check_new_device(&found, address) {
            Ok(()) => Button::Pressed,
            Err(BusError::SeveralDevices(_)) => Button::Several,
            Err(BusError::NotNew(other)) => Button::Other(format_address(other)),
            Err(_) => Button::NotPressed,
        };
        let is_pressed = button == Button::Pressed;
        // Asked again, because looking for the device takes some seconds.
        if is_stopped.load(Ordering::Relaxed) {
            continue;
        }
        send(Event::Button(id.to_owned(), button));
        if !is_pressed {
            continue;
        }
        match assign_address(tunnel, address) {
            Ok(()) => return Ok(()),
            // Somebody has pressed another button, or this one again.
            Err(
                BusError::SeveralDevices(_)
                | BusError::NotNew(_)
                | BusError::Timeout("device in programming mode"),
            ) => {}
            Err(error) => return Err(LoadError::Bus(error).into()),
        }
    }
}

fn program_device(
    plan: &mut Plan,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
    send: &dyn Fn(Event),
) -> Result<(), Problem> {
    let tunnel = connected(tunnel, interface)?;
    let mut report = |step| send(Event::Step(step));
    let started = &mut plan.started;
    let (job, before) = match &plan.work {
        Work::Changes { job, before } => (job, before),
        Work::All { download, .. } => {
            return Ok(download.program_with(tunnel, started, &mut report)?);
        }
    };
    let after = job.program_with(tunnel, before, started, &mut report)?;
    match job.changes(&after).first() {
        Some(change) => Err(LoadError::NotStored(change.address).into()),
        None => Ok(()),
    }
}

/// What programming changes: settings that the user has changed, and others that
/// are different in the device.
fn changed_settings(
    device: &Device,
    old: &Device,
    stored: &[SettingInMemory],
) -> (Vec<Difference>, Vec<Difference>) {
    let stored: HashMap<_, _> = stored.iter().map(|s| (&s.parameter_id, s)).collect();
    let (mut own, mut foreign) = (Vec::new(), Vec::new());
    for parameter in &device.parameters {
        let former = old.parameters.iter().find(|p| p.id == parameter.id);
        let is_edited = former.is_none_or(|former| former.value != parameter.value);
        let in_device = stored.get(&parameter.id);
        if in_device.map_or(!is_edited, |setting| setting.is_same) {
            continue;
        }
        let before = former.map(|former| match in_device {
            Some(setting) => setting.text.clone(),
            None => former.value_text(),
        });
        let difference = Difference {
            name: parameter.name.clone(),
            place: parameter.path.join(" > "),
            before,
            after: Some(parameter.value_text()),
        };
        if is_edited { &mut own } else { &mut foreign }.push(difference);
    }
    (own, foreign)
}

fn changed_filter(device: &Device, old: &Device, style: GroupAddressStyle) -> Vec<(String, bool)> {
    let changed = device.changed_filter(old).into_iter();
    let changed = changed.map(|(address, passes)| (address.format(style), passes));
    changed.collect()
}

fn changed_objects(device: &Device, old: &Device, style: GroupAddressStyle) -> Vec<Difference> {
    let find = |device: &'_ Device, id: &str| -> Option<GroupObject> {
        let mut objects = device.objects.iter().filter(|o| o.number.is_some());
        objects.find(|object| object.id == id).cloned()
    };
    let show = |object: &GroupObject| {
        let links = object.links.iter().map(|link| link.address.format(style));
        links.collect::<Vec<_>>().join(", ")
    };
    let mut ids: Vec<_> = device.objects.iter().map(|object| &object.id).collect();
    let gone = old.objects.iter().map(|object| &object.id);
    ids.extend(gone.filter(|id| device.objects.iter().all(|o| o.id != **id)));
    let changed = ids.into_iter().filter_map(|id| {
        let (after, before) = (find(device, id), find(old, id));
        let object = after.as_ref().or(before.as_ref())?;
        let (new, former) = (after.as_ref().map(show), before.as_ref().map(show));
        if new == former {
            return None;
        }
        let number = object.number.map(|n| n.to_string()).unwrap_or_default();
        Some(Difference {
            name: join(&[&number, &object.name, &object.function], " "),
            place: String::new(),
            before: former,
            after: new,
        })
    });
    changed.collect()
}

enum Stage {
    /// Searches for the interface, and asks if it is not clear which one to use.
    Connect,
    Connecting,
    /// With what has been done with each device.
    Checking(Vec<Mark>),
    Checked(Vec<Checked>),
}

/// What the user wants after the current stage.
pub enum Answer {
    Check,
    Program(Vec<Plan>),
    Close,
}

/// Asks for the connection, checks the devices and shows what will change.
pub struct ProgramForm {
    /// IDs
    pub devices: Vec<String>,
    labels: Vec<String>,
    pub connect: ConnectForm,
    stage: Stage,
    pub is_cancelled: Arc<AtomicBool>,
}

impl ProgramForm {
    pub fn new(devices: Vec<(String, String)>, connect: ConnectForm) -> Self {
        let (devices, labels) = devices.into_iter().unzip();
        Self {
            devices,
            labels,
            connect,
            stage: Stage::Connect,
            is_cancelled: Arc::default(),
        }
    }

    pub fn is_checking(&self) -> bool {
        matches!(self.stage, Stage::Connecting | Stage::Checking(_))
    }

    pub fn ask_again(&mut self, problem: Problem) {
        self.connect.ask_again(problem);
        self.stage = Stage::Connect;
    }

    pub fn connecting(&mut self) {
        self.stage = Stage::Connecting;
    }

    /// The device with this position is being read, or was read.
    pub fn set_reading(&mut self, index: usize, mark: Mark) {
        if !matches!(self.stage, Stage::Checking(_)) {
            self.stage = Stage::Checking(vec![Mark::Waiting; self.labels.len()]);
        }
        if let Stage::Checking(marks) = &mut self.stage
            && let Some(old) = marks.get_mut(index)
        {
            *old = mark;
        }
    }

    pub fn checked(&mut self, found: Vec<Checked>) {
        self.stage = Stage::Checked(found);
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
        let current = match &self.stage {
            Stage::Connect => 0,
            Stage::Connecting | Stage::Checking(_) => 1,
            Stage::Checked(_) => 2,
        };
        let is_working = match &self.stage {
            Stage::Connect => self.connect.is_searching(),
            Stage::Connecting | Stage::Checking(_) => true,
            Stage::Checked(_) => false,
        };
        let needs_button = matches!(&self.stage, Stage::Checked(found) if needs_button(found));
        let mut steps = vec![
            (t.step_interface, self.connect.interface_name()),
            (t.step_devices, t.device_count(self.labels.len())),
            (t.step_confirm, String::new()),
        ];
        if needs_button {
            steps.push((t.step_button, String::new()));
        }
        steps.push((t.step_program, String::new()));
        let steps = step_lines(steps, current, is_working);
        show_steps(ui, t, t.program_title, 440.0, &steps, |ui| {
            match &self.stage {
                Stage::Connect => match self.connect.show(ui, t, style, t.check)? {
                    Choice::Connect => Some(Answer::Check),
                    Choice::Close => Some(Answer::Close),
                },
                Stage::Connecting => {
                    self.show_reading(ui, t, None);
                    ui.button(t.cancel).clicked().then_some(Answer::Close)
                }
                Stage::Checking(marks) => {
                    self.show_reading(ui, t, Some(marks));
                    ui.button(t.cancel).clicked().then_some(Answer::Close)
                }
                Stage::Checked(_) => self.preview(ui, t, style),
            }
        })
    }

    /// All devices, and which of them have been read. Without marks, there is no
    /// connection yet.
    fn show_reading(&self, ui: &mut Ui, t: &Texts, marks: Option<&[Mark]>) {
        show_details(ui, "reading", |ui| {
            ui.label(format!(
                "{} {}",
                t.interface_used,
                self.connect.interface_name()
            ));
            ui.add_space(4.0);
            ui.weak(if marks.is_some() {
                t.checking
            } else {
                t.connecting
            });
            ui.add_space(8.0);
            for (index, label) in self.labels.iter().enumerate() {
                let mark = marks.and_then(|marks| marks.get(index));
                let mark = mark.copied().unwrap_or(Mark::Waiting);
                let meaning = match mark {
                    Mark::Waiting | Mark::Current => t.read_waiting,
                    Mark::Active => t.read_active,
                    Mark::Done => t.read_done,
                    Mark::Failed => t.read_failed,
                };
                let icon = show_step(ui, mark, label);
                icon.widget_info(|| WidgetInfo::labeled(Role::Image, true, meaning));
                if mark == Mark::Active {
                    // Follows the work through a long list.
                    icon.scroll_to_me(None);
                }
                icon.on_hover_text(meaning);
            }
        });
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
        let interface = format!("{} {}", t.interface_used, self.connect.interface_name());
        let Stage::Checked(found) = &mut self.stage else {
            return None;
        };
        let plans = found.iter().filter_map(|checked| match &checked.result {
            Ok(Check::Ready(plan)) => Some(plan),
            _ => None,
        });
        let plans: Vec<_> = plans.collect();
        let count = plans.len();
        let writes_links = plans.iter().any(|plan| plan.writes_links);
        let has_new = plans.iter().any(|plan| plan.is_new());
        show_details(ui, "preview", |ui| {
            ui.label(interface);
            ui.add_space(6.0);
            ui.label(if count > 0 {
                t.preview_note
            } else {
                t.nothing_to_program
            });
            ui.add_space(6.0);
            for checked in &*found {
                ui.separator();
                ui.strong(&checked.label);
                match &checked.result {
                    Ok(Check::Ready(plan)) => show_plan(ui, t, plan),
                    Ok(Check::UpToDate(_, kept)) => {
                        ui.label(t.up_to_date);
                        show_kept(ui, t, kept);
                    }
                    Err(problem) => {
                        let color = ui.visuals().error_fg_color;
                        ui.colored_label(color, t.problem(problem, style));
                    }
                }
                ui.add_space(4.0);
            }
            for (is_needed, note) in [(writes_links, t.links_untested), (has_new, t.new_untested)] {
                if is_needed {
                    ui.add_space(6.0);
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
            }
        });
        let (mut is_agreed, mut is_closed) = (false, false);
        ui.horizontal(|ui| {
            if count > 0 {
                is_agreed = ui.add(main_button(ui, &t.program_count(count))).clicked();
                is_closed = ui.button(t.cancel).clicked();
            } else {
                is_closed = ui.add(main_button(ui, t.ok)).clicked();
            }
        });
        if is_agreed {
            let plans = found.drain(..).filter_map(|checked| match checked.result {
                Ok(Check::Ready(plan)) => Some(*plan),
                _ => None,
            });
            return Some(Answer::Program(plans.collect()));
        }
        is_closed.then_some(Answer::Close)
    }
}

fn show_plan(ui: &mut Ui, t: &Texts, plan: &Plan) {
    if plan.started {
        ui.colored_label(ui.visuals().error_fg_color, t.repeat_note);
    }
    if !plan.is_known {
        ui.label(t.unknown);
    }
    if let Work::All { address, .. } = &plan.work {
        ui.label(t.new_note);
        ui.label(match address {
            Address::Missing(_) => t.new_address,
            Address::Assigned | Address::Known => t.new_with_address,
        });
    }
    let own: Vec<_> = plan.settings.iter().chain(&plan.objects).collect();
    let foreign: Vec<_> = plan.foreign.iter().collect();
    show_differences(ui, t, ("own", &plan.id), &own);
    for (title, wanted) in [(t.filter_added, true), (t.filter_removed, false)] {
        let addresses = plan.filter.iter().filter(|(_, passes)| *passes == wanted);
        let addresses: Vec<_> = addresses.map(|(address, _)| address.as_str()).collect();
        if !addresses.is_empty() {
            ui.label(format!("{title}: {}", addresses.join(", ")));
        }
    }
    if !foreign.is_empty() || plan.has_other_foreign {
        ui.add_space(8.0);
        ui.strong(t.foreign);
        ui.colored_label(ui.visuals().warn_fg_color, t.foreign_note);
        show_differences(ui, t, ("foreign", &plan.id), &foreign);
        if plan.has_other_foreign {
            ui.label(t.other_foreign);
        }
    }
    show_kept(ui, t, &plan.kept);
}

fn show_kept(ui: &mut Ui, t: &Texts, kept: &[KeptSetting]) {
    if kept.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.strong(t.kept);
    ui.label(t.kept_note);
    for setting in kept {
        ui.label(t.kept_setting(
            &format!("{} ({})", setting.name, format_place(setting.address)),
            &format!("{:02X}", setting.device),
            &format!("{:02X}", setting.project),
        ));
    }
}

fn show_differences(ui: &mut Ui, t: &Texts, id: (&str, &str), differences: &[&Difference]) {
    if !differences.is_empty() {
        Grid::new(id)
            .num_columns(3)
            .spacing([16.0, 3.0])
            .max_col_width(220.0)
            .show(ui, |ui| {
                for heading in ["", t.before, t.after] {
                    ui.label(RichText::new(heading).small().weak());
                }
                ui.end_row();
                for difference in differences {
                    ui.vertical(|ui| {
                        ui.label(&difference.name);
                        if !difference.place.is_empty() {
                            ui.label(RichText::new(&difference.place).small().weak());
                        }
                    });
                    for value in [&difference.before, &difference.after] {
                        ui.label(match value.as_deref() {
                            None => format!("({})", t.hidden),
                            Some("") => format!("({})", t.empty),
                            Some(text) => text.to_owned(),
                        });
                    }
                    ui.end_row();
                }
            });
    }
}

/// How far a step is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Waiting,
    /// It is the turn of the user.
    Current,
    /// Something is being done.
    Active,
    Done,
    Failed,
}

/// A step on the left of the dialog.
pub struct StepLine<'a> {
    name: &'a str,
    mark: Mark,
    /// What has come out of it.
    note: String,
}

const STEPS_WIDTH: f32 = 215.0;
/// For the buttons below the details.
const BUTTONS_HEIGHT: f32 = 38.0;

fn needs_button(found: &[Checked]) -> bool {
    let mut plans = found.iter().filter_map(|checked| match &checked.result {
        Ok(Check::Ready(plan)) => Some(plan),
        _ => None,
    });
    plans.any(|plan| plan.needs_button())
}

/// The steps before the current one are done. Each has a name and what has come
/// out of it.
pub fn step_lines(
    steps: Vec<(&str, String)>,
    current: usize,
    is_working: bool,
) -> Vec<StepLine<'_>> {
    let steps = steps.into_iter().enumerate().map(|(index, (name, note))| {
        let mark = match index.cmp(&current) {
            std::cmp::Ordering::Less => Mark::Done,
            std::cmp::Ordering::Equal if is_working => Mark::Active,
            std::cmp::Ordering::Equal => Mark::Current,
            std::cmp::Ordering::Greater => Mark::Waiting,
        };
        // Before that, the interface is not certain.
        let note = if mark == Mark::Done {
            note
        } else {
            String::new()
        };
        StepLine { name, mark, note }
    });
    steps.collect()
}

/// All steps stay on the left. `add` shows what belongs to the current one. The
/// dialog always has the same size, so that nothing jumps.
pub fn show_steps<R>(
    ui: &mut Ui,
    t: &Texts,
    title: &str,
    highest: f32,
    steps: &[StepLine],
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let height = (ui.ctx().content_rect().height() - 130.0).clamp(200.0, highest);
    ui.heading(title);
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        let layout = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(egui::vec2(STEPS_WIDTH, height), layout, |ui| {
            ui.set_min_size(egui::vec2(STEPS_WIDTH, height));
            for step in steps {
                let icon = show_step_line(ui, step);
                let meaning = t.mark(step.mark);
                let text = format!("{}: {meaning}", step.name);
                icon.widget_info(|| WidgetInfo::labeled(Role::Image, true, &text));
                icon.on_hover_text(meaning);
                ui.add_space(8.0);
            }
        });
        ui.separator();
        ui.add_space(6.0);
        let size = egui::vec2(ui.available_width(), height);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_min_size(size);
            add(ui)
        })
        .inner
    })
    .inner
}

fn show_step_line(ui: &mut Ui, step: &StepLine) -> Response {
    let text = RichText::new(step.name);
    let text = match step.mark {
        Mark::Waiting => text.weak(),
        Mark::Current | Mark::Active => text.strong(),
        Mark::Done | Mark::Failed => text,
    };
    let icon = show_marked(ui, step.mark, text);
    if !step.note.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            let note = RichText::new(&step.note).small().weak();
            ui.add(egui::Label::new(note).wrap());
        });
    }
    icon
}

/// The part above the buttons. It scrolls if there is much to show.
pub fn show_details<R>(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let height = ui.available_height() - BUTTONS_HEIGHT;
    let result = ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .auto_shrink(false)
        .show(ui, add);
    ui.add_space(8.0);
    result.inner
}

/// Returns the icon.
fn show_step(ui: &mut Ui, mark: Mark, text: &str) -> Response {
    let text = RichText::new(text);
    let is_later = mark == Mark::Waiting;
    show_marked(ui, mark, if is_later { text.weak() } else { text })
}

fn show_marked(ui: &mut Ui, mark: Mark, text: RichText) -> Response {
    ui.horizontal(|ui| {
        let icon = if mark == Mark::Active {
            ui.add(egui::Spinner::new().size(14.0))
        } else {
            let (rect, icon) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            paint_mark(ui, rect, mark);
            icon
        };
        ui.add(egui::Label::new(text).wrap());
        icon
    })
    .inner
}

/// A device on its way through the queue.
pub struct Row {
    pub id: String,
    pub label: String,
    pub state: RowState,
}

pub enum RowState {
    Waiting,
    /// The user has to press the programming button.
    Button(Button),
    /// Without a step as long as there is no connection.
    Active(Option<Step>),
    Done,
    Failed(Problem),
}

/// Everything after the user has agreed.
pub struct Progress {
    pub rows: Vec<Row>,
    /// Name of the interface.
    interface: String,
    /// How many devices were read.
    read: usize,
    /// The step that waits for the programming mode, if there is one.
    button: Option<Mark>,
    writing: Mark,
}

impl Progress {
    pub fn new(plans: &[Plan], form: &ProgramForm) -> Self {
        let row = |plan: &Plan| Row {
            id: plan.id.clone(),
            label: plan.label.clone(),
            state: RowState::Waiting,
        };
        let needs_button = plans.iter().any(Plan::needs_button);
        Self {
            rows: plans.iter().map(row).collect(),
            interface: form.connect.interface_name(),
            read: form.labels.len(),
            button: needs_button.then_some(Mark::Active),
            writing: if needs_button {
                Mark::Waiting
            } else {
                Mark::Active
            },
        }
    }

    pub fn set(&mut self, id: &str, state: RowState) {
        if matches!(state, RowState::Active(_)) && self.writing == Mark::Waiting {
            self.end_button();
            self.writing = Mark::Active;
        }
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.state = state;
        }
    }

    pub fn set_step(&mut self, step: Step) {
        for row in &mut self.rows {
            if let RowState::Active(current) = &mut row.state {
                *current = Some(step);
            }
        }
    }

    fn has_failed(&self) -> bool {
        let mut rows = self.rows.iter();
        rows.any(|row| matches!(row.state, RowState::Failed(_)))
    }

    fn end_button(&mut self) {
        let mark = if self.has_failed() {
            Mark::Failed
        } else {
            Mark::Done
        };
        self.button = self.button.map(|_| mark);
    }

    /// Nothing more follows.
    pub fn end(&mut self) {
        for row in &mut self.rows {
            if !matches!(row.state, RowState::Done | RowState::Failed(_)) {
                // Only after a crash of the thread.
                row.state = RowState::Failed(Problem::Crashed);
            }
        }
        if self.writing == Mark::Waiting {
            self.end_button();
        } else if self.has_failed() {
            self.writing = Mark::Failed;
        } else {
            self.writing = Mark::Done;
        }
    }

    pub fn count_done(&self) -> usize {
        let done = self.rows.iter();
        done.filter(|row| matches!(row.state, RowState::Done))
            .count()
    }

    pub fn is_waiting_for_button(&self) -> bool {
        self.button == Some(Mark::Active)
    }

    /// The device that is being worked on, with its position.
    pub fn current(&self) -> Option<(usize, &Row)> {
        let mut rows = self.rows.iter().enumerate();
        rows.find(|(_, row)| matches!(row.state, RowState::Active(_) | RowState::Button(_)))
    }

    pub fn has_waiting(&self) -> bool {
        let mut rows = self.rows.iter();
        rows.any(|row| matches!(row.state, RowState::Waiting))
    }

    /// Shows what is being done with each device. `heading` and `note` are for
    /// the end.
    pub fn show<R>(
        &self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
        (heading, note): (Option<&str>, Option<&str>),
        buttons: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let done = |name, note| StepLine {
            name,
            mark: Mark::Done,
            note,
        };
        let mut steps = vec![
            done(t.step_interface, self.interface.clone()),
            done(t.step_devices, t.device_count(self.read)),
            done(t.step_confirm, t.device_count(self.rows.len())),
        ];
        let later = [
            (t.step_button, self.button),
            (t.step_program, Some(self.writing)),
        ];
        steps.extend(later.into_iter().filter_map(|(name, mark)| {
            let (mark, note) = (mark?, String::new());
            Some(StepLine { name, mark, note })
        }));
        show_steps(ui, t, t.program_title, 440.0, &steps, |ui| {
            show_details(ui, "progress", |ui| {
                if let Some(heading) = heading {
                    ui.strong(heading);
                    ui.add_space(6.0);
                }
                self.show_rows(ui, t, style);
                if let Some(note) = note {
                    ui.add_space(8.0);
                    ui.label(note);
                }
            });
            ui.horizontal(buttons).inner
        })
    }

    fn show_rows(&self, ui: &mut Ui, t: &Texts, style: Option<GroupAddressStyle>) {
        for row in &self.rows {
            let mark = match &row.state {
                RowState::Waiting => Mark::Waiting,
                RowState::Button(_) | RowState::Active(_) => Mark::Active,
                RowState::Done => Mark::Done,
                RowState::Failed(_) => Mark::Failed,
            };
            let icon = show_step(ui, mark, &row.label);
            if mark == Mark::Active {
                icon.scroll_to_me(None);
            }
            ui.indent(("row", &row.id), |ui| match &row.state {
                RowState::Waiting => {}
                RowState::Button(button) => {
                    ui.label(t.press_button);
                    let text = t.button(button);
                    let is_wrong = matches!(button, Button::Several | Button::Other(_));
                    let color = is_wrong.then(|| ui.visuals().warn_fg_color);
                    let color = color.unwrap_or_else(|| ui.visuals().weak_text_color());
                    ui.colored_label(color, text);
                }
                RowState::Active(step) => show_progress(ui, t, *step),
                RowState::Done => {
                    ui.weak(t.device_programmed);
                }
                RowState::Failed(problem) => {
                    ui.colored_label(ui.visuals().error_fg_color, t.problem(problem, style));
                }
            });
        }
    }
}

fn show_progress(ui: &mut Ui, t: &Texts, step: Option<Step>) {
    let current = match step {
        None => 0,
        Some(Step::Checking) => 1,
        Some(Step::Writing { .. }) => 2,
        Some(Step::Restarting) => 3,
        Some(Step::Checked) => 4,
    };
    let steps = [t.step_connect, t.step_check, t.step_write, t.step_restart];
    for (index, text) in steps.into_iter().enumerate() {
        let mark = match index.cmp(&current) {
            std::cmp::Ordering::Less => Mark::Done,
            std::cmp::Ordering::Equal => Mark::Active,
            std::cmp::Ordering::Greater => Mark::Waiting,
        };
        show_step(ui, mark, text);
        if let (2, Some(Step::Writing { done, total })) = (index, step) {
            let part = done as f32 / total.max(1) as f32;
            ui.add(ProgressBar::new(part).show_percentage());
        }
    }
}
