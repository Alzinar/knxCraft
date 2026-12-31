//! An MCP server on standard input and output, for one client.
//!
//! Standard output only carries messages of the protocol.

mod commission;
mod comparison;
mod devices;
mod groups;
mod locations;
mod protocol;
mod recording;
mod secret;
mod tools;

use std::io::{BufRead, Write};
use std::process::ExitCode;

const USAGE: &str = "\
knx-mcp is an MCP server for editing KNX projects and programming devices.
Add it to an AI assistant as a server with the transport \"stdio\". It takes no
arguments.

knx-mcp ist ein MCP-Server zum Bearbeiten von KNX-Projekten und zum
Programmieren von Geräten. Er wird in einem KI-Assistenten als Server mit dem
Transport \"stdio\" eingetragen und hat keine Argumente.";

fn main() -> ExitCode {
    if std::env::args().len() > 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut server = tools::Server::default();
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else {
            return ExitCode::FAILURE;
        };
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Some(answer) = protocol::handle(&mut server, &line)
            && writeln!(output, "{answer}")
                .and_then(|()| output.flush())
                .is_err()
        {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
