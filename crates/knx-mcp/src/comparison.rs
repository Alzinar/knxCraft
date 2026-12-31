//! The tools that compare two projects.

use std::fs::File;
use std::io::Write;
use std::sync::Arc;

use knx_project::{Device, ProjectDifference, ProjectFile, Side, differences};
use knx_report::{Entry, Kind, Language, State, comparison_html, tables, today};
use serde_json::{Value, json};

use crate::tools::{Arguments, Outcome, Server, text, tool};

pub fn list() -> Vec<Value> {
    let project = json!({
        "type": "string",
        "description": "Project 1: handle from open_project. It is compared with all edits"
    });
    let other = json!({
        "type": "string",
        "description": "Project 2: another handle from open_project, also with its edits. \
            Without it, project 2 is project 1 as it was opened, so the differences are the \
            edits since then"
    });
    let language = json!({
        "type": "string",
        "description": "Language of the names and the product texts: de or en. Default: en"
    });
    vec![
        tool(
            "compare_projects",
            "Lists what differs between two projects, or what was edited since a project was \
             opened: devices with their settings, links and texts, and groups. Names of \
             buildings, rooms, areas and lines only appear in the location of the devices. If \
             has_more is true, call it again with next_after.",
            [true, false],
            json!({
                "project": project,
                "other": other,
                "only": {
                    "type": "string",
                    "enum": ["devices", "groups"],
                    "description": "Default: both"
                },
                "search": {
                    "type": "string",
                    "description": "Only devices and groups whose title or differences contain \
                        this text"
                },
                "after": {
                    "type": "integer",
                    "description": "next_after of the last answer. Default: 0, from the start"
                },
                "count": {
                    "type": "integer",
                    "description": "About how many differences to return. A device or group is \
                        never split. Default: 200"
                },
                "language": language
            }),
            vec!["project"],
        ),
        tool(
            "export_comparison",
            "Writes the comparison of two projects to a new file: as an HTML report for people, \
             or the groups that are new or changed in project 1 as XML for \"Import group \
             addresses\" in ETS. For the groups of the other project, swap the two.",
            [false, false],
            json!({
                "project": project,
                "other": other,
                "content": { "type": "string", "enum": ["report", "groups"] },
                "path": {
                    "type": "string",
                    "description": "A file that does not exist yet, .html for the report or .xml \
                        for the groups"
                },
                "language": language
            }),
            vec!["project", "content", "path"],
        ),
    ]
}

struct Compared<'a> {
    files: [&'a ProjectFile; 2],
    /// The names of the files that were opened.
    names: [String; 2],
    difference: ProjectDifference,
    /// Of the words. Products may have texts in more languages.
    language: Language,
}

impl Server {
    fn compare(&self, arguments: &Arguments) -> Result<Compared<'_>, String> {
        let code = arguments.language()?;
        let base = code.split('-').next().unwrap_or_default();
        let language = base.parse().unwrap_or(Language::English);
        let handle = arguments.text("project")?;
        let first = self.opened(handle)?;
        let (files, names) = match arguments.optional("other")? {
            Some(other) if other == handle => {
                return Err(
                    "project and other are the same. To see the edits since the project was \
                     opened, leave out other"
                        .into(),
                );
            }
            Some(other) => {
                let second = self.opened(other)?;
                let names = [first.file_name.clone(), second.file_name.clone()];
                ([&first.file, &second.file], names)
            }
            None => {
                let (edited, opened) = match language {
                    Language::German => ("mit den Änderungen", "wie geöffnet"),
                    Language::English => ("with the edits", "as opened"),
                };
                let names = [edited, opened].map(|state| format!("{} ({state})", first.file_name));
                ([&first.file, &first.original], names)
            }
        };
        let devices = |file: &ProjectFile| -> Result<Vec<Arc<Device>>, String> {
            let devices = file.devices(code).map_err(text)?;
            Ok(devices.into_iter().map(Arc::new).collect())
        };
        let [a, b] = files;
        let difference = differences((a, &devices(a)?), (b, &devices(b)?)).map_err(text)?;
        Ok(Compared {
            files,
            names,
            difference,
            language,
        })
    }

    pub(crate) fn compare_projects(&self, arguments: &Arguments) -> Outcome {
        let search = arguments.optional("search")?.unwrap_or("").to_lowercase();
        let after = arguments.count("after", 0)?;
        let after = usize::try_from(after).unwrap_or(usize::MAX);
        let count = arguments.count("count", 200)?;
        let (with_devices, with_groups) = match arguments.optional("only")? {
            None => (true, true),
            Some("devices") => (true, false),
            Some("groups") => (false, true),
            Some(_) => return Err("only must be devices or groups".into()),
        };
        let compared = self.compare(arguments)?;
        let styles = compared.files.map(|file| file.groups().style());
        let tables = tables(&compared.difference, styles, compared.language);

        let devices = tables.devices.iter().filter(|_| with_devices);
        let groups = tables.groups.iter().filter(|_| with_groups);
        let found: Vec<_> = devices
            .chain(groups)
            .filter(|entry| contains(entry, &search))
            .collect();
        let (mut devices, mut groups) = (Vec::new(), Vec::new());
        let mut returned = 0;
        let mut next = after.min(found.len());
        for entry in &found[next..] {
            // One without rows takes space too.
            let size = entry.rows.len().max(1) as u64;
            if returned > 0 && returned + size > count {
                break;
            }
            returned += size;
            next += 1;
            let list = match entry.kind {
                Kind::Device => &mut devices,
                Kind::Range | Kind::Group => &mut groups,
            };
            list.push(shown(entry));
        }
        let project = |side: usize| json!({ "name": compared.files[side].name(), "file": compared.names[side] });
        let mut answer = json!({
            "project_1": project(0),
            "project_2": project(1),
            "different_devices": tables.devices.len(),
            "different_groups": tables.groups.len(),
            "devices": devices,
            "groups": groups,
            "has_more": next < found.len(),
            "next_after": next,
        });
        if !search.is_empty() {
            answer["found"] = json!(found.len());
        }
        Ok(answer)
    }

    pub(crate) fn export_comparison(&self, arguments: &Arguments) -> Outcome {
        let path = arguments.text("path")?;
        let is_report = match arguments.text("content")? {
            "report" => true,
            "groups" => false,
            _ => return Err("content must be report or groups".into()),
        };
        let compared = self.compare(arguments)?;
        let (files, difference) = (compared.files, &compared.difference);
        let (content, note) = if is_report {
            let [first, second] = &compared.names;
            let projects = [(files[0], &**first), (files[1], &**second)];
            let page = comparison_html(difference, projects, compared.language, &today());
            let note = "The page can contain passwords and PINs that are set in devices. Tell \
                the user.";
            (page, note)
        } else {
            if difference.groups_to_import(Side::First).next().is_none() {
                return Err("project 1 has no new or changed groups, so there is no file".into());
            }
            let groups = difference.to_ets_import(files[0], Side::First);
            let note = "ETS adds these groups and changes existing ones with the same address, \
                but deletes none.";
            (groups.map_err(text)?, note)
        };
        let failed = |error| format!("{path}: {error}");
        let mut file = File::create_new(path).map_err(failed)?;
        file.write_all(content.as_bytes()).map_err(failed)?;
        Ok(json!({ "saved": path, "note": note }))
    }
}

fn contains(entry: &Entry, search: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(search);
    let mut rows = entry.rows.iter();
    has(&entry.title)
        || rows.any(|row| {
            let mut values = [&row.first, &row.second].into_iter().flatten();
            has(&row.name) || values.any(|value| has(value))
        })
}

fn shown(entry: &Entry) -> Value {
    let rows = entry
        .rows
        .iter()
        .map(|row| json!({ "name": row.name, "project_1": row.first, "project_2": row.second }));
    let mut shown = json!({
        "title": entry.title,
        "state": match entry.state {
            State::Changed => "changed",
            State::OnlyFirst => "only in project 1",
            State::OnlySecond => "only in project 2",
        },
        "differences": rows.collect::<Vec<_>>(),
    });
    if let Some(note) = entry.note {
        shown["note"] = json!(note);
    }
    shown
}
