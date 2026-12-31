//! The tools that record what is sent on the bus.

use std::collections::BTreeSet;
use std::thread;
use std::time::{Duration, Instant};

use knx_ip::Interface;
use knx_monitor::{Column, Filter, Language, MAX_TELEGRAMS, Names, Recorder, State, Telegram};
use knx_project::Place;
use serde_json::{Value, json};

use crate::groups::Target;
use crate::locations;
use crate::tools::{Arguments, Outcome, Server, interface, text, tool};

const LONGEST_WAIT: u64 = 50;
const DEFAULT_COUNT: u64 = 200;
const MOST: u64 = 1000;
/// Names of the arguments that filter by a column, in the order of
/// [`Column::ALL`]. The answer uses the same names.
const COLUMNS: [&str; 7] = [
    "time",
    "destination",
    "destination_name",
    "source",
    "source_name",
    "type",
    "value",
];

pub(crate) struct Recording {
    recorder: Recorder,
    /// Handle of the project that the names come from.
    project: Option<String>,
    telegrams: Vec<Telegram>,
}

impl Recording {
    fn receive(&mut self) {
        self.telegrams.extend(self.recorder.take());
        let surplus = self.telegrams.len().saturating_sub(MAX_TELEGRAMS);
        self.telegrams.drain(..surplus);
    }

    fn state(&self) -> Value {
        let mut answer = match self.recorder.state() {
            State::Connecting => json!({ "state": "connecting" }),
            State::Connected if self.recorder.is_paused() => json!({ "state": "paused" }),
            State::Connected => json!({ "state": "recording" }),
            State::Reconnecting(error) => json!({
                "state": "connection lost, trying again",
                "error": error.to_string(),
            }),
            State::Ended(None) => json!({ "state": "stopped" }),
            State::Ended(Some(error)) => {
                json!({ "state": "stopped", "error": error.to_string() })
            }
        };
        let lost = self.recorder.connections_lost();
        if lost > 0 {
            answer["connections_lost"] = json!(lost);
            answer["warning"] =
                json!("Telegrams that were sent while there was no connection are missing.");
        }
        answer
    }
}

/// `interface` describes the argument of the same name.
pub fn list(interface: &Value) -> Vec<Value> {
    let recording = json!({ "type": "string", "description": "Handle from start_recording" });
    let mut filters = json!({
        "recording": recording,
        "after": {
            "type": "integer",
            "description": "Only telegrams after this number. Give the next_after of the last \
                answer to go on from there. Default: 0"
        },
        "count": {
            "type": "integer",
            "description": "At most so many telegrams, the oldest ones first. Default: 200, at \
                most 1000"
        },
        "wait_seconds": {
            "type": "integer",
            "description": "If no telegram fits yet, wait up to so many seconds for one. Useful \
                when the user is asked to press a button. Default: 0, at most 50"
        },
        "groups": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Only telegrams to these group addresses, such as 1/2/3, or to those \
                in these main or middle groups, such as 1 or 1/2"
        },
        "locations": {
            "type": "array",
            "items": { "type": "string" },
            "description": "IDs from list_locations. Only telegrams that a device there, or in \
                a location inside it, has sent or whose group address it uses. Needs a project"
        },
        "language": {
            "type": "string",
            "description": "Language of the values, de or en. Default: en"
        }
    });
    for name in COLUMNS {
        let description = match name {
            "time" => {
                "Only telegrams whose local time contains this text. It looks like \
                 2026-12-31 18:05:00.123"
            }
            "type" => "Such as Read, Write or Response",
            _ => "Only telegrams where this contains the text. With = in front, it has to be equal",
        };
        filters[name] = json!({ "type": "string", "description": description });
    }
    vec![
        tool(
            "start_recording",
            "Begins to record the telegrams on the bus, in the background. Only listens and sends \
             nothing to the bus. Sees telegrams to group addresses and to all devices, but not \
             those between other programs and single devices. It uses one tunnel of the interface \
             until stop. Returns a handle for read_recording and control_recording.",
            [true, false],
            json!({
                "interface": interface,
                "project": {
                    "type": "string",
                    "description": "Handle from open_project. Gives the telegrams names, and \
                        values with their units. Without it, there are only addresses and bytes"
                }
            }),
            vec!["interface"],
        ),
        tool(
            "read_recording",
            "Shows recorded telegrams with time, destination, source, type and value. All filters \
             that are given have to fit. The recording goes on.",
            [true, false],
            filters,
            vec!["recording"],
        ),
        tool(
            "control_recording",
            "Pauses, resumes or stops a recording, or clears its telegrams. Telegrams during a \
             pause are not recorded. After stop, the telegrams can still be read, but it cannot \
             be resumed.",
            [false, true],
            json!({
                "recording": recording,
                "action": { "type": "string", "enum": ["pause", "resume", "stop", "clear"] }
            }),
            vec!["recording", "action"],
        ),
    ]
}

impl Server {
    pub(crate) fn start_recording(&mut self, arguments: &Arguments) -> Outcome {
        let project = arguments.optional("project")?;
        let file = match project {
            Some(_) => Some(&self.project(arguments)?.file),
            None => None,
        };
        let interface: Interface = interface(arguments, file)?;
        let host = interface.host.clone();
        let recorder = Recorder::start(interface, || {});
        // The connection fails by itself after some seconds.
        while matches!(recorder.state(), State::Connecting) {
            thread::sleep(Duration::from_millis(10));
        }
        if let State::Ended(Some(error)) = recorder.state() {
            return Err(format!("{host}: {error}"));
        }
        let recording = Recording {
            recorder,
            project: project.map(str::to_owned),
            telegrams: Vec::new(),
        };
        let mut answer = recording.state();
        let handle = self.handle("recording");
        self.recordings.insert(handle.clone(), recording);
        answer["recording"] = json!(handle);
        Ok(answer)
    }

    fn recording(&mut self, arguments: &Arguments) -> Result<&mut Recording, String> {
        let handle = arguments.text("recording")?;
        let recording = self.recordings.get_mut(handle);
        let recording = recording
            .ok_or_else(|| format!("no recording {handle}, call start_recording first"))?;
        recording.receive();
        Ok(recording)
    }

    pub(crate) fn read_recording(&mut self, arguments: &Arguments) -> Outcome {
        let after = arguments.count("after", 0)?;
        let count = arguments.count("count", DEFAULT_COUNT)?.clamp(1, MOST) as usize;
        let wait = arguments.count("wait_seconds", 0)?.min(LONGEST_WAIT);
        let end = Instant::now() + Duration::from_secs(wait);
        let language = Language::from_code(arguments.language()?);
        let project = self.recording(arguments)?.project.clone();
        // As the project is now, with all edits.
        let project = project.and_then(|handle| self.projects.get(&handle));
        let mut names = Names::default();
        let mut buildings = Vec::new();
        let mut style = knx_project::GroupAddressStyle::ThreeLevel;
        if let Some(project) = project {
            let groups = project.file.groups();
            let devices = project.file.devices("en").map_err(text)?;
            style = groups.style();
            buildings = project.file.buildings();
            names = Names::new(style, &groups.ranges().map_err(text)?, &buildings, &devices);
        }
        let mut filter = Filter::default();
        for (column, name) in filter.columns.iter_mut().zip(COLUMNS) {
            *column = arguments.optional(name)?.unwrap_or_default().to_owned();
        }
        for written in arguments.list("groups")? {
            match Target::parse(written, style)? {
                Target::Address(address) => filter.groups.extend([address.raw()]),
                Target::Range { start, end } => filter.groups.extend(start..=end),
            }
        }
        for id in arguments.list("locations")? {
            add_with_inside(locations::find(&buildings, id)?, &mut filter.places);
        }
        let matcher = filter.matcher(&names);

        let recording = self.recording(arguments)?;
        let mut next = after;
        let mut found = Vec::new();
        let mut has_more = false;
        loop {
            let first = recording.telegrams.partition_point(|t| t.number <= next);
            for telegram in &recording.telegrams[first..] {
                let row = names.row(telegram, language);
                if !matcher.accepts(telegram, &row) {
                    next = telegram.number;
                    continue;
                }
                if found.len() == count {
                    has_more = true;
                    break;
                }
                next = telegram.number;
                let mut entry = json!({ "number": telegram.number });
                for (column, name) in Column::ALL.into_iter().zip(COLUMNS) {
                    entry[name] = json!(row.text(column));
                }
                entry["bytes"] = json!(telegram.raw());
                found.push(entry);
            }
            if !found.is_empty() || Instant::now() >= end || recording.recorder.has_ended() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
            recording.receive();
        }
        let mut answer = recording.state();
        answer["telegrams"] = found.into();
        answer["has_more"] = json!(has_more);
        answer["next_after"] = json!(next);
        answer["recorded"] = json!(recording.telegrams.len());
        // The oldest ones make room for new ones.
        let oldest = recording.telegrams.first().map_or(1, |t| t.number);
        if oldest > after + 1 {
            answer["oldest_number"] = json!(oldest);
        }
        Ok(answer)
    }

    pub(crate) fn control_recording(&mut self, arguments: &Arguments) -> Outcome {
        let action = arguments.text("action")?;
        let recording = self.recording(arguments)?;
        let recorder = &recording.recorder;
        match action {
            "pause" | "resume" if recorder.has_ended() => {
                return Err("the recording was stopped. Call start_recording for a new one".into());
            }
            "pause" => recorder.set_paused(true),
            "resume" => recorder.set_paused(false),
            "clear" => recording.telegrams.clear(),
            "stop" => {
                recorder.stop();
                while !recorder.has_ended() {
                    thread::sleep(Duration::from_millis(10));
                }
                // Some may have arrived in the meantime.
                recording.receive();
            }
            _ => return Err("the action must be pause, resume, stop or clear".into()),
        }
        let mut answer = recording.state();
        answer["recorded"] = json!(recording.telegrams.len());
        Ok(answer)
    }
}

fn add_with_inside(place: &Place, found: &mut BTreeSet<String>) {
    found.insert(place.id.clone());
    for inside in &place.places {
        add_with_inside(inside, found);
    }
}
