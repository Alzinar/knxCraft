//! Programming devices: the connection, what a check of the devices has found,
//! and the work in the background.
//!
//! Nothing is written before the user has seen the changes of each device and
//! has agreed to them. If a device has other content than expected, it is left
//! alone.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

use eframe::egui;
use egui::accesskit::Role;
use egui::{
    ComboBox, Context, Grid, Key, ProgressBar, Response, RichText, ScrollArea, TextEdit, Ui,
    WidgetInfo,
};
use knx_ip::{
    Error as BusError, FoundInterface, Identity, Interface, PORT, SecureUser, Tunnel,
    assign_address, check_new_device, format_address, in_programming_mode, is_used, parse_address,
};
use knx_load::{Block, Error as LoadError, FullDownload, Job, Step, jobs};
use knx_project::{
    Device, DeviceImage, Error, GroupAddressStyle, GroupObject, Loaded, ProjectFile,
    SettingInMemory,
};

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

/// How to reach the bus, as the user has typed it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Connection {
    host: String,
    port: String,
    /// Address of the interface in the project, if it uses KNX IP Secure.
    secure: Option<String>,
    tunnel: String,
    /// Only for one time, so it is not stored.
    skips_check: bool,
}

impl Connection {
    pub fn restored(stored: &str) -> Self {
        let mut lines = stored.lines();
        let mut next = || lines.next().unwrap_or_default().to_owned();
        let (host, port, secure, tunnel) = (next(), next(), next(), next());
        let or = |text: String, default: &str| match text.as_str() {
            "" => default.to_owned(),
            _ => text,
        };
        Self {
            host,
            port: or(port, &PORT.to_string()),
            secure: (!secure.is_empty()).then_some(secure),
            tunnel: or(tunnel, "1"),
            skips_check: false,
        }
    }

    pub fn stored(&self) -> String {
        let secure = self.secure.as_deref().unwrap_or_default();
        [&self.host, &self.port, secure, &self.tunnel].join("\n")
    }

    pub fn interface(&self, file: &ProjectFile) -> Result<Interface, Problem> {
        let port = self.port.trim().parse().ok().filter(|port| *port > 0);
        let user = match &self.secure {
            None => None,
            Some(address) => {
                let number = self.tunnel.trim().parse::<u8>().ok();
                let mut tunnels = file.secure_tunnels(address)?.into_iter();
                let tunnel = tunnels
                    .find(|tunnel| Some(tunnel.number) == number)
                    .ok_or(Problem::NoTunnel)?;
                let identity = match tunnel.device_key {
                    Some(key) => Identity::Checked(key),
                    None if self.skips_check => Identity::Unchecked,
                    None => return Err(Problem::NoIdentity),
                };
                Some(SecureUser {
                    // User 1 is for management.
                    id: tunnel.number.saturating_add(1),
                    key: tunnel.user_key,
                    identity,
                })
            }
        };
        Ok(Interface {
            host: self.host.trim().to_owned(),
            port: port.ok_or(Problem::InvalidPort)?,
            user,
        })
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
    writes_links: bool,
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
    UpToDate(State),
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

/// Reads the devices. Nothing in them can change.
pub fn check(
    items: Vec<Item>,
    file: &ProjectFile,
    original: &ProjectFile,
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
            None => check_device(&item, file, original, interface, &mut tunnel),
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
    file: &ProjectFile,
    original: &ProjectFile,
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
    let (job, old_job) = match &old {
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
    let known = old.as_ref().map_or(old_device, |old| &old.device);
    let state = State {
        device: Arc::clone(device),
        image: Arc::new(image),
    };
    if job.changes(&before).is_empty() {
        return Ok(Check::UpToDate(state));
    }
    // What the device really has counts, not what the project says about it.
    let stored = file.settings_in_memory(device, &|address| byte_at(&before, address))?;
    let (settings, foreign) = changed_settings(device, known, &stored);
    let unexpected = old_job.map_or(Vec::new(), |old_job| old_job.unexpected(&before));
    let listed = |address: u16| {
        let mut listed = stored.iter().filter(|setting| !setting.is_same);
        listed.any(|setting| setting.addresses.contains(&address.into()))
    };
    let has_other_foreign = unexpected.iter().any(|change| !listed(change.address));
    let style = file.groups().style();
    Ok(Check::Ready(Box::new(Plan {
        id: device.id.clone(),
        label: item.label.clone(),
        settings,
        foreign,
        has_other_foreign,
        objects: changed_objects(device, known, style),
        writes_links: job.writes_links(),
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
    Ok(Check::Ready(Box::new(Plan {
        id: device.id.clone(),
        label: item.label.clone(),
        settings: Vec::new(),
        foreign: Vec::new(),
        has_other_foreign: false,
        objects: changed_objects(device, &empty, style),
        writes_links: false,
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

fn byte_at(memory: &[Block], address: u32) -> Option<u8> {
    memory.iter().find_map(|block| {
        let offset = address.checked_sub(block.address.into())?;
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

/// Searches for interfaces and reports the whole list whenever it changes.
pub type Finder = Arc<dyn Fn(&mut dyn FnMut(&[FoundInterface])) + Send + Sync>;

/// The interfaces that answer in the local network.
struct Search {
    finder: Finder,
    /// Ends together with the search.
    news: Option<Receiver<Vec<FoundInterface>>>,
    found: Vec<FoundInterface>,
}

impl Search {
    fn start(&mut self, ctx: &Context) {
        let (sender, news) = channel();
        self.news = Some(news);
        self.found.clear();
        let (finder, ctx) = (Arc::clone(&self.finder), ctx.clone());
        thread::spawn(move || {
            finder(&mut |found| {
                // Fails only if the dialog is closed already.
                let _ = sender.send(found.to_vec());
                ctx.request_repaint();
            });
            drop(sender);
            ctx.request_repaint();
        });
    }

    /// Returns whether the search has just ended.
    fn update(&mut self) -> bool {
        while let Some(news) = &self.news {
            match news.try_recv() {
                Ok(found) => self.found = found,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    self.news = None;
                    return true;
                }
            }
        }
        false
    }
}

enum Stage {
    /// Searches for the interface, and asks if it is not clear which one to use.
    Connect(Option<Problem>),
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
    pub connection: Connection,
    /// Addresses and names of the interfaces that the project has keys for.
    interfaces: Vec<(String, String)>,
    /// Names of the devices in the project by their address.
    names: HashMap<String, String>,
    search: Option<Search>,
    /// A single interface is used without a question.
    is_automatic: bool,
    /// The user wants to type the address.
    is_manual: bool,
    stage: Stage,
    pub is_cancelled: Arc<AtomicBool>,
    has_focus: bool,
}

impl ProgramForm {
    pub fn new(
        devices: Vec<(String, String)>,
        mut connection: Connection,
        interfaces: Vec<(String, String)>,
        names: HashMap<String, String>,
    ) -> Self {
        let is_known = |address: &String| interfaces.iter().any(|(known, _)| known == address);
        connection.secure = connection.secure.filter(is_known);
        connection.skips_check = false;
        let (devices, labels) = devices.into_iter().unzip();
        Self {
            devices,
            labels,
            connection,
            interfaces,
            names,
            search: None,
            is_automatic: true,
            is_manual: false,
            stage: Stage::Connect(None),
            is_cancelled: Arc::default(),
            has_focus: false,
        }
    }

    /// Lists the interfaces in the local network.
    pub fn search(&mut self, ctx: &Context, finder: Finder) {
        let search = self.search.insert(Search {
            finder,
            news: None,
            found: Vec::new(),
        });
        search.start(ctx);
    }

    /// Uses this interface, with KNX IP Secure if it needs that.
    fn choose(&mut self, found: &FoundInterface) {
        let connection = &mut self.connection;
        connection.host = found.address.ip().to_string();
        connection.port = found.address.port().to_string();
        let address = &found.individual_address;
        let has_keys = self.interfaces.iter().any(|(known, _)| known == address);
        let is_secure = has_keys && found.needs_secure == Some(true);
        connection.secure = is_secure.then(|| address.clone());
    }

    fn is_chosen(&self, found: &FoundInterface) -> bool {
        self.connection.host.trim() == found.address.ip().to_string()
            && self.connection.port.trim() == found.address.port().to_string()
    }

    fn has_keys(&self, found: &FoundInterface) -> bool {
        let mut known = self.interfaces.iter();
        known.any(|(address, _)| *address == found.individual_address)
    }

    /// Its name in the project, or else the name that it has itself.
    fn name(&self, found: &FoundInterface) -> String {
        let address = &found.individual_address;
        let own_name = || format!("{address} {}", found.name);
        self.names.get(address).cloned().unwrap_or_else(own_name)
    }

    fn found(&self) -> &[FoundInterface] {
        self.search.as_ref().map_or(&[], |search| &search.found)
    }

    /// The interface that is in use, in words.
    pub fn interface_name(&self) -> String {
        let host = self.connection.host.trim();
        match self.found().iter().find(|found| self.is_chosen(found)) {
            Some(found) => format!("{} ({host})", self.name(found)),
            None => host.to_owned(),
        }
    }

    fn show_found(&mut self, ui: &mut Ui, t: &Texts) {
        let found = self.found().to_vec();
        if found.is_empty() {
            ui.label(t.none_found);
            if cfg!(target_os = "macos") {
                ui.weak(t.local_network);
            }
            return;
        }
        ui.label(if found.len() > 1 {
            t.choose_interface
        } else {
            t.found_interface
        });
        ui.add_space(4.0);
        for interface in &found {
            let label = self.name(interface);
            let response = ui.radio(self.is_chosen(interface), &label);
            let mut details = vec![interface.address.ip().to_string()];
            if !label.ends_with(&interface.name) {
                details.insert(0, interface.name.clone());
            }
            let needs_secure = interface.needs_secure == Some(true);
            if needs_secure {
                details.push(t.ip_secure.to_owned());
            }
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ui.label(RichText::new(details.join(", ")).small().weak());
            });
            if needs_secure && !self.has_keys(interface) {
                ui.colored_label(ui.visuals().warn_fg_color, t.no_keys);
            }
            if response.clicked() {
                self.choose(interface);
            }
        }
    }

    /// Starts by itself if there is only one interface that can be used.
    fn follow_search(&mut self) -> Option<Answer> {
        let has_ended = self.search.as_mut()?.update();
        if !has_ended || !self.is_automatic || self.is_manual {
            return None;
        }
        self.is_automatic = false;
        let [only] = self.found() else {
            return None;
        };
        let only = only.clone();
        self.choose(&only);
        let can_connect = only.needs_secure != Some(true) || self.has_keys(&only);
        can_connect.then_some(Answer::Check)
    }

    pub fn is_checking(&self) -> bool {
        matches!(self.stage, Stage::Connecting | Stage::Checking(_))
    }

    pub fn ask_again(&mut self, problem: Problem) {
        self.is_automatic = false;
        self.stage = Stage::Connect(Some(problem));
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
        let is_searching = !self.is_manual
            && (self.search.as_ref()).is_some_and(|s| s.news.is_some() || self.is_automatic);
        // The steps before the current one are done.
        let current = match &self.stage {
            Stage::Connect(_) => 0,
            Stage::Connecting | Stage::Checking(_) => 1,
            Stage::Checked(_) => 2,
        };
        let is_working = match &self.stage {
            Stage::Connect(_) => is_searching,
            Stage::Connecting | Stage::Checking(_) => true,
            Stage::Checked(_) => false,
        };
        let needs_button = matches!(&self.stage, Stage::Checked(found) if needs_button(found));
        let mut steps = vec![
            (t.step_interface, self.interface_name()),
            (t.step_devices, t.device_count(self.labels.len())),
            (t.step_confirm, String::new()),
        ];
        if needs_button {
            steps.push((t.step_button, String::new()));
        }
        steps.push((t.step_program, String::new()));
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
        let steps: Vec<_> = steps.collect();
        show_steps(ui, t, &steps, |ui| match &self.stage {
            Stage::Connect(_) => self.connect(ui, t, style),
            Stage::Connecting => {
                self.show_reading(ui, t, None);
                ui.button(t.cancel).clicked().then_some(Answer::Close)
            }
            Stage::Checking(marks) => {
                self.show_reading(ui, t, Some(marks));
                ui.button(t.cancel).clicked().then_some(Answer::Close)
            }
            Stage::Checked(_) => self.preview(ui, t, style),
        })
    }

    /// All devices, and which of them have been read. Without marks, there is no
    /// connection yet.
    fn show_reading(&self, ui: &mut Ui, t: &Texts, marks: Option<&[Mark]>) {
        show_details(ui, "reading", |ui| {
            ui.label(format!("{} {}", t.interface_used, self.interface_name()));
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

    fn connect(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
        if let Some(answer) = self.follow_search() {
            return Some(answer);
        }
        let has_search = self.search.is_some();
        let is_searching = self.search.as_ref().is_some_and(|s| s.news.is_some());
        let has_choice = has_search && !is_searching && !self.is_manual && !self.found().is_empty();
        // Without a list, the address has to be typed.
        let has_fields = self.is_manual || !(is_searching || has_choice);
        let mut enter = false;
        show_details(ui, "connect", |ui| {
            // Here, where it is seen without scrolling
            if let Stage::Connect(Some(problem)) = &self.stage {
                ui.colored_label(ui.visuals().error_fg_color, t.problem(problem, style));
                if matches!(problem, Problem::NoIdentity) {
                    ui.checkbox(&mut self.connection.skips_check, t.skip_identity);
                }
                ui.add_space(8.0);
            }
            if is_searching && !self.is_manual {
                ui.label(t.searching);
                ui.add_space(4.0);
                // No marks here, because none of them is chosen yet.
                for found in self.found() {
                    ui.weak(format!("{} {}", t.found, self.name(found)));
                }
            } else if has_search && !self.is_manual {
                self.show_found(ui, t);
            }
            if has_fields {
                ui.add_space(4.0);
                enter = self.fields(ui, t);
            } else if has_choice && self.connection.secure.is_some() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let label = ui.label(t.tunnel);
                    let field = TextEdit::singleline(&mut self.connection.tunnel);
                    ui.add(field.desired_width(80.0)).labelled_by(label.id);
                });
            }
        });
        let is_chosen = self.found().iter().any(|found| self.is_chosen(found));
        let is_filled = if has_fields {
            !self.connection.host.trim().is_empty()
        } else {
            is_chosen
        };
        let mut answer = None;
        ui.horizontal(|ui| {
            if has_fields || has_choice {
                let check = ui.add_enabled(is_filled, main_button(ui, t.check));
                if is_filled && (check.clicked() || enter) {
                    answer = Some(Answer::Check);
                }
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Answer::Close);
            }
            if has_search && !is_searching && ui.button(t.search_again).clicked() {
                self.is_manual = false;
                self.is_automatic = true;
                self.stage = Stage::Connect(None);
                if let Some(search) = &mut self.search {
                    search.start(ui.ctx());
                }
            }
            if has_search && !has_fields && ui.button(t.type_address).clicked() {
                self.is_manual = true;
                self.has_focus = false;
            }
        });
        answer
    }

    /// Returns whether the user has pressed Enter.
    fn fields(&mut self, ui: &mut Ui, t: &Texts) -> bool {
        let mut enter = false;
        let connection = &mut self.connection;
        Grid::new("connection")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let mut field = |ui: &mut Ui, name: &str, hint: &str, text: &mut String, width| {
                    let label = ui.label(name);
                    let field = TextEdit::singleline(text)
                        .hint_text(hint)
                        .desired_width(width);
                    let response = ui.add(field).labelled_by(label.id);
                    ui.end_row();
                    enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    response
                };
                let hint = "192.168.1.10";
                let host = field(ui, t.interface, hint, &mut connection.host, 260.0);
                if !self.has_focus {
                    host.request_focus();
                    self.has_focus = true;
                }
                field(ui, t.port, "", &mut connection.port, 80.0);
                if self.interfaces.is_empty() {
                    return;
                }
                let label = ui.label(t.ip_secure);
                let current = match &connection.secure {
                    Some(address) => self.interfaces.iter().find(|(known, _)| known == address),
                    None => None,
                };
                let current = current.map_or(t.no_ip_secure, |(_, name)| name);
                ComboBox::from_id_salt("secure")
                    .width(260.0)
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut connection.secure, None, t.no_ip_secure);
                        for (address, name) in &self.interfaces {
                            let value = Some(address.clone());
                            ui.selectable_value(&mut connection.secure, value, name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                if connection.secure.is_some() {
                    field(ui, t.tunnel, "", &mut connection.tunnel, 80.0);
                }
            });
        enter
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
        let interface = format!("{} {}", t.interface_used, self.interface_name());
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
                    Ok(Check::UpToDate(_)) => {
                        ui.label(t.up_to_date);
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
    if !foreign.is_empty() || plan.has_other_foreign {
        ui.add_space(8.0);
        ui.strong(t.foreign);
        ui.colored_label(ui.visuals().warn_fg_color, t.foreign_note);
        show_differences(ui, t, ("foreign", &plan.id), &foreign);
        if plan.has_other_foreign {
            ui.label(t.other_foreign);
        }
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
struct StepLine<'a> {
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

/// All steps stay on the left. `add` shows what belongs to the current one. The
/// dialog always has the same size, so that nothing jumps.
fn show_steps<R>(ui: &mut Ui, t: &Texts, steps: &[StepLine], add: impl FnOnce(&mut Ui) -> R) -> R {
    let height = (ui.ctx().content_rect().height() - 130.0).clamp(200.0, 440.0);
    ui.heading(t.program_title);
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
fn show_details<R>(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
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
            interface: form.interface_name(),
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
        show_steps(ui, t, &steps, |ui| {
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
