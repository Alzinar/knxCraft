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
use egui::{ComboBox, Context, Grid, Key, ProgressBar, RichText, ScrollArea, TextEdit, Ui};
use knx_ip::{FoundInterface, Identity, Interface, PORT, SecureUser, Tunnel};
use knx_load::{Block, Error as LoadError, Job, jobs};
use knx_project::{
    Device, DeviceImage, Error, GroupAddressStyle, GroupObject, Loaded, ProjectFile,
};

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
    /// ETS has not loaded the application yet.
    New,
    DataSecure,
    DeviceKey,
    Project(Error),
    /// So many bytes in the device are neither old nor new.
    Unexpected(usize),
    Load(LoadError),
    /// Something else went wrong before it was the turn of this device.
    NotStarted,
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
    /// The device in the file as it was opened.
    pub original: Arc<Device>,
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
    job: Job,
    /// Memory of the device when it was checked.
    before: Vec<Block>,
    /// Writing has begun.
    pub started: bool,
    settings: Vec<Difference>,
    objects: Vec<Difference>,
    /// Number of bytes that get a new content.
    changed: usize,
    writes_links: bool,
    /// The project tells what the device has now.
    is_known: bool,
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
    /// The device with this position is being checked.
    Checking(usize),
    Checked(Vec<Checked>),
    NotConnected(Problem),
    /// Programming the device with this ID has begun.
    Started(String),
    Finished(Box<Plan>, Result<(), Problem>),
    /// Always the last one after programming, even if the thread has crashed.
    Ended,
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
        found.push(Checked {
            id: item.device.id.clone(),
            label: item.label,
            result,
        });
    }
    send(Event::Checked(found));
}

fn check_device(
    item: &Item,
    file: &ProjectFile,
    original: &ProjectFile,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
) -> Result<Check, Problem> {
    let (device, old_device) = (&item.device, &item.original);
    if !item.loaded.application {
        return Err(Problem::New);
    }
    if file.is_data_secure(&device.id) {
        return Err(Problem::DataSecure);
    }
    if file.has_device_key() {
        return Err(Problem::DeviceKey);
    }
    let image = file.device_image(&device.id)?;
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
    let unexpected = old_job.map_or(0, |old_job| old_job.unexpected(&before).len());
    if unexpected > 0 {
        return Err(Problem::Unexpected(unexpected));
    }
    let known = old.as_ref().map_or(old_device, |old| &old.device);
    let state = State {
        device: Arc::clone(device),
        image: Arc::new(image),
    };
    let changed = job.changes(&before).len();
    if changed == 0 {
        return Ok(Check::UpToDate(state));
    }
    let style = file.groups().style();
    Ok(Check::Ready(Box::new(Plan {
        id: device.id.clone(),
        label: item.label.clone(),
        settings: changed_settings(device, known),
        objects: changed_objects(device, known, style),
        writes_links: job.writes_links(),
        is_known: old.is_some(),
        state,
        job,
        before,
        started: false,
        changed,
    })))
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
/// the others too, they are left alone.
pub fn program(
    plans: Vec<Plan>,
    interface: &Interface,
    is_stopped: &AtomicBool,
    send: &dyn Fn(Event),
) {
    let mut tunnel = None;
    let mut has_failed = false;
    for mut plan in plans {
        if has_failed || is_stopped.load(Ordering::Relaxed) {
            send(Event::Finished(Box::new(plan), Err(Problem::NotStarted)));
            continue;
        }
        send(Event::Started(plan.id.clone()));
        let result = program_device(&mut plan, interface, &mut tunnel);
        has_failed = match &result {
            Ok(()) => false,
            Err(problem) => plan.started || matches!(problem, Problem::Connection(_)),
        };
        send(Event::Finished(Box::new(plan), result));
    }
}

fn program_device(
    plan: &mut Plan,
    interface: &Interface,
    tunnel: &mut Option<Tunnel>,
) -> Result<(), Problem> {
    let tunnel = connected(tunnel, interface)?;
    let after = plan.job.program(tunnel, &plan.before, &mut plan.started)?;
    match plan.job.changes(&after).first() {
        Some(change) => Err(LoadError::NotStored(change.address).into()),
        None => Ok(()),
    }
}

fn changed_settings(device: &Device, old: &Device) -> Vec<Difference> {
    let changed = device.parameters.iter().filter_map(|parameter| {
        let before = old.parameters.iter().find(|p| p.id == parameter.id);
        if before.is_some_and(|before| before.value == parameter.value) {
            return None;
        }
        Some(Difference {
            name: parameter.name.clone(),
            before: before.map(|before| before.value_text()),
            after: Some(parameter.value_text()),
        })
    });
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
    /// Asks for the connection.
    Connect(Option<Problem>),
    /// With the position of the device.
    Checking(usize),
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
    pub devices: Vec<String>,
    pub connection: Connection,
    /// Addresses and names of the interfaces that the project has keys for.
    interfaces: Vec<(String, String)>,
    /// Names of the devices in the project by their address.
    names: HashMap<String, String>,
    search: Option<Search>,
    stage: Stage,
    pub is_cancelled: Arc<AtomicBool>,
    has_focus: bool,
}

impl ProgramForm {
    pub fn new(
        devices: Vec<String>,
        mut connection: Connection,
        interfaces: Vec<(String, String)>,
        names: HashMap<String, String>,
    ) -> Self {
        let is_known = |address: &String| interfaces.iter().any(|(known, _)| known == address);
        connection.secure = connection.secure.filter(is_known);
        connection.skips_check = false;
        Self {
            devices,
            connection,
            interfaces,
            names,
            search: None,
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

    fn show_found(&mut self, ui: &mut Ui, t: &Texts) {
        let Some(search) = &mut self.search else {
            return;
        };
        let has_ended = search.update();
        let is_running = search.news.is_some();
        let found = search.found.clone();
        // With several, only the user knows which one it is.
        if has_ended
            && self.connection.host.trim().is_empty()
            && let [only] = &found[..]
        {
            self.choose(only);
        }

        ui.horizontal(|ui| {
            ui.strong(t.found_interfaces);
            if is_running {
                ui.spinner();
            } else if ui.small_button(t.search_again).clicked()
                && let Some(search) = &mut self.search
            {
                search.start(ui.ctx());
            }
        });
        for interface in &found {
            let address = &interface.individual_address;
            let own_name = format!("{address} {}", interface.name);
            let label = self.names.get(address).unwrap_or(&own_name);
            let is_chosen = self.connection.host.trim() == interface.address.ip().to_string()
                && self.connection.port.trim() == interface.address.port().to_string();
            let response = ui.selectable_label(is_chosen, label);
            let mut details = vec![interface.address.ip().to_string()];
            if *label != own_name && !interface.name.is_empty() {
                details.insert(0, interface.name.clone());
            }
            let needs_secure = interface.needs_secure == Some(true);
            if needs_secure {
                details.push(t.ip_secure.to_owned());
            }
            ui.indent(("details", interface.address), |ui| {
                ui.label(RichText::new(details.join(", ")).small().weak());
                let has_keys = self.interfaces.iter().any(|(known, _)| known == address);
                if needs_secure && !has_keys {
                    ui.colored_label(ui.visuals().warn_fg_color, t.no_keys);
                }
            });
            if response.clicked() {
                self.choose(interface);
            }
        }
        if found.is_empty() && !is_running {
            ui.label(t.none_found);
            if cfg!(target_os = "macos") {
                ui.weak(t.local_network);
            }
        }
        ui.add_space(8.0);
    }

    pub fn is_checking(&self) -> bool {
        matches!(self.stage, Stage::Checking(_))
    }

    pub fn ask_again(&mut self, problem: Problem) {
        self.stage = Stage::Connect(Some(problem));
    }

    pub fn checking(&mut self, index: usize) {
        self.stage = Stage::Checking(index);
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
        ui.heading(t.program_title);
        ui.add_space(6.0);
        match &self.stage {
            Stage::Connect(_) => self.connect(ui, t, style),
            Stage::Checking(index) => {
                let count = self.devices.len();
                ui.label(t.checking);
                ui.add_space(6.0);
                let part = *index as f32 / count.max(1) as f32;
                let text = format!("{} / {count}", index + 1);
                ui.add(ProgressBar::new(part).text(text));
                ui.add_space(10.0);
                ui.button(t.cancel).clicked().then_some(Answer::Close)
            }
            Stage::Checked(_) => self.preview(ui, t, style),
        }
    }

    fn connect(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
        ui.label(t.connect_note);
        ui.add_space(8.0);
        self.show_found(ui, t);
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
        if let Stage::Connect(Some(problem)) = &self.stage {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, t.problem(problem, style));
            if matches!(problem, Problem::NoIdentity) {
                ui.checkbox(&mut connection.skips_check, t.skip_identity);
            }
        }
        ui.add_space(10.0);
        let is_filled = !connection.host.trim().is_empty();
        let mut answer = None;
        ui.horizontal(|ui| {
            let check = ui
                .add_enabled(is_filled, main_button(ui, t.check))
                .clicked();
            if is_filled && (check || enter) {
                answer = Some(Answer::Check);
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Answer::Close);
            }
        });
        answer
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
    ) -> Option<Answer> {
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
        ui.label(if count > 0 {
            t.preview_note
        } else {
            t.nothing_to_program
        });
        ui.add_space(6.0);
        ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, checked) in found.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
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
        });
        if writes_links {
            ui.add_space(6.0);
            ui.colored_label(ui.visuals().warn_fg_color, t.links_untested);
        }
        ui.add_space(10.0);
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
    let differences: Vec<_> = plan.settings.iter().chain(&plan.objects).collect();
    if !differences.is_empty() {
        Grid::new(("differences", &plan.id))
            .num_columns(3)
            .spacing([16.0, 3.0])
            .max_col_width(220.0)
            .show(ui, |ui| {
                for heading in ["", t.before, t.after] {
                    ui.label(RichText::new(heading).small().weak());
                }
                ui.end_row();
                for difference in differences {
                    ui.label(&difference.name);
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
    let text = t.bytes_change(plan.changed);
    ui.label(RichText::new(text).small().weak());
}
