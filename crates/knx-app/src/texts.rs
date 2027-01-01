use knx_ip::Error as BusError;
use knx_load::{Error as LoadError, format_place};
use knx_project::{Error, GroupAddress, GroupAddressStyle, PlaceKind};

use crate::program::{Button, Mark, Problem, Status};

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
    new_location: "Ort hinzufügen", "Add location";
    location_type: "Art", "Type";
    new_device: "Gerät hinzufügen", "Add device";
    in_project: "Im Projekt vorhanden", "In the project";
    open_products: "Produktdatei laden…", "Load product file…";
    product_file: "KNX-Produktdatei", "KNX product file";
    no_products: "Das Projekt enthält noch keine Produkte. Lade die Produktdatei (.knxprod) des Herstellers.", "The project has no products yet. Load the product file (.knxprod) of the manufacturer.";
    link: "Verknüpfen…", "Link…";
    link_group: "Kommunikationsobjekt verknüpfen mit", "Link a group object to";
    nothing_fits: "Es gibt keinen passenden Eintrag.", "There is no matching entry.";
    drag_note: "Ziehe ein Kommunikationsobjekt auf eine Gruppenadresse, um es zu verknüpfen.", "Drag a group object onto a group address to link it.";
    already_linked: "Schon verknüpft", "Already linked";
    other_size: "Die Gruppenadresse hat eine andere Größe", "The group address has another size";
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
    new_project: "Neu…", "New…";
    new_project_title: "Neues Projekt", "New project";
    new_project_note: "Das Projekt beginnt mit einem Gebäude und der Linie 1.1.", "The project starts with a building and the line 1.1.";
    three_levels: "Dreistufig (1/2/3)", "Three levels (1/2/3)";
    two_levels: "Zweistufig (1/234)", "Two levels (1/234)";
    create: "Anlegen", "Create";
    never_saved: "noch nicht gespeichert", "not saved yet";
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
    view: "Darstellung", "View";
    monitor: "Diagnose-Ansicht", "Diagnostics view";
    start_recording: "Start", "Start";
    pause: "Pause", "Pause";
    resume: "Fortsetzen", "Resume";
    record_title: "Telegramme aufzeichnen", "Record telegrams";
    step_record: "Aufzeichnen", "Record";
    clear: "Löschen", "Clear";
    clear_note: "Löscht alle empfangenen Telegramme aus der Liste.", "Removes all received telegrams from the list.";
    not_recording: "Keine Aufzeichnung", "Not recording";
    recording: "Aufzeichnung läuft", "Recording";
    paused: "Pausiert. Telegramme werden jetzt nicht aufgezeichnet.", "Paused. Telegrams are not recorded now.";
    reconnecting: "Die Verbindung ist unterbrochen und wird neu aufgebaut.", "The connection is interrupted. Trying again.";
    connections_lost: "Unterbrechungen, bei denen Telegramme fehlen können:", "Interruptions that telegrams may be missing from:";
    telegrams: "Telegramme", "Telegrams";
    time: "Zeit", "Time";
    destination: "Zieladresse", "Destination";
    destination_name: "Zielname", "Destination name";
    source: "Ursprungsadresse", "Source";
    source_name: "Ursprungsname", "Source name";
    service: "Typ", "Type";
    telegram_value: "Wert", "Value";
    filter: "Filter", "Filter";
    filter_note: "Zeigt Zeilen, die diesen Text enthalten. Mit = davor muss der ganze Text übereinstimmen.", "Shows rows that contain this text. With = in front, the whole text has to match.";
    filter_this: "Nach diesem Wert filtern", "Filter by this value";
    reset_filter: "Filter zurücksetzen", "Reset filter";
    places: "Orte", "Locations";
    places_note: "Zeigt Telegramme, die ein Gerät an diesem Ort gesendet hat oder deren Gruppenadresse es verwendet.", "Shows telegrams that a device in this location has sent, or whose group address it uses.";
    monitor_project: "Öffne ein Projekt, um Namen zu sehen und nach Gruppen und Orten zu filtern.", "Open a project to see names and to filter by groups and locations.";
    monitor_empty: "Noch keine Telegramme.", "No telegrams yet.";
    monitor_nothing_fits: "Kein Telegramm passt zum Filter.", "No telegram matches the filter.";
    compare_projects: "Projekte vergleichen", "Compare projects";
    comparison: "Projektvergleich", "Project comparison";
    choose_project: "Projekt auswählen…", "Choose project…";
    choose_other_project: "Anderes Projekt…", "Other project…";
    not_chosen: "Kein Projekt ausgewählt", "No project chosen";
    open_project: "gerade geöffnet", "open now";
    use_open_project: "Geöffnetes Projekt verwenden", "Use the open project";
    choose_both: "Wähle zwei Projekte aus, um ihre Unterschiede zu sehen.", "Choose two projects to see their differences.";
    comparing: "Projekte werden verglichen…", "Comparing the projects…";
    not_compared: "Die Projekte konnten nicht verglichen werden", "The projects could not be compared";
    difference: "Unterschied", "Difference";
    groups_short: "Gruppen", "Groups";
    no_differences: "Keine Unterschiede", "No differences";
    changed: "geändert", "changed";
    exists: "vorhanden", "present";
    missing: "fehlt", "missing";
    expand_all: "Alle aufklappen", "Expand all";
    collapse_all: "Alle zuklappen", "Collapse all";
    save_report: "Report als HTML speichern", "Save report as HTML";
    html_page: "HTML-Seite", "HTML page";
    export_groups: "Gruppen für ETS exportieren", "Export groups for ETS";
    ets_groups: "Gruppenadressen für die ETS", "Group addresses for ETS";
    new_groups_of: "Neue und geänderte aus Projekt", "New and changed ones from project";
    export_groups_note: "Lies die Datei in der ETS mit „Gruppenadressen importieren“ in das andere Projekt ein. Die ETS fügt Gruppen hinzu und ändert vorhandene, löscht aber keine.", "Read the file into the other project with “Import group addresses” in ETS. ETS adds groups and changes existing ones, but deletes none.";
    not_exported: "Die Datei konnte nicht gespeichert werden", "The file could not be saved";
    export_exists: "Diese Datei gibt es schon. Wähle einen anderen Namen, oder gib den Namen mit Endung ein, um sie zu ersetzen:", "This file exists already. Choose another name, or enter the name with its extension to replace it:";
    window: "Fenster", "Window";
    help: "Hilfe", "Help";
    about: "Über KnxCraft", "About KnxCraft";
    services: "Dienste", "Services";
    hide: "KnxCraft ausblenden", "Hide KnxCraft";
    hide_others: "Andere ausblenden", "Hide Others";
    show_all: "Alle einblenden", "Show All";
    quit_app: "KnxCraft beenden", "Quit KnxCraft";
    cut: "Ausschneiden", "Cut";
    copy: "Kopieren", "Copy";
    paste: "Einsetzen", "Paste";
    select_all: "Alles auswählen", "Select All";
    minimize: "Im Dock ablegen", "Minimize";
    zoom: "Zoomen", "Zoom";
    full_screen: "Vollbild", "Full Screen";
    program: "Programmieren…", "Program…";
    program_all: "Alle programmieren…", "Program all…";
    program_title: "Programmieren", "Program devices";
    step_interface: "Schnittstelle suchen", "Searching interface";
    step_devices: "Geräte lesen", "Reading devices";
    step_confirm: "Änderungen bestätigen", "Confirm changes";
    step_button: "Auf Programmiermodus warten", "Waiting for programming mode";
    step_program: "Geräte programmieren", "Programming devices";
    press_button: "Drücke jetzt die Programmiertaste an diesem Gerät, und nur an diesem. Seine Programmier-LED leuchtet dann.", "Now press the programming button of this device, and only of this one. Its programming LED turns on then.";
    waiting_for_button: "Wartet auf den Programmiermodus:", "Waiting for programming mode:";
    cancelling: "Wird abgebrochen…", "Cancelling…";
    new_note: "Das Gerät ist neu. KnxCraft lädt die Applikation mit allen Parametern und Kommunikationsobjekten.", "The device is new. KnxCraft loads the application with all parameters and group objects.";
    new_address: "Es bekommt zuerst seine physikalische Adresse. Dafür musst du gleich seine Programmiertaste drücken.", "It gets its individual address first. For that, you will have to press its programming button.";
    new_with_address: "Seine physikalische Adresse hat es schon.", "It has its individual address already.";
    new_untested: "Neue Geräte hat KnxCraft bisher nur an einem simulierten Bus geladen, noch nie ein echtes.", "So far, KnxCraft has loaded new devices only on a simulated bus, never a real one.";
    search_again: "Erneut suchen", "Search again";
    searching: "KNX-IP-Schnittstellen werden gesucht…", "Searching for KNX IP interfaces…";
    found: "Gefunden:", "Found:";
    found_interface: "Diese KNX-IP-Schnittstelle wurde gefunden:", "This KNX IP interface was found:";
    choose_interface: "Es wurden mehrere KNX-IP-Schnittstellen gefunden. Welche soll KnxCraft verwenden?", "Several KNX IP interfaces were found. Which one should KnxCraft use?";
    none_found: "Es wurde keine KNX-IP-Schnittstelle gefunden. Suche erneut, oder gib die Adresse ein.", "No KNX IP interface was found. Search again, or enter the address.";
    type_address: "Adresse eingeben", "Enter address";
    interface_used: "Schnittstelle:", "Interface:";
    connecting: "Verbindung wird aufgebaut…", "Connecting…";
    read_waiting: "Muss noch gelesen werden", "Still to be read";
    read_active: "Wird gelesen", "Being read";
    read_done: "Gelesen", "Read";
    read_failed: "Konnte nicht geprüft werden", "Could not be checked";
    checking: "Dabei ändert sich nichts in den Geräten.", "This changes nothing in the devices.";
    preview_note: "Soll KnxCraft das in die Geräte schreiben? Jedes Gerät startet am Ende neu.", "Should KnxCraft write this to the devices? Each device restarts at the end.";
    foreign: "Außerdem im Gerät anders", "Also different in the device";
    foreign_note: "Das hast du seit dem Öffnen des Projekts nicht geändert. Programmieren überschreibt es mit dem Stand des Projekts.", "You have not changed this since you opened the project. Programming overwrites it with what the project has.";
    other_foreign: "Es gibt weitere Unterschiede bei Einstellungen oder Verknüpfungen.", "There are more differences in settings or links.";
    kept: "Ausgeblendete Einstellungen, im Gerät anders", "Hidden settings that differ in the device";
    kept_note: "Diese Einstellungen sind zurzeit ausgeblendet. KnxCraft lässt sie im Gerät, wie sie sind.", "These settings are hidden at the moment. KnxCraft leaves them in the device as they are.";
    step_connect: "Verbinden", "Connect";
    step_check: "Prüfen, ob das Gerät noch unverändert ist", "Check that the device is still the same";
    step_write: "Schreiben", "Write";
    step_restart: "Neu starten und den Inhalt vergleichen", "Restart and compare the content";
    device_programmed: "Programmiert. Das Gerät hat jetzt den Stand des Projekts.", "Programmed. The device now has what the project has.";
    result_good: "Programmieren abgeschlossen", "Programming finished";
    not_programmed: "Nicht alle Geräte wurden programmiert", "Not all devices were programmed";
    save_hint: "Speichere das Projekt, damit es zu den Geräten passt.", "Save the project so that it matches the devices.";
    save_project: "Projekt speichern", "Save project";
    close: "Schließen", "Close";
    details: "Details", "Details";
    in_background: "Im Hintergrund fortsetzen", "Continue in the background";
    still_programming_text: "Warte, bis das fertig ist, oder halte es unten im Fenster an.", "Wait until this is finished, or stop it at the bottom of the window.";
    local_network: "Erlaube KnxCraft den Zugriff in den Systemeinstellungen unter „Datenschutz & Sicherheit“ > „Lokales Netzwerk“, falls er dort ausgeschaltet ist.", "If it is turned off, allow KnxCraft in System Settings under Privacy & Security > Local Network.";
    no_keys: "Das Projekt enthält keine Schlüssel für diese Schnittstelle.", "The project has no keys for this interface.";
    interface: "KNX-IP-Schnittstelle", "KNX IP interface";
    port: "Port", "Port";
    ip_secure: "KNX IP Secure", "KNX IP Secure";
    no_ip_secure: "ohne", "without";
    tunnel: "Tunnel", "Tunnel";
    skip_identity: "Trotzdem verbinden, ohne die Echtheit der Schnittstelle zu prüfen", "Connect anyway, without checking that it is the right interface";
    check: "Verbinden und prüfen", "Connect and check";
    nothing_to_program: "KnxCraft schreibt nichts in diese Geräte.", "KnxCraft writes nothing to these devices.";
    before: "Im Gerät", "In the device";
    after: "Neu", "After";
    up_to_date: "Das Gerät ist schon auf dem Stand des Projekts.", "The device is up to date with the project already.";
    filter_added: "Der Koppler leitet zusätzlich weiter", "The coupler also lets through";
    filter_removed: "Der Koppler leitet nicht mehr weiter", "The coupler no longer lets through";
    links_untested: "Verknüpfungen und Kommunikationsobjekte hat KnxCraft bisher erst in einen Typ von echten Tastern geschrieben. Andere Produkte und ein unterbrochenes Laden in ein echtes Gerät sind nicht erprobt.", "So far, KnxCraft has written links and group objects to only one type of real push button. Other products, and an interrupted download to a real device, have not been tried.";
    repeat_note: "Der letzte Versuch wurde unterbrochen. Er wird wiederholt, damit das Gerät wieder arbeitet.", "The last attempt was interrupted. It is repeated so that the device works again.";
    unknown: "Das Projekt war schon beim Öffnen geändert. Deshalb ist nicht bekannt, was das Gerät jetzt enthält, und KnxCraft schreibt auch das, was hier nicht aufgeführt ist.", "The project was changed before it was opened. So it is not known what the device has now, and KnxCraft also writes what is not listed here.";
    programming: "Wird programmiert:", "Programming:";
    stop: "Nach diesem Gerät anhalten", "Stop after this device";
    stopping: "Hält nach diesem Gerät an", "Stopping after this device";
    programmed: "Programmierte Geräte:", "Devices programmed:";
    still_programming: "Es werden noch Geräte programmiert", "Devices are still being programmed";
    leave_interrupted: "Ein Gerät ist nicht fertig programmiert", "A device is not programmed completely";
    leave_interrupted_text: "Diese Geräte arbeiten nicht, bis sie wieder programmiert sind. KnxCraft kann das nur, solange das Projekt offen ist, danach geht es nur mit der ETS:", "These devices do not work until they are programmed again. KnxCraft can only do that while the project is open, and afterwards only ETS can:";
    leave_anyway: "Trotzdem fortfahren", "Continue anyway";
}

impl Texts {
    pub fn status(&self, status: Status) -> &'static str {
        match status {
            Status::Changed => self.pick(
                "Geändert, muss programmiert werden",
                "Changed, programming needed",
            ),
            Status::Queued => self.pick("Wartet auf das Programmieren", "Queued for programming"),
            Status::Programming => self.pick("Wird programmiert", "Programming"),
            Status::Interrupted => self.pick(
                "Unterbrochen, muss noch einmal programmiert werden",
                "Interrupted, has to be programmed again",
            ),
        }
    }

    pub fn mark(&self, mark: Mark) -> &'static str {
        match mark {
            Mark::Waiting => self.pick("folgt noch", "to do"),
            Mark::Current => self.pick("wartet auf dich", "waits for you"),
            Mark::Active => self.pick("läuft", "in progress"),
            Mark::Done => self.pick("erledigt", "done"),
            Mark::Failed => self.pick("fehlgeschlagen", "failed"),
        }
    }

    /// What was found while waiting for the programming mode.
    pub fn button(&self, button: &Button) -> String {
        let text = match button {
            Button::NotPressed => self.pick(
                "Noch ist kein Gerät im Programmiermodus…",
                "No device is in programming mode yet…",
            ),
            Button::Several => self.pick(
                "Mehrere Geräte sind im Programmiermodus. Schalte ihn bei den anderen aus.",
                "Several devices are in programming mode. Turn it off on the others.",
            ),
            Button::Other(address) => {
                let text = self.pick(
                    "Das Gerät im Programmiermodus ist nicht neu, es hat schon die Adresse",
                    "The device in programming mode is not new, it already has the address",
                );
                return format!("{text} {address}.");
            }
            Button::Pressed => self.pick(
                "Gerät gefunden. Es bekommt seine Adresse…",
                "Device found. It gets its address…",
            ),
        };
        text.to_owned()
    }

    /// `name` is a hidden setting, with its values in the device and the project.
    pub fn kept_setting(&self, name: &str, device: &str, project: &str) -> String {
        if self.is_german {
            format!("{name}: im Gerät {device}, im Projekt {project}")
        } else {
            format!("{name}: {device} in the device, {project} in the project")
        }
    }

    pub fn program_count(&self, count: usize) -> String {
        match (count, self.is_german) {
            (1, true) => "1 Gerät programmieren".to_owned(),
            (_, true) => format!("{count} Geräte programmieren"),
            (1, false) => "Program 1 device".to_owned(),
            (_, false) => format!("Program {count} devices"),
        }
    }

    pub fn device_count(&self, count: usize) -> String {
        let word = match count {
            1 => self.device,
            _ => self.devices,
        };
        let word = if self.is_german {
            word.to_owned()
        } else {
            word.to_lowercase()
        };
        format!("{count} {word}")
    }

    pub fn problem(&self, problem: &Problem, style: Option<GroupAddressStyle>) -> String {
        let text = match problem {
            Problem::InvalidPort => {
                self.pick("Der Port ist ungültig.", "The port is not valid.")
            }
            Problem::NoTunnel => self.pick(
                "Das Projekt enthält keine Schlüssel für diesen Tunnel.",
                "The project has no keys for this tunnel.",
            ),
            Problem::NoIdentity => self.pick(
                "Das Projekt enthält keinen Schlüssel, mit dem sich die Echtheit der Schnittstelle prüfen lässt.",
                "The project has no key to check that it is the right interface.",
            ),
            Problem::Occupied => self.pick(
                "Unter dieser Adresse antwortet schon ein geladenes Gerät. Laut Projekt ist das Gerät aber neu. Prüfe, ob es schon mit der ETS programmiert wurde, oder ob ein anderes Gerät diese Adresse hat.",
                "A loaded device already answers at this address, but according to the project the device is new. Check whether ETS has programmed it already, or whether another device has this address.",
            ),
            Problem::OnlyAddress => self.pick(
                "Das Gerät hat seine Adresse bekommen, aber sonst wurde nichts geladen.",
                "The device has got its address, but nothing else was loaded.",
            ),
            Problem::DataSecure => self.pick(
                "Das Gerät verwendet KNX Data Secure. Das unterstützt KnxCraft noch nicht.",
                "The device uses KNX Data Secure, which KnxCraft does not support yet.",
            ),
            Problem::DeviceKey => self.pick(
                "Die Geräte sind mit einem Schlüssel (BCU-Schlüssel) gesperrt. Das unterstützt KnxCraft noch nicht.",
                "The devices are locked with a key (BCU key), which KnxCraft does not support yet.",
            ),
            Problem::Crashed => self.pick(
                "Das Programmieren ist unerwartet abgebrochen. Prüfe das Gerät noch einmal.",
                "Programming has ended unexpectedly. Check the device again.",
            ),
            Problem::NotStarted => self.pick("Nicht begonnen.", "Not started."),
            Problem::Project(error) => return self.error(error, style),
            Problem::Connection(error) => {
                let text = self.pick("Keine Verbindung zum Bus:", "No connection to the bus:");
                return format!("{text} {}", self.bus_error(error));
            }
            Problem::Monitor(error) => {
                let text = self.pick("Keine Verbindung zum Bus:", "No connection to the bus:");
                return format!("{text} {}", self.bus_error(error));
            }
            Problem::Load(error) => return self.load_error(error),
        };
        text.to_owned()
    }

    fn load_error(&self, error: &LoadError) -> String {
        if !self.is_german {
            let text = error.to_string();
            let mut letters = text.chars();
            let first = letters.next().map(|c| c.to_ascii_uppercase());
            return first.into_iter().chain(letters).chain(['.']).collect();
        }
        match error {
            LoadError::Unsupported(what) => {
                format!("KnxCraft kann dieses Gerät noch nicht programmieren ({what}).")
            }
            LoadError::WrongDevice {
                expected, found, ..
            } => format!(
                "Das Gerät auf dem Bus passt nicht zum Projekt (erwartet {expected}, gefunden {found})."
            ),
            LoadError::NotLoaded(_) => "Im Gerät ist keine Applikation vollständig geladen.                 Programmiere es zuerst mit der ETS."
                .to_owned(),
            LoadError::MemoryChanged(_) => {
                "Der Inhalt des Geräts hat sich seit der Prüfung geändert. Es wurde nichts                 geschrieben."
                    .to_owned()
            }
            LoadError::AlreadyLoaded => "Das Gerät hat schon eine Applikation.".to_owned(),
            LoadError::NotStored(address) => format!(
                "Das Gerät wurde programmiert, hat aber bei {} nicht den geschriebenen                 Inhalt.",
                format_place(*address)
            ),
            LoadError::Moved => "Das Gerät hat seine Applikation verschoben. Lade es mit der ETS \
                vollständig."
                .to_owned(),
            LoadError::Incomplete(error) => format!(
                "Das Programmieren wurde unterbrochen. Das Gerät arbeitet nicht, bis es wieder                 programmiert ist. {}",
                self.load_error(error)
            ),
            LoadError::NotChecked(error) => format!(
                "Das Gerät wurde beschrieben und neu gestartet, ließ sich danach aber nicht prüfen.                 Programmiere es noch einmal. {}",
                self.load_error(error)
            ),
            LoadError::Bus(error) => self.bus_error(error),
            other => other.to_string(),
        }
    }

    pub fn bus_error(&self, error: &BusError) -> String {
        if !self.is_german {
            return error.to_string();
        }
        match error {
            BusError::Io(error) => format!("Netzwerkfehler: {error}"),
            BusError::Timeout(_) => "Keine Antwort.".to_owned(),
            BusError::Refused(status) => {
                format!("Die Schnittstelle lehnt die Verbindung ab (0x{status:02X}).")
            }
            BusError::NotAuthentic => {
                "Die Schnittstelle konnte ihre Echtheit nicht nachweisen.".to_owned()
            }
            BusError::WrongCredentials => {
                "Die Schnittstelle lehnt Benutzer oder Passwort ab.".to_owned()
            }
            BusError::Closed => "Die Schnittstelle hat die Verbindung beendet.".to_owned(),
            BusError::DeviceDisconnected => "Das Gerät hat die Verbindung beendet.".to_owned(),
            BusError::DeviceRefused(what) => format!("Das Gerät lehnt den Zugriff ab ({what})."),
            BusError::Protocol(what) => format!("Unerwartete Antwort ({what})."),
            BusError::AddressInUse(address) => {
                let address = knx_ip::format_address(*address);
                format!("Ein anderes Gerät hat schon die Adresse {address}.")
            }
            // The app does not do what the others belong to.
            other => other.to_string(),
        }
    }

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
                "Geräte und Verknüpfungen lassen sich erst ab Projekten der ETS 5.7 bearbeiten."
                    .to_owned()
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
            Error::NotAProductFile => "Die Datei enthält keine KNX-Produkte (.knxprod).".to_owned(),
            Error::InvalidDeviceAddress(address) => {
                format!("Keine physikalische Adresse eines Geräts: {address}")
            }
            Error::DeviceAddressInUse(address) => {
                format!("Diese physikalische Adresse gibt es im Projekt schon: {address}")
            }
            Error::WrongMedium(address) => {
                format!("Die Linie von {address} hat ein anderes Busmedium als das Produkt.")
            }
            Error::IdsExhausted => "Das Projekt hat keine freien Nummern mehr.".to_owned(),
            // The app does not do what the others belong to.
            _ => "Unerwarteter Fehler im Projekt.".to_owned(),
        }
    }
}
