//! Talks to the server like an AI assistant does, with a made-up push button on
//! the simulated bus.

#[path = "../../knx-load/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;
#[path = "../../knx-app/tests/common/mod.rs"]
#[allow(dead_code)]
mod house;

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;

use common::{DEVICE, LOADED_MEMORY, START, archive_with_code, button, project_archive, serve};
use knx_sim::{Passwords, SimulatedDevice, lock};
use serde_json::{Value, json};

struct Client {
    server: Child,
    /// `None` after the client has hung up.
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    id: u32,
}

impl Client {
    fn start() -> Self {
        let mut server = Command::new(env!("CARGO_BIN_EXE_knx-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: server.stdin.take(),
            output: BufReader::new(server.stdout.take().unwrap()),
            server,
            id: 0,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request =
            json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        writeln!(self.input.as_mut().unwrap(), "{request}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], self.id);
        answer
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({ "name": tool, "arguments": arguments });
        let result = self.request("tools/call", params)["result"].take();
        let text = result["content"][0]["text"].as_str().unwrap();
        if result["isError"] == true {
            return Err(text.to_owned());
        }
        Ok(serde_json::from_str(text).unwrap())
    }

    fn open(&mut self, name: &str) -> String {
        self.open_archive(name, project_archive())
    }

    fn open_archive(&mut self, name: &str, archive: Vec<u8>) -> String {
        let path = file(name);
        std::fs::write(&path, archive).unwrap();
        let opened = self.call("open_project", json!({ "path": path })).unwrap();
        assert_eq!(opened["name"], "Sample");
        opened["project"].as_str().unwrap().to_owned()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// A path for a file that does not exist.
fn file(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn speaks_both_forms_of_the_protocol() {
    let mut client = Client::start();
    let version =
        |version: &str| json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": version } });
    let discovered = client.request("server/discover", version("2026-07-28"));
    assert_eq!(discovered["result"]["resultType"], "complete");
    assert_eq!(
        discovered["result"]["supportedVersions"][0],
        json!("2026-07-28")
    );
    let refused = client.request("tools/list", version("1900-01-01"));
    assert_eq!(refused["error"]["code"], -32022);
    assert_eq!(refused["error"]["data"]["requested"], "1900-01-01");

    let old = client.request("initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(old["result"]["protocolVersion"], "2025-06-18");
    // Notifications get no answer, so the next line answers the next request.
    writeln!(
        client.input.as_mut().unwrap(),
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    let tools = client.request("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 28);
    let unknown = client.request("tools/call", json!({ "name": "nothing" }));
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(
        client.request("nothing", json!({}))["error"]["code"],
        -32601
    );
}

#[test]
fn edits_and_programs_a_device() {
    let simulator = button();
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("edit.knxproj");

    let found = client
        .call(
            "get_device",
            json!({ "project": project, "address": "1.1.5", "search": "colour" }),
        )
        .unwrap();
    let parameter = &found["parameters"][0];
    assert_eq!(parameter["value"], "Off");
    assert_eq!(parameter["allowed"], "0 = Off, 2 = Blue, 7 = White");

    let plan = json!({ "project": project, "address": "1.1.5", "interface": interface });
    let nothing = client.call("plan_programming", plan.clone()).unwrap();
    assert_eq!(nothing["changed_bytes"], json!([]));
    assert_eq!(nothing["plan"], Value::Null);

    let set = |value: &str| {
        json!({
            "project": project, "address": "1.1.5", "parameter": parameter["id"], "value": value
        })
    };
    client.call("set_parameter", set("Blue")).unwrap();
    let planned = client.call("plan_programming", plan.clone()).unwrap();
    assert_eq!(
        planned["changed_bytes"],
        json!([{ "address": "0x5007", "before": "09", "after": "29" }])
    );
    assert_eq!(planned["settings"][0]["before"], "Off");
    assert_eq!(planned["settings"][0]["after"], "Blue");
    assert_eq!(planned["bytes_written"], 8);

    // Nothing happens without the consent of the user.
    let refused = client.call(
        "program_device",
        json!({ "plan": planned["plan"], "user_agreed": false }),
    );
    assert!(refused.is_err());
    let memory = || lock(&simulator).device.memory[START..START + 16].to_vec();
    assert_eq!(memory(), LOADED_MEMORY);

    let log = file("telegrams.log");
    let arguments = json!({
        "plan": planned["plan"], "user_agreed": true, "telegram_log": log
    });
    let done = client.call("program_device", arguments.clone()).unwrap();
    assert_eq!(done["changed_bytes"], planned["changed_bytes"]);
    assert_eq!(memory()[3], 0x29);
    let log = std::fs::read_to_string(log).unwrap();
    assert!(log.contains("> 1.1.5 MemoryWrite 0x5007 (3) 29 00 05"));
    // The plan is used up.
    assert!(client.call("program_device", arguments).is_err());

    // The way back needs no other project.
    client.call("set_parameter", set("Off")).unwrap();
    let back = client.call("plan_programming", plan).unwrap();
    client
        .call(
            "program_device",
            json!({ "plan": back["plan"], "user_agreed": true }),
        )
        .unwrap();
    assert_eq!(memory(), LOADED_MEMORY);
}

#[test]
fn shows_and_keeps_hidden_settings_of_the_device() {
    let simulator = button();
    lock(&simulator).device.memory[START + 5] = 7;
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("hidden.knxproj");
    let plan = json!({ "project": project, "address": "1.1.5", "interface": interface });
    let kept = json!([{
        "address": "0x5009", "device": "07", "project": "05",
        "settings": [{ "id": "P-5", "name": "Lock value" }]
    }]);
    let nothing = client.call("plan_programming", plan.clone()).unwrap();
    assert_eq!(nothing["hidden_settings_kept"]["bytes"], kept);
    assert_eq!(nothing["plan"], Value::Null);

    let edit = json!({
        "project": project, "address": "1.1.5", "parameter": "P-3_R-3", "value": "Blue"
    });
    client.call("set_parameter", edit).unwrap();
    let planned = client.call("plan_programming", plan).unwrap();
    assert_eq!(planned["hidden_settings_kept"]["bytes"], kept);
    assert_eq!(planned["changed_bytes"].as_array().unwrap().len(), 1);
    let agreed = json!({ "plan": planned["plan"], "user_agreed": true });
    client.call("program_device", agreed).unwrap();
    let memory = lock(&simulator).device.memory[START..START + 16].to_vec();
    assert_eq!((memory[3], memory[5]), (0x29, 7));
}

#[test]
fn makes_no_plan_for_a_device_with_other_settings() {
    let simulator = button();
    lock(&simulator).device.memory[START + 1] = 9;
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("other.knxproj");
    let error = client
        .call(
            "plan_programming",
            json!({ "project": project, "address": "1.1.5", "interface": interface }),
        )
        .unwrap_err();
    assert!(error.contains("0x5005"), "{error}");
    assert_eq!(lock(&simulator).device.restarts, 0);
}

/// A push button behind a secure interface. Returns the port.
fn serve_secure(device_code: &'static str) -> u16 {
    let simulator = button();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = simulator.clone();
    thread::spawn(move || {
        let passwords = Passwords {
            user: 2,
            user_password: "tunnel".into(),
            device_authentication: device_code.into(),
        };
        knx_sim::serve_secure(&shared, &listener, &passwords)
    });
    port
}

#[test]
fn takes_the_keys_of_a_secure_interface_from_the_project() {
    let port = serve_secure("device");
    let other = serve_secure("other");
    let mut client = Client::start();
    let project = client.open("secure.knxproj");
    let plan = |project: &str, port: u16, tunnel: u8, skips_check: bool| {
        json!({
            "project": project,
            "address": knx_ip::format_address(DEVICE),
            "interface": {
                "host": "127.0.0.1", "port": port, "secure_device": "1.1.6", "tunnel": tunnel,
                "skip_identity_check": skips_check
            }
        })
    };
    let answer = client
        .call("plan_programming", plan(&project, port, 1, false))
        .unwrap();
    assert_eq!(answer["memory_before"][0]["address"], "0x5004");
    assert!(
        client
            .call("plan_programming", plan(&project, port, 2, false))
            .is_err()
    );

    // This interface does not have the code of the project.
    let refused = client.call("plan_programming", plan(&project, other, 1, false));
    assert!(refused.unwrap_err().contains("identity"));
    client
        .call("plan_programming", plan(&project, other, 1, true))
        .unwrap();

    // Without a usable code in the project, the check is not left out silently.
    for code in [None, Some("no key")] {
        let project = client.open_archive("no-code.knxproj", archive_with_code(code));
        let refused = client.call("plan_programming", plan(&project, port, 1, false));
        assert!(refused.unwrap_err().contains("skip_identity_check"));
        client
            .call("plan_programming", plan(&project, port, 1, true))
            .unwrap();
    }
}

#[test]
fn saves_only_to_new_files() {
    let mut client = Client::start();
    let project = client.open("save.knxproj");
    let existing =
        json!({ "project": project, "path": file("save.knxproj").with_file_name("save.knxproj") });
    std::fs::write(existing["path"].as_str().unwrap(), "x").unwrap();
    assert!(client.call("save_project", existing).is_err());
    let path = file("saved.knxproj");
    client
        .call("save_project", json!({ "project": project, "path": path }))
        .unwrap();
    assert!(path.exists());
}

#[test]
fn edits_group_addresses_and_links() {
    let mut client = Client::start();
    let project = client.open("groups.knxproj");
    let add = |group: &str, name: &str| json!({ "project": project, "group": group, "name": name });
    // The groups above have to exist.
    let early = client.call("add_group_address", add("1/2/3", "Lock"));
    assert!(early.unwrap_err().contains("no group for 1/2/3"));
    let early = client.call("add_group_address", add("1/2", "Upstairs"));
    assert!(early.unwrap_err().contains("no group for 1/2"));
    client
        .call("add_group_address", add("1", "Lights"))
        .unwrap();
    client
        .call("add_group_address", add("1/2", "Upstairs"))
        .unwrap();
    client
        .call("add_group_address", add("1/2/3", "Lock"))
        .unwrap();
    client
        .call("add_group_address", add("1/2/4", "Lock all"))
        .unwrap();
    for (group, reason) in [
        ("1", "overlaps"),
        ("1/2", "overlaps"),
        ("1/2/3", "exists already"),
        ("1/8", "is not a group address"),
        ("1-2", "is not a group address"),
        ("32", "is not a group address"),
    ] {
        let error = client
            .call("add_group_address", add(group, "x"))
            .unwrap_err();
        assert!(error.contains(reason), "{group}: {error}");
    }

    // The object is hidden until the lock is enabled.
    let link = |object: &str, group: &str, sending: bool| {
        json!({
            "project": project, "address": "1.1.5", "object": object, "group_address": group,
            "sending": sending
        })
    };
    let unlink = |group: &str| json!({ "project": project, "address": "1.1.5", "object": "1", "group_address": group });
    let hidden = client.call("link_group_object", link("1", "1/2/3", false));
    assert!(hidden.unwrap_err().contains("no visible group object 1"));
    let lock = |value: &str| {
        json!({
            "project": project, "address": "1.1.5", "parameter": "P-4_R-4", "value": value
        })
    };
    let shown = client.call("set_parameter", lock("Yes")).unwrap();
    assert_eq!(shown["now_shown"][0]["name"], "Lock value");
    assert_eq!(shown["group_objects_now_shown"][0]["number"], 1);
    assert!(shown.get("now_hidden").is_none() && shown.get("warning").is_none());
    client
        .call("link_group_object", link("1", "1/2/3", false))
        .unwrap();
    let linked = client
        .call("link_group_object", link("O-1_R-1", "1/2/4", true))
        .unwrap();
    assert_eq!(
        linked["group_addresses"],
        json!(["1/2/4 Lock all", "1/2/3 Lock"])
    );
    // The links would be lost, so the user has to agree.
    let refused = client.call("set_parameter", lock("No")).unwrap_err();
    assert!(refused.contains("1/2/4 Lock all"), "{refused}");
    let mut agreed = lock("No");
    agreed["remove_links"] = json!(true);
    let hidden = client.call("set_parameter", agreed).unwrap();
    assert_eq!(hidden["now_hidden"][0]["name"], "Lock value");
    assert_eq!(
        hidden["group_objects_now_hidden"][0]["group_addresses"],
        json!(["1/2/4 Lock all", "1/2/3 Lock"])
    );
    assert!(hidden["warning"].is_string());
    client.call("set_parameter", lock("Yes")).unwrap();
    for group in ["1/2/4", "1/2/3"] {
        client
            .call("link_group_object", link("1", group, false))
            .unwrap();
    }
    let missing = client.call("link_group_object", link("1", "1/2/5", false));
    assert!(missing.unwrap_err().contains("does not exist"));

    // Nothing changes if a part of the edit is not possible.
    let edit = |more: Value| {
        let mut arguments = json!({ "project": project, "group": "1/2/3" });
        for (name, value) in more.as_object().unwrap() {
            arguments[name] = value.clone();
        }
        arguments
    };
    let refused = client.call(
        "edit_group_address",
        edit(json!({ "name": "New", "new_address": "1/2/4" })),
    );
    assert!(refused.unwrap_err().contains("1/2/4 exists already"));
    client
        .call(
            "edit_group_address",
            edit(
                json!({ "new_address": "1/2/7", "datapoint_type": "1.003", "description": "Hall" }),
            ),
        )
        .unwrap();
    let list = json!({ "project": project, "search": "1/2/7" });
    let listed = client.call("list_group_addresses", list).unwrap();
    assert_eq!(
        listed["groups"],
        json!([
            { "group": "1", "name": "Lights", "description": "", "group_addresses": [] },
            { "group": "1/2", "name": "Upstairs", "description": "", "group_addresses": [{
                "address": "1/2/7", "name": "Lock", "description": "Hall",
                "datapoint_type": "DPST-1-3",
                "linked_objects": ["1.1.5 Button: 1 Lock, Input"]
            }] }
        ])
    );

    let delete = |group: &str| json!({ "project": project, "group": group });
    let used = client.call("delete_group_address", delete("1/2/7"));
    assert!(used.unwrap_err().contains("still in use"));
    let full = client.call("delete_group_address", delete("1/2"));
    assert!(full.unwrap_err().contains("not empty"));
    let left = client.call("unlink_group_object", unlink("1/2/4")).unwrap();
    assert_eq!(left["group_addresses"], json!(["1/2/7 Lock"]));
    let twice = client.call("unlink_group_object", unlink("1/2/4"));
    assert!(twice.unwrap_err().contains("not linked to 1/2/4"));
    client.call("unlink_group_object", unlink("1/2/7")).unwrap();
    for group in ["1/2/7", "1/2/4", "1/2", "1"] {
        client.call("delete_group_address", delete(group)).unwrap();
    }
    let empty = client.call("list_group_addresses", json!({ "project": project }));
    assert_eq!(empty.unwrap()["groups"], json!([]));
}

#[test]
fn compares_projects() {
    let mut client = Client::start();
    let project = client.open("compare-1.knxproj");
    let edits = json!({ "project": project });
    let compared = client.call("compare_projects", edits.clone()).unwrap();
    assert_eq!(compared["devices"], json!([]));
    assert_eq!(compared["groups"], json!([]));
    assert_eq!(compared["has_more"], false);
    let export = |content: &str, path: &PathBuf| json!({ "project": project, "content": content, "path": path });
    let xml = file("compare.xml");
    let refused = client.call("export_comparison", export("groups", &xml));
    assert!(refused.unwrap_err().contains("no new or changed groups"));
    assert!(!xml.exists());

    let blue = json!({
        "project": project, "address": "1.1.5", "parameter": "P-3_R-3", "value": "Blue"
    });
    client.call("set_parameter", blue).unwrap();
    for (group, name) in [("1", "Lights"), ("1/2", "Upstairs"), ("1/2/3", "Bath")] {
        let group = json!({ "project": project, "group": group, "name": name });
        client.call("add_group_address", group).unwrap();
    }

    // The edits since the project was opened.
    let compared = client.call("compare_projects", edits).unwrap();
    assert_eq!(
        compared["project_2"]["file"],
        "compare-1.knxproj (as opened)"
    );
    let [device] = &compared["devices"].as_array().unwrap()[..] else {
        panic!("{compared}");
    };
    assert_eq!(device["title"], "1.1.5 Button");
    assert_eq!(device["state"], "changed");
    let colour = &device["differences"][0];
    assert_eq!(colour["project_1"], "Blue");
    assert_eq!(colour["project_2"], "Off");
    let titles = |groups: &Value| -> Vec<String> {
        let groups = groups.as_array().unwrap().iter();
        groups
            .map(|g| g["title"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        titles(&compared["groups"]),
        ["1 Lights", "1/2 Upstairs", "1/2/3 Bath"]
    );
    assert_eq!(compared["groups"][2]["state"], "only in project 1");

    // Another project, the other way round.
    let other = client.open("compare-2.knxproj");
    let back = json!({ "project": other, "other": project });
    let compared = client.call("compare_projects", back.clone()).unwrap();
    assert_eq!(
        compared["devices"][0]["differences"][0]["project_2"],
        "Blue"
    );
    assert_eq!(compared["groups"][2]["state"], "only in project 2");
    let same = json!({ "project": project, "other": project });
    assert!(client.call("compare_projects", same).is_err());

    // In parts, and only some.
    let mut parts = Vec::new();
    let mut after = json!(0);
    loop {
        let mut part = back.clone();
        part["count"] = json!(1);
        part["after"] = after;
        let part = client.call("compare_projects", part).unwrap();
        parts.extend(titles(&part["devices"]));
        parts.extend(titles(&part["groups"]));
        after = part["next_after"].clone();
        if part["has_more"] == false {
            break;
        }
    }
    assert_eq!(
        parts,
        ["1.1.5 Button", "1 Lights", "1/2 Upstairs", "1/2/3 Bath"]
    );
    let some = json!({ "project": project, "only": "groups", "search": "bath" });
    let some = client.call("compare_projects", some).unwrap();
    assert_eq!(titles(&some["groups"]), ["1/2/3 Bath"]);
    assert_eq!(
        (&some["found"], &some["different_groups"]),
        (&json!(1), &json!(3))
    );

    client
        .call("export_comparison", export("groups", &xml))
        .unwrap();
    let groups = std::fs::read_to_string(&xml).unwrap();
    assert!(groups.contains("Bath"), "{groups}");
    let html = file("compare.html");
    let mut report = export("report", &html);
    report["language"] = json!("de");
    client.call("export_comparison", report.clone()).unwrap();
    let page = std::fs::read_to_string(html).unwrap();
    assert!(page.contains("lang=\"de\"") && page.contains("compare-1.knxproj (wie geöffnet)"));
    // An existing file stays as it is.
    assert!(client.call("export_comparison", report).is_err());
}

#[test]
fn adds_a_device() {
    let mut client = Client::start();
    let project = client.open("add.knxproj");
    let listed = client
        .call("list_products", json!({ "project": project }))
        .unwrap();
    // The interface has no application program in the project.
    assert_eq!(listed["products"].as_array().unwrap().len(), 1);
    let product = &listed["products"][0];
    assert_eq!(product["order_number"], "PB-1");
    let add = |address: &str| {
        json!({
            "project": project, "address": address, "product": product["product"], "name": "New"
        })
    };
    let taken = client.call("add_device", add("1.1.5")).unwrap_err();
    assert!(taken.contains("already uses the address 1.1.5"), "{taken}");
    client.call("add_device", add("1.1.7")).unwrap();
    let device = json!({ "project": project, "address": "1.1.7" });
    let found = client.call("get_device", device).unwrap();
    assert_eq!(found["name"], "New");
    assert_eq!(found["parameters"][0]["value"], "10");
    // The refusal has to survive saving, and to come before any connection.
    let path = file("added.knxproj");
    client
        .call("save_project", json!({ "project": project, "path": path }))
        .unwrap();
    let opened = client
        .call("open_project", json!({ "path": path }))
        .unwrap();
    for project in [&json!(project), &opened["project"]] {
        let plan = json!({
            "project": project, "address": "1.1.7", "interface": { "host": "127.0.0.1", "port": 9 }
        });
        let refused = client.call("plan_programming", plan).unwrap_err();
        assert!(refused.contains("the device is new"), "{refused}");
    }
}

#[test]
fn programs_links() {
    let simulator = button();
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("links.knxproj");
    for (group, name) in [("1", "Lights"), ("1/2", "Upstairs"), ("1/2/3", "Hall")] {
        let group = json!({ "project": project, "group": group, "name": name });
        client.call("add_group_address", group).unwrap();
    }
    let link = json!({
        "project": project, "address": "1.1.5", "object": "0", "group_address": "1/2/3"
    });
    client.call("link_group_object", link.clone()).unwrap();
    let plan = json!({ "project": project, "address": "1.1.5", "interface": interface });
    let program = |client: &mut Client| {
        let planned = client.call("plan_programming", plan.clone()).unwrap();
        let agreed = json!({ "plan": planned["plan"], "user_agreed": true });
        client.call("program_device", agreed).unwrap();
        planned
    };
    let planned = program(&mut client);
    assert_eq!(planned["settings"], json!([]));
    assert!(planned["warning"].is_string());
    assert_eq!(
        planned["group_objects"],
        json!([{
            "number": 0, "name": "Button", "function": "Switch",
            "before": [], "after": ["1/2/3 Hall"]
        }])
    );
    let memory = |address: usize, length: usize| {
        lock(&simulator).device.memory[address..address + length].to_vec()
    };
    assert_eq!(memory(0x4000, 5), [2, 0x11, 0x05, 0x0A, 0x03]);
    assert_eq!(memory(0x4201, 3), [1, 1, 0]);

    // The next plan starts from what the device has now.
    client.call("unlink_group_object", link).unwrap();
    let planned = program(&mut client);
    assert_eq!(planned["group_objects"][0]["before"], json!(["1/2/3 Hall"]));
    assert_eq!((memory(0x4000, 1), memory(0x4201, 1)), (vec![1], vec![0]));
}

#[test]
fn commissions_a_device() {
    let simulator = button();
    let mut device = SimulatedDevice::empty(0x0705);
    let properties = &lock(&simulator).device.properties.clone();
    for (key, value) in properties.iter().filter(|(key, _)| **key != (3, 13)) {
        device.properties.insert(*key, value.clone());
    }
    device.programming_mode = false;
    lock(&simulator).device = device;
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("commission.knxproj");
    let listed = client
        .call("list_products", json!({ "project": project }))
        .unwrap();
    let new = json!({
        "project": project, "address": "1.1.7", "name": "New",
        "product": listed["products"][0]["product"]
    });
    client.call("add_device", new).unwrap();
    let plan = json!({ "project": project, "address": "1.1.7", "interface": interface });

    // Nobody has pressed the button yet.
    let missing = client.call("plan_commissioning", plan.clone()).unwrap_err();
    assert!(missing.contains("programming mode"), "{missing}");
    lock(&simulator).device.programming_mode = true;
    let old = client.call("plan_commissioning", plan.clone()).unwrap();
    assert!(old["warning"].is_string() && old["check_first"].is_string());
    let agreed = |planned: &Value| json!({ "plan": planned["plan"], "user_agreed": true });
    let brighter = |value: &str| json!({ "project": project, "address": "1.1.7", "parameter": "P-2_R-2", "value": value });
    client.call("set_parameter", brighter("5")).unwrap();
    let outdated = client.call("commission_device", agreed(&old)).unwrap_err();
    assert!(outdated.contains("changed in the project"), "{outdated}");
    let planned = client.call("plan_commissioning", plan.clone()).unwrap();
    let not_agreed = json!({ "plan": planned["plan"], "user_agreed": false });
    assert!(client.call("commission_device", not_agreed).is_err());
    assert_eq!(lock(&simulator).device.address, 0xFFFF);

    client.call("commission_device", agreed(&planned)).unwrap();
    {
        let device = &lock(&simulator).device;
        assert_eq!((device.address, device.programming_mode), (0x1107, false));
        assert_eq!(device.memory[0x5007], 5);
    }
    // From now on, it is a device like the others, also after saving.
    let path = file("commissioned.knxproj");
    client
        .call("save_project", json!({ "project": project, "path": path }))
        .unwrap();
    let opened = client
        .call("open_project", json!({ "path": path }))
        .unwrap();
    for project in [&json!(project), &opened["project"]] {
        let plan = json!({ "project": project, "address": "1.1.7", "interface": interface });
        assert!(client.call("plan_commissioning", plan.clone()).is_err());
        let same = client.call("plan_programming", plan).unwrap();
        assert_eq!(same["changed_bytes"], json!([]));
    }
    client.call("set_parameter", brighter("6")).unwrap();
    let planned = client.call("plan_programming", plan).unwrap();
    client.call("program_device", agreed(&planned)).unwrap();
    assert_eq!(lock(&simulator).device.memory[0x5007], 6);
}

#[test]
fn describes_devices_and_puts_them_into_rooms() {
    let mut client = Client::start();
    let project = client.open("rooms.knxproj");
    let mut add = |kind: &str, name: &str, parent: Option<&Value>| {
        let mut new = json!({ "project": project, "type": kind, "name": name });
        if let Some(parent) = parent {
            new["parent"] = parent.clone();
        }
        let added = client.call("add_location", new);
        added.map(|mut added| added["added"].take())
    };
    let refused = add("Room", "Hall", None).unwrap_err();
    assert!(refused.contains("only Building, Area, Ground"), "{refused}");
    let house = add("Building", "House", None).unwrap();
    let hall = add("Room", "Hall", Some(&house)).unwrap();
    let attic = add("Room", "Attic", Some(&house)).unwrap();
    let refused = add("Floor", "x", Some(&hall)).unwrap_err();
    assert!(refused.contains("only DistributionBoard"), "{refused}");
    assert!(add("Room", "x", Some(&json!("P-0002-0_L-1"))).is_err());

    let edit = |more: Value| {
        let mut arguments = json!({ "project": project, "address": "1.1.5" });
        for (name, value) in more.as_object().unwrap() {
            arguments[name] = value.clone();
        }
        arguments
    };
    assert!(client.call("edit_device", edit(json!({}))).is_err());
    // Nothing changes if a part is not possible.
    let wrong = edit(json!({ "name": "x", "location": "P-0002-0_L-1" }));
    assert!(client.call("edit_device", wrong).is_err());
    client
        .call("edit_device", edit(json!({ "location": hall })))
        .unwrap();
    let edited = client.call(
        "edit_device",
        edit(json!({ "description": "at the door", "location": attic })),
    );
    assert_eq!(
        edited.unwrap(),
        json!({
            "address": "1.1.5", "name": "Button", "description": "at the door",
            "location": "House / Attic"
        })
    );
    client
        .call("edit_device", edit(json!({ "name": "Lamp" })))
        .unwrap();

    // Only locations, although other things have names too.
    let device = json!({ "project": project, "location": "P-0002-0_DI-1", "name": "x" });
    assert!(client.call("edit_location", device).is_err());
    let room = json!({
        "project": project, "location": hall, "name": "Hallway", "number": "0.1",
        "description": "dark"
    });
    client.call("edit_location", room).unwrap();
    let path = file("rooms-saved.knxproj");
    client
        .call("save_project", json!({ "project": project, "path": path }))
        .unwrap();
    let opened = client
        .call("open_project", json!({ "path": path }))
        .unwrap();
    let listed = client
        .call("list_locations", json!({ "project": opened["project"] }))
        .unwrap();
    let place = |id: &Value, kind: &str, name: &str| {
        json!({
            "id": id, "type": kind, "name": name, "number": "", "description": "",
            "devices": [], "locations": []
        })
    };
    let mut hall = place(&hall, "Room", "Hallway");
    hall["number"] = json!("0.1");
    hall["description"] = json!("dark");
    let mut attic = place(&attic, "Room", "Attic");
    attic["devices"] = json!(["1.1.5 Lamp"]);
    let mut house = place(&house, "Building", "House");
    house["locations"] = json!([hall, attic]);
    assert_eq!(listed["locations"], json!([house]));
}

#[test]
fn adds_a_device_from_a_product_file() {
    // The products of the project, but of another manufacturer.
    let mut source = zip::ZipArchive::new(Cursor::new(project_archive())).unwrap();
    let mut target = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        if entry.name().starts_with("P-") {
            continue;
        }
        let mut content = String::new();
        entry.read_to_string(&mut content).unwrap();
        let options = zip::write::SimpleFileOptions::default();
        let name = entry.name().replace("M-00FA", "M-00FB");
        target.start_file(name, options).unwrap();
        let content = content.replace("M-00FA", "M-00FB");
        target.write_all(content.as_bytes()).unwrap();
    }
    let path = file("products.knxprod");
    std::fs::write(&path, target.finish().unwrap().into_inner()).unwrap();

    let mut client = Client::start();
    let project = client.open("import.knxproj");
    let list = |search: &str| json!({ "project": project, "product_file": path, "search": search });
    let none = client.call("list_products", list("no such")).unwrap();
    assert_eq!(none["products"], json!([]));
    let listed = client.call("list_products", list("pb-1")).unwrap();
    let product = &listed["products"][0]["product"];
    assert!(product.as_str().unwrap().starts_with("M-00FB"));
    let mut new = json!({
        "project": project, "address": "1.1.7", "product": product, "name": "New"
    });
    // The project does not know it, and a refused device leaves no data behind.
    assert!(client.call("add_device", new.clone()).is_err());
    new["product_file"] = json!(path);
    new["location"] = json!("nowhere");
    assert!(client.call("add_device", new.clone()).is_err());
    let known = |client: &mut Client| {
        let listed = client.call("list_products", json!({ "project": project }));
        listed.unwrap()["products"].as_array().unwrap().len()
    };
    assert_eq!(known(&mut client), 1);
    let house = json!({ "project": project, "type": "Building", "name": "House" });
    new["location"] = client.call("add_location", house).unwrap()["added"].take();
    client.call("add_device", new).unwrap();
    assert_eq!(known(&mut client), 2);
    let device = json!({ "project": project, "address": "1.1.7" });
    let found = client.call("get_device", device).unwrap();
    assert_eq!(found["location"], "House");
    assert_eq!(found["parameters"][0]["value"], "10");

    let wrong = json!({ "project": project, "product_file": file("missing.knxprod") });
    let missing = client.call("list_products", wrong).unwrap_err();
    assert!(missing.contains("missing.knxprod"), "{missing}");
}

#[test]
fn deletes_a_device() {
    let simulator = button();
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let project = client.open("delete.knxproj");
    for (group, name) in [("1", "Lights"), ("1/2", "Upstairs"), ("1/2/3", "Hall")] {
        let group = json!({ "project": project, "group": group, "name": name });
        client.call("add_group_address", group).unwrap();
    }
    let link = json!({
        "project": project, "address": "1.1.5", "object": "0", "group_address": "1/2/3"
    });
    client.call("link_group_object", link).unwrap();
    let plan = json!({ "project": project, "address": "1.1.5", "interface": interface });
    let planned = client.call("plan_programming", plan).unwrap();

    let device = json!({ "project": project, "address": "1.1.5" });
    let refused = client.call("delete_device", device.clone()).unwrap_err();
    assert!(refused.contains("1/2/3 Hall"), "{refused}");
    client.call("get_device", device.clone()).unwrap();
    let mut agreed = device.clone();
    agreed["remove_links"] = json!(true);
    let deleted = client.call("delete_device", agreed).unwrap();
    assert_eq!(deleted["deleted"], "1.1.5 Button");
    assert_eq!(
        deleted["deleted_links"][0]["group_addresses"],
        json!(["1/2/3 Hall"])
    );
    let gone = client.call("get_device", device).unwrap_err();
    assert!(gone.contains("no device 1.1.5"), "{gone}");
    // An old plan must not write to the real device any more.
    let old = json!({ "plan": planned["plan"], "user_agreed": true });
    assert!(client.call("program_device", old).is_err());
    assert_eq!(lock(&simulator).device.restarts, 0);
    // The group address stays, and is free now.
    let group = json!({ "project": project, "group": "1/2/3" });
    client.call("delete_group_address", group).unwrap();
    let other = json!({ "project": project, "address": "1.1.6" });
    client.call("delete_device", other).unwrap();
}

#[test]
fn asks_an_interface_who_it_is() {
    let port = serve(&button()).port();
    let mut client = Client::start();
    let asked = json!({ "host": "127.0.0.1", "port": port });
    let found = client.call("find_interfaces", asked).unwrap();
    let [interface] = &found["interfaces"].as_array().unwrap()[..] else {
        panic!("one interface expected: {found}");
    };
    assert_eq!(interface["host"], "127.0.0.1");
    assert_eq!(interface["port"], port);
    assert_eq!(interface["needs_secure"], false);
    assert!(
        client
            .call("find_interfaces", json!({ "port": 0, "host": "127.0.0.1" }))
            .is_err()
    );
}

#[test]
fn records_the_telegrams_on_the_bus() {
    let simulator = button();
    let interface = json!({ "host": "127.0.0.1", "port": serve(&simulator).port() });
    let mut client = Client::start();
    let path = file("house.knxproj");
    std::fs::write(&path, house::project(false)).unwrap();
    let opened = client.call("open_project", json!({ "path": path }));
    let project = opened.unwrap()["project"].clone();
    let started = client.call(
        "start_recording",
        json!({ "interface": interface, "project": project }),
    );
    let started = started.unwrap();
    assert_eq!(started["state"], "recording");
    let recording = started["recording"].clone();

    // From a device in the kitchen, to 1/1/1, and from the living room to 1/1/11
    let send = |source, group, value: u8| {
        lock(&simulator).send_to_group(source, group, &[0, 0x80 | value]);
    };
    send(0x110A, 0x0901, 1);
    let read = |client: &mut Client, more: Value| {
        let mut arguments = json!({ "recording": recording });
        for (name, value) in more.as_object().unwrap() {
            arguments[name] = value.clone();
        }
        client.call("read_recording", arguments)
    };
    let first = read(&mut client, json!({ "wait_seconds": 20, "language": "de" })).unwrap();
    let telegram = &first["telegrams"][0];
    for (name, value) in [
        ("destination", "1/1/1"),
        ("destination_name", "Küche Deckenlicht"),
        ("source", "1.1.10"),
        ("source_name", "Aktor Küche"),
        ("type", "Write"),
        ("value", "Ein"),
        ("bytes", "01"),
    ] {
        assert_eq!(telegram[name], value);
    }
    send(0x1114, 0x090B, 0);
    let second = json!({ "after": first["next_after"], "wait_seconds": 20 });
    let second = read(&mut client, second).unwrap();
    assert_eq!(second["telegrams"][0]["value"], "Off");
    assert_eq!(second["next_after"], 2);

    let locations = client.call("list_locations", json!({ "project": project }));
    let floor = &locations.unwrap()["locations"][0]["locations"][0];
    let kitchen = &floor["locations"][0];
    assert_eq!(kitchen["name"], "Küche");
    for (filter, expected) in [
        (json!({}), json!([1, 2])),
        (json!({ "groups": ["1/1/11"] }), json!([2])),
        (json!({ "groups": ["1/1"], "value": "on" }), json!([1])),
        (json!({ "locations": [kitchen["id"]] }), json!([1])),
        (json!({ "locations": [floor["id"]] }), json!([1, 2])),
        (json!({ "source_name": "=Aktor Wohnzimmer" }), json!([2])),
        (json!({ "type": "Read" }), json!([])),
        (json!({ "count": 1 }), json!([1])),
    ] {
        let found = read(&mut client, filter.clone()).unwrap();
        let telegrams = found["telegrams"].as_array().unwrap().iter();
        let numbers: Value = telegrams.map(|t| t["number"].clone()).collect();
        assert_eq!(numbers, expected, "{filter}");
        assert_eq!(found["has_more"], filter.get("count").is_some());
    }
    assert!(read(&mut client, json!({ "groups": ["1/99"] })).is_err());
    assert!(read(&mut client, json!({ "locations": ["nowhere"] })).is_err());

    let mut control = |action: &str| {
        let arguments = json!({ "recording": recording, "action": action });
        client.call("control_recording", arguments)
    };
    assert_eq!(control("pause").unwrap()["state"], "paused");
    assert_eq!(control("resume").unwrap()["state"], "recording");
    assert_eq!(control("clear").unwrap()["recorded"], 0);
    assert_eq!(control("stop").unwrap()["state"], "stopped");
    assert!(control("resume").is_err());
    assert!(!lock(&simulator).has_tunnel());

    // A recording also works without a project, and ends with the server.
    let started = client.call("start_recording", json!({ "interface": interface }));
    let recording = started.unwrap()["recording"].clone();
    send(0x110A, 0x0901, 1);
    let arguments = json!({ "recording": recording, "wait_seconds": 20 });
    let found = client.call("read_recording", arguments).unwrap();
    assert_eq!(found["telegrams"][0]["destination"], "1/1/1");
    assert_eq!(found["telegrams"][0]["destination_name"], "");
    assert!(lock(&simulator).has_tunnel());
    client.input = None;
    client.server.wait().unwrap();
    assert!(!lock(&simulator).has_tunnel());
}
