//! Asks for the KNX IP interface, and offers those in the local network.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

use eframe::egui;
use egui::{ComboBox, Context, Grid, Key, RichText, TextEdit, Ui};
use knx_ip::{FoundInterface, Identity, Interface, PORT, SecureUser};
use knx_project::{GroupAddressStyle, ProjectFile};

use crate::model::{Model, device_label};
use crate::program::{Problem, show_details};
use crate::style::main_button;
use crate::texts::Texts;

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

    /// Whether nobody has chosen an interface yet.
    pub fn is_empty(&self) -> bool {
        self.host.trim().is_empty()
    }

    pub fn host(&self) -> &str {
        self.host.trim()
    }

    pub fn stored(&self) -> String {
        let secure = self.secure.as_deref().unwrap_or_default();
        [&self.host, &self.port, secure, &self.tunnel].join("\n")
    }

    /// Without a project, there are no keys for KNX IP Secure.
    pub fn interface(&self, file: Option<&ProjectFile>) -> Result<Interface, Problem> {
        let port = self.port.trim().parse().ok().filter(|port| *port > 0);
        let user = match &self.secure {
            None => None,
            Some(address) => {
                let number = self.tunnel.trim().parse::<u8>().ok();
                let file = file.ok_or(Problem::NoTunnel)?;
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

/// What the user has chosen.
pub enum Choice {
    Connect,
    Close,
}

pub struct ConnectForm {
    pub connection: Connection,
    /// Addresses and names of the interfaces that the project has keys for.
    interfaces: Vec<(String, String)>,
    /// Names of the devices in the project by their address.
    names: HashMap<String, String>,
    search: Option<Search>,
    /// A single interface is used without a question.
    pub is_automatic: bool,
    /// The user wants to type the address.
    is_manual: bool,
    has_focus: bool,
    /// Why the last attempt has failed.
    problem: Option<Problem>,
}

impl ConnectForm {
    /// `project` is the one that is open.
    pub fn new(mut connection: Connection, project: Option<(&ProjectFile, &Model)>) -> Self {
        let (mut interfaces, mut names) = (Vec::new(), HashMap::new());
        if let Some((file, model)) = project {
            for device in &model.devices {
                let (address, label) = (device.address.clone(), device_label(device));
                let tunnels = file.secure_tunnels(&address);
                if tunnels.is_ok_and(|tunnels| !tunnels.is_empty()) {
                    interfaces.push((address.clone(), label.clone()));
                }
                names.insert(address, label);
            }
        }
        let is_known = |address: &String| interfaces.iter().any(|(known, _)| known == address);
        connection.secure = connection.secure.filter(is_known);
        connection.skips_check = false;
        Self {
            connection,
            interfaces,
            names,
            search: None,
            is_automatic: true,
            is_manual: false,
            has_focus: false,
            problem: None,
        }
    }

    pub fn ask_again(&mut self, problem: Problem) {
        self.is_automatic = false;
        self.problem = Some(problem);
    }

    pub fn is_searching(&self) -> bool {
        let search = self.search.as_ref();
        !self.is_manual && search.is_some_and(|s| s.news.is_some() || self.is_automatic)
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
    fn follow_search(&mut self) -> Option<Choice> {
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
        can_connect.then_some(Choice::Connect)
    }

    /// `action` is the name of the button that goes on.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        style: Option<GroupAddressStyle>,
        action: &str,
    ) -> Option<Choice> {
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
            if let Some(problem) = &self.problem {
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
                let check = ui.add_enabled(is_filled, main_button(ui, action));
                if is_filled && (check.clicked() || enter) {
                    answer = Some(Choice::Connect);
                }
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Choice::Close);
            }
            if has_search && !is_searching && ui.button(t.search_again).clicked() {
                self.is_manual = false;
                self.is_automatic = true;
                self.problem = None;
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
}
