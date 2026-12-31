//! Records the telegrams on the bus and shows them with the names of a project.
//!
//! [`Recorder`] listens in the background and never sends anything to the bus.
//! [`Names`] turns a [`Telegram`] into a [`Row`] of texts, and [`Filter`]
//! chooses among them.

mod filter;
mod names;
mod recorder;
mod telegram;
mod value;

pub use filter::{Filter, Matcher};
pub use names::{Column, Names, Row};
pub use recorder::{MAX_TELEGRAMS, Recorder, State};
pub use telegram::{Service, Telegram};
pub use value::{Language, describe_value};
