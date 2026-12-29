//! Talks to the server like an AI assistant does, with a made-up push button on
//! the simulated bus.

#[path = "../../knx-load/tests/common/mod.rs"]
mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;

use common::{DEVICE, LOADED_MEMORY, START, archive_with_code, button, project_archive, serve};
use knx_sim::{Passwords, SimulatedDevice, lock};
use serde_json::{Value, json};

struct Client {
    server: Child,
    input: ChildStdin,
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
            input: server.stdin.take().unwrap(),
            output: BufReader::new(server.stdout.take().unwrap()),
            server,
            id: 0,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request =
            json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        writeln!(self.input, "{request}").unwrap();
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
        client.input,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    let tools = client.request("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 17);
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
            edit(json!({ "new_address": "1/2/7", "datapoint_type": "1.003" })),
        )
        .unwrap();
    let list = json!({ "project": project, "search": "1/2/7" });
    let listed = client.call("list_group_addresses", list).unwrap();
    assert_eq!(
        listed["groups"],
        json!([
            { "group": "1", "name": "Lights", "group_addresses": [] },
            { "group": "1/2", "name": "Upstairs", "group_addresses": [{
                "address": "1/2/7", "name": "Lock", "datapoint_type": "DPST-1-3",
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
