use knx_project::{Error, GroupAddress, GroupAddressStyle, PlaceKind};

/// Language of the user interface, and of the product texts in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    German,
    English,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::German, Self::English];

    /// From a code such as `de` or `de-AT`. Unknown languages give English.
    pub fn from_code(code: &str) -> Self {
        if code.to_ascii_lowercase().starts_with("de") {
            Self::German
        } else {
            Self::English
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::German => "de",
            Self::English => "en",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::German => "Deutsch",
            Self::English => "English",
        }
    }

    pub fn texts(self) -> &'static Texts {
        match self {
            Self::German => &GERMAN,
            Self::English => &ENGLISH,
        }
    }
}

macro_rules! texts {
    ($($name:ident: $german:literal, $english:literal;)*) => {
        pub struct Texts {
            is_german: bool,
            $(pub $name: &'static str,)*
            /// Communication, read, write, transmit, update, read on init.
            pub flag_letters: [char; 6],
        }

        static GERMAN: Texts = Texts {
            is_german: true,
            $($name: $german,)*
            flag_letters: ['K', 'L', 'S', 'Ü', 'A', 'I'],
        };

        static ENGLISH: Texts = Texts {
            is_german: false,
            $($name: $english,)*
            flag_letters: ['C', 'R', 'W', 'T', 'U', 'I'],
        };
    };
}

texts! {
    project: "Projekt", "Project";
    language: "Sprache", "Language";
    edit: "Bearbeiten", "Edit";
    undo: "Rückgängig", "Undo";
    redo: "Wiederholen", "Redo";
    quit: "Beenden", "Quit";
    add: "Hinzufügen", "Add";
    delete: "Löschen", "Delete";
    search: "Suchen", "Search";
    new_main_group: "Neue Hauptgruppe", "New main group";
    new_middle_group: "Neue Mittelgruppe", "New middle group";
    new_group: "Neue Gruppenadresse", "New group address";
    link: "Verknüpfen…", "Link…";
    link_object: "Gruppenadresse verknüpfen mit", "Link a group address to";
    link_group: "Kommunikationsobjekt verknüpfen mit", "Link a group object to";
    nothing_fits: "Es gibt keinen passenden Eintrag.", "There is no matching entry.";
    make_sending: "Als sendende Adresse setzen", "Make this the sending address";
    unlink: "Verknüpfung lösen", "Remove link";
    not_empty: "Lösche zuerst, was diese Gruppe enthält.", "Delete the content of this group first.";
    editing: "Änderung wird übernommen…", "Applying the change…";
    not_changed: "Die Änderung ist nicht möglich", "The change is not possible";
    others_changed: "Vom Gerät mit angepasste Parameter:", "Other parameters adapted by the device:";
    lose_links: "Verknüpfungen löschen?", "Delete links?";
    lose_by_setting: "Diese Einstellung blendet Kommunikationsobjekte aus. Dabei werden diese Verknüpfungen gelöscht:", "This setting hides group objects. These links are deleted with them:";
    lose_by_delete: "Diese Kommunikationsobjekte verwenden die Gruppenadresse. Ihre Verknüpfungen werden gelöscht:", "These group objects use the group address. Their links are deleted:";
    unsaved: "Änderungen speichern?", "Save the changes?";
    unsaved_text: "Das Projekt enthält Änderungen, die noch nicht gespeichert sind.", "The project has changes that are not saved yet.";
    do_not_save: "Nicht speichern", "Do not save";
    original: "Datei aus der ETS ersetzen?", "Replace the file from ETS?";
    original_text: "Die ETS importiert kein Projekt, das außerhalb der ETS geändert wurde. Speichere unter einem neuen Namen, damit die ursprüngliche Datei erhalten bleibt.", "ETS does not import a project that was changed outside of ETS. Save under a new name to keep the original file.";
    replace: "Ersetzen", "Replace";
    allowed: "Erlaubt:", "Allowed:";
    max_length: "Höchstzahl der Zeichen:", "Maximum number of characters:";
    invalid: "Dieser Wert ist nicht erlaubt.", "This value is not allowed.";
    open: "Öffnen…", "Open…";
    save: "Speichern", "Save";
    save_as: "Speichern unter…", "Save as…";
    ets_project: "ETS-Projekt", "ETS project";
    opening: "Projekt wird geöffnet…", "Opening the project…";
    reading: "Projekt wird gelesen…", "Reading the project…";
    saved: "Gespeichert:", "Saved:";
    welcome: "Es ist kein Projekt geöffnet.", "No project is open.";
    ok: "OK", "OK";
    cancel: "Abbrechen", "Cancel";
    password_title: "Passwort eingeben", "Enter password";
    password_needed: "Dieses Projekt ist mit einem Passwort geschützt:", "This project is protected with a password:";
    password: "Passwort", "Password";
    wrong_password: "Das Passwort ist falsch.", "The password is wrong.";
    not_opened: "Das Projekt konnte nicht geöffnet werden", "The project could not be opened";
    not_saved: "Das Projekt konnte nicht gespeichert werden", "The project could not be saved";
    file_exists: "Diese Datei gibt es schon. Wähle einen anderen Namen, oder gib den Namen mit .knxproj ein, um sie zu ersetzen:", "This file exists already. Choose another name, or enter the name with .knxproj to replace it:";
    changed_outside: "Ein anderes Programm hat die Datei seit dem Öffnen geändert. Öffne sie neu, oder speichere unter einem anderen Namen.", "Another program has changed the file since it was opened. Open it again, or save under another name.";
    buildings: "Gebäude", "Buildings";
    topology: "Topologie", "Topology";
    groups: "Gruppenadressen", "Group addresses";
    no_location: "Ohne Raum", "Without a room";
    no_line: "Ohne Linie", "Without a line";
    nothing_here: "Keine Einträge", "No entries";
    properties: "Eigenschaften", "Properties";
    parameters: "Parameter", "Parameters";
    objects: "Kommunikationsobjekte", "Group objects";
    devices: "Geräte", "Devices";
    device: "Gerät", "Device";
    main_group: "Hauptgruppe", "Main group";
    middle_group: "Mittelgruppe", "Middle group";
    group: "Gruppenadresse", "Group address";
    range: "Bereich", "Range";
    area: "Bereich", "Area";
    line: "Linie", "Line";
    medium: "Medium", "Medium";
    address: "Adresse", "Address";
    individual_address: "Physikalische Adresse", "Individual address";
    name: "Name", "Name";
    number: "Nummer", "Number";
    description: "Beschreibung", "Description";
    comment: "Kommentar", "Comment";
    installation_hints: "Installationshinweise", "Installation notes";
    location: "Ort", "Location";
    manufacturer: "Hersteller", "Manufacturer";
    product: "Produkt", "Product";
    order_number: "Bestellnummer", "Order number";
    application: "Applikation", "Application";
    serial_number: "Seriennummer", "Serial number";
    last_modified: "Zuletzt geändert", "Last modified";
    last_download: "Zuletzt programmiert", "Last download";
    loaded: "Im Gerät aktuell", "Up to date in the device";
    loaded_address: "Adresse", "Address";
    loaded_application: "Applikation", "Application";
    loaded_parameters: "Parameter", "Parameters";
    loaded_objects: "Kommunikationsobjekte", "Group objects";
    none: "nichts", "nothing";
    datapoint_type: "Datenpunkttyp", "Datapoint type";
    datapoint_type_short: "DPT", "DPT";
    central: "Zentral", "Central";
    unfiltered: "Durch Linienkoppler geleitet", "Pass through line coupler";
    security: "Sicherheit", "Security";
    automatic: "Automatisch", "Automatic";
    on: "Ein", "On";
    off: "Aus", "Off";
    yes: "Ja", "Yes";
    no: "Nein", "No";
    file: "Datei", "File";
    has_password: "Passwortschutz", "Password protection";
    default: "Standard:", "Default:";
    empty: "leer", "empty";
    fixed: "nur Anzeige", "display only";
    no_product_data: "Die Produktdaten dieses Geräts fehlen im Projekt. Die Parameter können deshalb nicht angezeigt werden.", "The project lacks the product data of this device, so the parameters cannot be shown.";
    no_parameters: "Dieses Gerät hat keine einstellbaren Parameter.", "This device has no parameters to set.";
    no_objects: "Dieses Gerät hat keine sichtbaren Kommunikationsobjekte.", "This device has no visible group objects.";
    no_uses: "Kein Gerät verwendet diese Gruppenadresse.", "No device uses this group address.";
    other_page: "Weitere", "More";
    short_number: "Nr.", "No.";
    object: "Objekt", "Object";
    function: "Funktion", "Function";
    size: "Länge", "Size";
    flags: "Flags", "Flags";
    flags_note: "K Kommunikation, L Lesen, S Schreiben, Ü Übertragen, A Aktualisieren, I Lesen beim Initialisieren", "C communication, R read, W write, T transmit, U update, I read on init";
    sending: "Sendet", "Sends";
    sending_note: "Das Objekt sendet auf diese Gruppenadresse.", "The object sends to this group address.";
    hidden: "ausgeblendet", "hidden";
}

impl Texts {
    fn pick(&self, german: &'static str, english: &'static str) -> &'static str {
        if self.is_german { german } else { english }
    }

    pub fn place(&self, kind: &PlaceKind) -> String {
        let kind = match kind {
            PlaceKind::Area => return self.area.to_owned(),
            PlaceKind::Line => return self.line.to_owned(),
            PlaceKind::Space(kind) => kind,
        };
        let text = match kind.as_str() {
            "Building" => self.pick("Gebäude", "Building"),
            "BuildingPart" => self.pick("Gebäudeteil", "Building part"),
            "Floor" => self.pick("Stockwerk", "Floor"),
            "Stairway" => self.pick("Treppenhaus", "Stairway"),
            "Room" => self.pick("Raum", "Room"),
            "Corridor" => self.pick("Korridor", "Corridor"),
            "DistributionBoard" => self.pick("Verteiler", "Distribution board"),
            "Area" => self.pick("Bereich", "Area"),
            "Ground" => self.pick("Gelände", "Ground"),
            other => return other.to_owned(),
        };
        text.to_owned()
    }

    /// `style` is that of the project that is open.
    pub fn error(&self, error: &Error, style: Option<GroupAddressStyle>) -> String {
        let show = |raw: &u16| match (GroupAddress::new(*raw), style) {
            (Ok(address), Some(style)) => address.format(style),
            _ => raw.to_string(),
        };
        match error {
            Error::AddressInUse(raw) => {
                let text = self.pick(
                    "Diese Gruppenadresse gibt es schon:",
                    "This group address exists already:",
                );
                return format!("{text} {}", show(raw));
            }
            Error::NoRangeFor(raw) => {
                let text = self.pick(
                    "Für diese Adresse fehlt noch die Haupt- oder Mittelgruppe:",
                    "The main or middle group for this address is missing:",
                );
                return format!("{text} {}", show(raw));
            }
            _ => {}
        }
        if !self.is_german {
            return error.to_string();
        }
        match error {
            // The detail comes from the operating system, often in its language.
            Error::Io(detail) => format!("Zugriff auf die Datei fehlgeschlagen: {detail}"),
            Error::Archive(_) => {
                "Die Datei ist beschädigt oder kein ETS-Projekt (.knxproj).".to_owned()
            }
            Error::NotAProject => "Die Datei enthält nicht genau ein ETS-Projekt.".to_owned(),
            Error::PasswordProtected => "Das Projekt ist mit einem Passwort geschützt.".to_owned(),
            Error::WrongPassword => self.wrong_password.to_owned(),
            Error::Xml(_) => "Das Projekt enthält beschädigte Daten (XML).".to_owned(),
            Error::NoGroupAddressList => {
                "Das Projekt enthält nicht genau eine Liste von Gruppenadressen.".to_owned()
            }
            Error::InvalidAttribute { element, attribute } => {
                format!("Im Projekt fehlt eine Angabe oder ist ungültig: {attribute} in {element}")
            }
            Error::InvalidStyle(style) => {
                format!("Unbekannte Darstellung der Gruppenadressen: {style}")
            }
            Error::InvalidAddress(address) => format!("Ungültige Gruppenadresse: {address}"),
            Error::InvalidDatapointType(text) => format!("Ungültiger Datenpunkttyp: {text}"),
            Error::NotFound(id) => format!("Nicht gefunden: {id}"),
            Error::NoProductData(id) => format!("Die Produktdaten fehlen: {id}"),
            Error::ProductTooComplex(id) => {
                format!("Die Produktdaten sind zu komplex zum Auswerten: {id}")
            }
            Error::InvalidRange { .. } => {
                "Die Gruppe passt nicht in die übergeordnete Gruppe.".to_owned()
            }
            Error::InvalidName(_) => "Der Text enthält Zeichen, die nicht erlaubt sind.".to_owned(),
            Error::RangeOverlaps(_) => "Diese Gruppe gibt es schon.".to_owned(),
            Error::RangeNotEmpty(_) => self.not_empty.to_owned(),
            Error::StillReferenced(_) => {
                "Das Projekt verwendet die Gruppenadresse noch an anderer Stelle.".to_owned()
            }
            Error::OldFormat(_) => {
                "Verknüpfungen lassen sich erst ab Projekten der ETS 5.7 bearbeiten.".to_owned()
            }
            Error::SizeMismatch { object, group } => format!(
                "Das Objekt hat die Länge {object}, die Gruppenadresse wird aber mit {group} verwendet."
            ),
            Error::NotEditable(name) => format!("Dieser Parameter ist nicht änderbar: {name}"),
            Error::InvalidValue {
                parameter,
                value,
                allowed,
            } => format!(
                "„{value}“ ist für „{parameter}“ nicht erlaubt. {} {allowed}",
                self.allowed
            ),
            Error::NotCalculated(id) => format!(
                "Von diesem Parameter hängen andere ab, die KnxCraft nicht berechnen kann: {id}"
            ),
            Error::IdsExhausted => "Das Projekt hat keine freien Nummern mehr.".to_owned(),
            // The app does not do what the others belong to.
            _ => "Unerwarteter Fehler im Projekt.".to_owned(),
        }
    }
}
