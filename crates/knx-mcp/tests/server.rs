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
use knx_sim::{Passwords, lock};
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
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 7);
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
