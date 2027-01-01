//! Reads and edits KNX project data without losing content it does not know.
//!
//! Errors are typed so that a user interface can show them in any language.
//! Their `Display` text is English and meant for logs.

mod address;
mod archive;
mod compare;
mod coupler;
mod create;
mod dependents;
mod devices;
mod difference;
mod groups;
mod history;
mod image;
mod import;
mod interfaces;
mod links;
mod parameters;
mod password;
mod products;
mod program;
mod properties;
mod rtf;
mod script;
mod structure;
mod tables;
mod values;
mod xml;

use std::fmt;

pub use address::{DatapointType, GroupAddress, GroupAddressStyle};
pub use archive::ProjectFile;
pub use compare::{
    Comparison, DeviceComparison, DeviceState, ObjectChange, ParameterChange, compare,
};
pub use coupler::FilterTable;
pub use devices::{Device, Flags, GroupObject, LinkedGroup};
pub use difference::{
    Aspect, DeviceDifference, Difference, GroupDifference, ObjectName, ProjectDifference, Side,
    Value, differences,
};
pub use groups::{Group, GroupAddresses, GroupEntry, GroupRange};
pub use history::Step;
pub use image::{
    DeviceImage, HiddenSetting, Location, PropertySetting, Segment, SegmentKind, SettingInMemory,
    TypedProperty,
};
pub use import::ProductFile;
pub use interfaces::SecureTunnel;
pub use links::Link;
pub use parameters::{Effects, ParameterEdit};
pub use products::Product;
pub use program::Parameter;
pub use properties::Property;
pub use structure::{DeviceDetails, GroupDetails, Loaded, Place, PlaceKind, location_types};
pub use tables::{Form, NO_ADDRESS, Tables};

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    Io(String),
    /// The ZIP archive is damaged or uses an unsupported feature.
    Archive(String),
    /// The archive does not contain exactly one project.
    NotAProject,
    /// The archive does not contain products.
    NotAProductFile,
    /// The project is protected and no password was given.
    PasswordProtected,
    WrongPassword,
    Xml(String),
    /// The document has no place for group addresses, or more than one.
    NoGroupAddressList,
    /// An element lacks an attribute, or its value is not valid.
    InvalidAttribute {
        element: String,
        attribute: &'static str,
    },
    InvalidStyle(String),
    InvalidAddress(String),
    InvalidDatapointType(String),
    InvalidRange {
        start: u16,
        end: u16,
    },
    /// XML cannot store this name.
    InvalidName(String),
    NotFound(String),
    /// This type of location cannot be added there.
    WrongLocation(String),
    AddressInUse(u16),
    /// The range overlaps the existing range with this ID.
    RangeOverlaps(String),
    /// No group of the required level contains the address.
    NoRangeFor(u16),
    RangeNotEmpty(String),
    /// Something else in the project, such as a device, uses this address.
    StillReferenced(String),
    /// Something else in the project than its place refers to this device.
    DeviceStillReferenced(String),
    /// The document does not contain the devices, so it cannot show whether
    /// this address is still in use.
    UsesUnknown(String),
    /// The document does not contain the devices.
    NoDevices,
    /// Links and devices can only be edited in projects of ETS 5.7 or later.
    OldFormat(String),
    /// Not the individual address of a device, such as `1.1.5`.
    InvalidDeviceAddress(String),
    DeviceAddressInUse(String),
    /// The product cannot be connected to the line of this address.
    WrongMedium(String),
    /// The objects that share a group address must have the same size.
    SizeMismatch {
        object: String,
        group: String,
    },
    /// The product data of this device type cannot be evaluated in reasonable
    /// time, for example because it refers to itself.
    ProductTooComplex(String),
    /// The project lacks the product data of this device.
    NoProductData(String),
    /// The setting is hidden or cannot be changed by the user.
    NotEditable(String),
    /// The setting does not allow this value.
    InvalidValue {
        parameter: String,
        value: String,
        /// The allowed range or choices. Empty if unknown.
        allowed: String,
    },
    /// Another setting is calculated from this one, and the calculation with this
    /// ID in the product data fails or is of a kind that is not supported.
    NotCalculated(String),
    /// All numbers for new IDs are used up.
    IdsExhausted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(f, "file access failed: {message}"),
            Self::Archive(message) => write!(f, "cannot read the archive: {message}"),
            Self::NotAProject => write!(f, "the archive does not contain exactly one project"),
            Self::NotAProductFile => write!(f, "the file does not contain products"),
            Self::PasswordProtected => write!(f, "the project is protected with a password"),
            Self::WrongPassword => write!(f, "the password is wrong"),
            Self::Xml(message) => write!(f, "invalid XML: {message}"),
            Self::NoGroupAddressList => {
                write!(
                    f,
                    "the document does not have exactly one group address list"
                )
            }
            Self::InvalidAttribute { element, attribute } => {
                write!(f, "missing or invalid attribute {attribute} in {element}")
            }
            Self::InvalidStyle(text) => write!(f, "unknown group address style: {text}"),
            Self::InvalidAddress(text) => write!(f, "invalid group address: {text}"),
            Self::InvalidDatapointType(text) => write!(f, "invalid datapoint type: {text}"),
            Self::InvalidRange { start, end } => write!(f, "invalid range: {start} to {end}"),
            Self::InvalidName(name) => write!(f, "invalid name: {name:?}"),
            Self::WrongLocation(kind) => {
                write!(f, "a location of type {kind} cannot be added here")
            }
            Self::NotFound(id) => write!(f, "not found: {id}"),
            Self::AddressInUse(raw) => write!(f, "group address already exists: {raw}"),
            Self::RangeOverlaps(id) => write!(f, "the range overlaps {id}"),
            Self::NoRangeFor(raw) => write!(f, "no group contains the address {raw}"),
            Self::RangeNotEmpty(id) => write!(f, "the group is not empty: {id}"),
            Self::StillReferenced(id) => write!(f, "the group address is still in use: {id}"),
            Self::DeviceStillReferenced(id) => write!(
                f,
                "something else in the project still refers to the device: {id}"
            ),
            Self::UsesUnknown(id) => write!(
                f,
                "this file does not show whether the group address is still in use: {id}"
            ),
            Self::NoDevices => write!(f, "this file does not contain the devices"),
            Self::OldFormat(schema) => {
                write!(
                    f,
                    "devices cannot be edited in this project format: {schema}"
                )
            }
            Self::InvalidDeviceAddress(text) => {
                write!(f, "not an individual address of a device: {text}")
            }
            Self::DeviceAddressInUse(address) => {
                write!(f, "the project already uses the address {address}")
            }
            Self::WrongMedium(address) => write!(
                f,
                "the line of {address} has another bus medium than the product"
            ),
            Self::SizeMismatch { object, group } => write!(
                f,
                "the object has {object}, but the group address is used with {group}"
            ),
            Self::ProductTooComplex(id) => {
                write!(f, "the product data is too complex to evaluate: {id}")
            }
            Self::NoProductData(id) => write!(f, "the product data is missing: {id}"),
            Self::NotEditable(name) => write!(f, "the setting cannot be changed: {name}"),
            Self::InvalidValue {
                parameter,
                value,
                allowed,
            } => write!(
                f,
                "{parameter} does not allow the value {value:?} (allowed: {allowed})"
            ),
            Self::NotCalculated(id) => write!(
                f,
                "other settings depend on this one and cannot be calculated: {id}"
            ),
            Self::IdsExhausted => write!(f, "no free ID is left"),
        }
    }
}

impl std::error::Error for Error {}
