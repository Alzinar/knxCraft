use std::str::FromStr;

/// Language of the report, and of the product texts in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    German,
    English,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::German => "de",
            Self::English => "en",
        }
    }

    pub(crate) fn texts(self) -> &'static Texts {
        match self {
            Self::German => &GERMAN,
            Self::English => &ENGLISH,
        }
    }
}

impl FromStr for Language {
    type Err = ();

    fn from_str(code: &str) -> Result<Self, ()> {
        match code {
            "de" => Ok(Self::German),
            "en" => Ok(Self::English),
            _ => Err(()),
        }
    }
}

pub(crate) struct Texts {
    pub title: &'static str,
    pub created: &'static str,
    pub reference: &'static str,
    pub no_reference: &'static str,
    pub how_to: &'static str,
    pub how_to_reference: &'static str,
    pub secrets: &'static str,
    pub devices: &'static str,
    pub to_change: &'static str,
    pub nothing_to_change: &'static str,
    pub removed: &'static str,
    pub search: &'static str,
    pub show: &'static str,
    pub show_all: &'static str,
    pub show_changed: &'static str,
    pub show_not_default: &'static str,
    pub open_all: &'static str,
    pub close_all: &'static str,
    pub nothing_found: &'static str,
    pub changed: &'static str,
    pub new: &'static str,
    pub replaced: &'static str,
    pub replaced_note: &'static str,
    pub new_note: &'static str,
    pub changes: [&'static str; 2],
    pub address: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub location: &'static str,
    pub product: &'static str,
    pub application: &'static str,
    pub parameters: &'static str,
    pub parameter: &'static str,
    pub value: &'static str,
    pub before: &'static str,
    pub default: &'static str,
    pub read_only: &'static str,
    pub empty: &'static str,
    pub hidden: &'static str,
    pub objects: &'static str,
    pub number: &'static str,
    pub object: &'static str,
    pub function: &'static str,
    pub links: &'static str,
    pub no_links: &'static str,
    pub flags: &'static str,
    /// Communication, read, write, transmit, update, read on init.
    pub flag_letters: [char; 6],
    pub flags_note: &'static str,
    pub no_product_data: &'static str,
    pub nothing_to_set: &'static str,
}

static GERMAN: Texts = Texts {
    title: "Geräteparameter",
    created: "Erstellt am",
    reference: "Referenzprojekt",
    no_reference: "Ohne Referenzprojekt erstellt, Änderungen sind deshalb nicht markiert.",
    how_to: "Die Seiten und Parameter stehen in derselben Reihenfolge wie in ETS.",
    how_to_reference: "Öffne das Referenzprojekt in ETS, lies zuerst die Gruppenadressen ein \
        und stelle dann die markierten Werte ein. Arbeite jedes Gerät von oben nach unten ab, \
        weil manche Werte weitere Parameter erst sichtbar machen.",
    secrets: "Diese Datei kann Passwörter und PINs enthalten, die in Geräten eingestellt sind.",
    devices: "Geräte",
    to_change: "Zu ändernde Geräte",
    nothing_to_change: "Alle Geräte stimmen mit dem Referenzprojekt überein.",
    removed: "Nicht mehr vorhandene Geräte",
    search: "Suchen",
    show: "Anzeigen",
    show_all: "Alles",
    show_changed: "Nur Änderungen",
    show_not_default: "Nur vom Standard Abweichendes",
    open_all: "Alle aufklappen",
    close_all: "Alle zuklappen",
    nothing_found: "Nichts gefunden.",
    changed: "geändert",
    new: "neu",
    replaced: "ersetzt",
    replaced_note: "Im Referenzprojekt steht hier ein anderes Produkt oder eine andere Version \
        der Applikation. Markiert ist alles, was von einem frisch eingefügten Gerät abweicht.",
    new_note: "Dieses Gerät fehlt im Referenzprojekt. Markiert ist alles, was von einem frisch \
        eingefügten Gerät abweicht.",
    changes: ["Änderung", "Änderungen"],
    address: "Physikalische Adresse",
    name: "Name",
    description: "Beschreibung",
    location: "Ort",
    product: "Produkt",
    application: "Applikation",
    parameters: "Parameter",
    parameter: "Parameter",
    value: "Wert",
    before: "Vorher",
    default: "Standard",
    read_only: "nur Anzeige",
    empty: "leer",
    hidden: "in ETS ausgeblendet",
    objects: "Kommunikationsobjekte",
    number: "Nr.",
    object: "Objekt",
    function: "Funktion",
    links: "Gruppenadressen",
    no_links: "keine",
    flags: "Flags",
    flag_letters: ['K', 'L', 'S', 'Ü', 'A', 'I'],
    flags_note: "K Kommunikation, L Lesen, S Schreiben, Ü Übertragen, A Aktualisieren, \
        I Lesen beim Initialisieren. Auf die erste Gruppenadresse sendet das Objekt.",
    no_product_data: "Die Produktdaten dieses Geräts fehlen im Projekt. Die Parameter können \
        deshalb nicht angezeigt werden.",
    nothing_to_set: "Dieses Gerät hat keine einstellbaren Parameter.",
};

static ENGLISH: Texts = Texts {
    title: "Device parameters",
    created: "Created on",
    reference: "Reference project",
    no_reference: "Created without a reference project, so changes are not marked.",
    how_to: "Pages and parameters are in the same order as in ETS.",
    how_to_reference: "Open the reference project in ETS, import the group addresses first, and \
        then set the marked values. Work through each device from top to bottom, because some \
        values make further parameters visible.",
    secrets: "This file can contain passwords and PINs that are set in devices.",
    devices: "Devices",
    to_change: "Devices to change",
    nothing_to_change: "All devices match the reference project.",
    removed: "Devices that no longer exist",
    search: "Search",
    show: "Show",
    show_all: "Everything",
    show_changed: "Changes only",
    show_not_default: "Differences from default only",
    open_all: "Expand all",
    close_all: "Collapse all",
    nothing_found: "Nothing found.",
    changed: "changed",
    new: "new",
    replaced: "replaced",
    replaced_note: "The reference project has another product or another version of the \
        application here. Everything that differs from a newly added device is marked.",
    new_note: "This device is not in the reference project. Everything that differs from a newly \
        added device is marked.",
    changes: ["change", "changes"],
    address: "Individual address",
    name: "Name",
    description: "Description",
    location: "Location",
    product: "Product",
    application: "Application",
    parameters: "Parameters",
    parameter: "Parameter",
    value: "Value",
    before: "Before",
    default: "Default",
    read_only: "display only",
    empty: "empty",
    hidden: "hidden in ETS",
    objects: "Group objects",
    number: "No.",
    object: "Object",
    function: "Function",
    links: "Group addresses",
    no_links: "none",
    flags: "Flags",
    flag_letters: ['C', 'R', 'W', 'T', 'U', 'I'],
    flags_note: "C communication, R read, W write, T transmit, U update, I read on init. The \
        object sends to the first group address.",
    no_product_data: "The project lacks the product data of this device, so its parameters cannot \
        be shown.",
    nothing_to_set: "This device has no parameters to set.",
};
