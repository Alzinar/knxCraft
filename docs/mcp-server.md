# The MCP server

`knx-mcp` lets an AI assistant edit a KNX project and write changed settings and links
to a device. Add it to the assistant as an MCP server with the transport `stdio`. It
takes no arguments. For Claude Code:

```sh
claude mcp add knxcraft -- /path/to/knx-mcp
```

The installers contain it, and update it together with the app:

| System | Path |
|---|---|
| macOS | `/Applications/KnxCraft.app/Contents/MacOS/knx-mcp` |
| Windows | `C:\Program Files\KnxCraft\knx-mcp.exe` |
| Linux | in the folder of the unpacked `linux-x64.tar.gz` |

To build it yourself, run `cargo build --release -p knx-mcp`.

It supports the protocol version 2026-07-28 and the older ones with `initialize`.

## Tools

| Tool | What it does | Changes |
|---|---|---|
| `open_project` | Opens a `.knxproj` file and returns a handle | nothing |
| `list_devices` | Lists the devices | nothing |
| `get_device` | Shows settings, allowed values and group objects | nothing |
| `set_parameter` | Changes a setting and those that the product calculates from it, and lists what else appears, disappears or changes | the project in memory |
| `list_products` | Lists the products of the project or of a product file (`.knxprod`) | nothing |
| `add_device` | Adds a device with default settings, also from a product file, and puts it into a room | the project in memory |
| `edit_device` | Changes name or description, or moves the device to another room | the project in memory |
| `delete_device` | Deletes a device with its settings and links. The real device stays as it is | the project in memory |
| `list_locations` | Lists buildings, floors, rooms and so on with their devices | nothing |
| `add_location` | Adds a building, floor, room or other location | the project in memory |
| `edit_location` | Changes name, number or description of a location | the project in memory |
| `list_group_addresses` | Lists groups and group addresses with the linked group objects | nothing |
| `add_group_address` | Adds a group address, or a main or middle group | the project in memory |
| `edit_group_address` | Changes name, description, address or datapoint type | the project in memory |
| `delete_group_address` | Deletes a group address without links, or an empty group | the project in memory |
| `link_group_object` | Links a group object to a group address, or makes it the sending one | the project in memory |
| `unlink_group_object` | Removes a link | the project in memory |
| `compare_projects` | Lists what differs between two projects, or what was edited since a project was opened | nothing |
| `export_comparison` | Writes the comparison as an HTML report, or the new and changed groups for ETS | a new file |
| `save_project` | Saves the project as a new file | a new file |
| `plan_programming` | Reads the device and shows which bytes would change | nothing |
| `program_device` | Carries out a plan and reads the memory again | **the real device** |
| `plan_commissioning` | Checks that a new device in programming mode can get its address | nothing |
| `commission_device` | Gives a new device its address and loads everything into it | **the real device** |
| `find_interfaces` | Searches the local network for KNX IP interfaces | nothing |
| `start_recording` | Begins to record the telegrams on the bus, in the background | nothing |
| `read_recording` | Shows recorded telegrams, filtered by any column, by groups and by locations | nothing |
| `control_recording` | Pauses, resumes, stops or clears a recording | the recording |

There is no undo for edits. To get back, open the file again. `delete_device` refuses a
device with links until the user has agreed to lose them. Devices without an address may look
the same, so all tools also take the ID of a device from `list_devices`.

`program_device` needs a plan, and the consent of the user to it. It writes nothing
if the memory of the device has changed since the plan was made. There is no plan if
the device does not have the visible settings of the project file.

Settings that ETS does not show may differ, because some devices seem to change them on
their own. `plan_programming` lists them in `hidden_settings_kept`, and `program_device`
writes them as the device has them. ETS would write the value of the project. A setting that
is or was visible is written as usual, and so is one that the product calculates anew.
The app does the same, with two exceptions, because hidden settings may depend on others:

- If visible settings differ too, only hidden settings that are not in use are kept.
- If the project was changed before it was opened, nothing is kept.

To undo a change, set the old values and program again, or program the device from ETS.

## Comparing projects

`compare_projects` compares like **View > Compare projects** in the app. Open both files with
`open_project` first. With one project only, it compares the project with the file as it was
opened, which shows all edits, for example before you save. Long results come in parts.

`export_comparison` writes what the app exports. The report can contain passwords and PINs that
are set in devices. The groups are for **Import group addresses** in ETS; see
[Switching back to ETS](back-to-ets.md#the-way-back).

## Recording the bus

A recording only listens. It works without a project, but only the project gives names,
and datapoint types for the values. `read_recording` can wait for the next telegram, so
the assistant can ask the user to press a button and see what happens.

- A recording needs a free tunnel of the interface until it is stopped.
- It sees telegrams to group addresses and to all devices. Telegrams from one device to
  another, for example while ETS programs a device, stay hidden, because an interface does
  not pass them on to a tunnel.
- The values of telegrams with KNX Data Secure are encrypted and shown as bytes.
- It keeps the latest 100,000 telegrams, in memory only.
- If the connection is lost, it is tried again. The answers say how often that happened,
  because telegrams may be missing.

The app shows the same in **View > Diagnostics view**. To try it without a real bus, run
`cargo run -p knx-app --example simulated_bus -- <new.knxproj>`.

## Passwords

The server never takes a password as an argument, because the assistant would see it.
For a protected project on Windows, the user writes the password to a file that only
their own account can decrypt, in PowerShell:

```powershell
Read-Host -AsSecureString | ConvertFrom-SecureString | Set-Content project.key
```

The path of this file goes into `password_file`.

On a Mac, the password goes into the keychain. The user runs this in Terminal, with any
name instead of `home`, and types the password when asked:

```sh
security add-generic-password -U -s knxcraft -T "" -a home -w
```

The name goes into `keychain_entry`. When the project is opened, macOS asks whether
`knx-mcp` may read the entry, and wants the password of the Mac for it. **Allow** is for
one time. **Always Allow** lasts until `knx-mcp` is replaced by a new version. Because of
`-T ""`, macOS also asks if any other program wants to read the entry.

Protected projects cannot be opened on Linux yet.

For an interface with KNX IP Secure, `secure_device` is its individual address in the
project. The keys come from the project. The interface has to prove its identity with
the key in the project. If the project has none or it does not fit, there is no
connection, unless the user agrees to `skip_identity_check`.

## Limits

- Only devices of the system types 0x0010 to 0x0013 (bus coupling unit 1), 0x0020, 0x0021,
  0x0025, 0x0701, 0x0705, 0x07B0 (System B) and 0x0910 to 0x0912 (couplers), and the settings
  of interfaces of the type 0x0012, with the load steps that KnxCraft knows. For 0x0020, 0x0021, 0x0025, 0x0701 and
  0x0705, the product has to have its own load procedure. The order of the telegrams was
  compared with a recording of ETS 6.4.1 for one push button: it is the same.
- Changed links, and settings that show or hide group objects, are programmed too. In six
  recordings of ETS 6.4.1 with one push button, KnxCraft sends the same telegrams.
  [Supported devices](supported-devices.md) lists the products that were programmed this way
  for real. An interrupted download of links to a real device has not been tried. For one product with modules
  (MDT BE-GT2Tx.02), the telegrams of a full download and of two changes of links are the same
  as in a recording too. It is refused if the numbers of the group objects in modules are not
  fixed, for objects with system priority, if the project changes whether an object reads its
  value after a start, and if a hidden object still has links.
- A device of the type 0x07B0 decides itself where its content is stored. So an address such
  as `4:0x03A3` means the byte 0x03A3 of its object 4, the application. In eight recordings
  of ETS 6.4.1 with a weather station and a heating actuator, for a new device, settings and
  links, both have the same effect. ETS repeats some settings that stay as they are. No real
  device of this type was programmed yet. Loading a new one can take many minutes.
- For a bus coupling unit 1, the types 0x0010 to 0x0013, ETS uses its own load procedure, and
  KnxCraft only programs products with that. With the Siemens AP 562/02 of the type 0x0012, both
  send the same telegrams for a new device, settings and links. The other three types have the
  same procedure in the master data, but were not recorded. No real one was programmed yet.
- For the types 0x0701 (Siemens AP 257/22), 0x0021 (Siemens N 524 and AP 254/02) and 0x0025
  (Siemens N 262E/11), a new device, settings and links were compared with recordings of
  ETS 6.4.1: both send the same telegrams. The other side was a simulated device, and no real
  one was programmed yet. The type 0x0020 has the same procedure in the master data as 0x0021, but was not recorded.
- For a coupler of the type 0x0912 (Siemens N 140/13, ABB LK/S4.2), the telegrams of a new
  device, a changed setting and a changed link are the same as in six recordings of ETS 6.4.1. A
  coupler is only programmed as a line or backbone coupler, so with the address x.y.0. A repeater
  is refused, and so are group addresses that were added to the filter table by hand.
  `plan_programming` shows the group addresses that the coupler lets through from now on, or no
  longer.
  - The filter table holds the addresses that are used on both sides of the coupler, and those
    that the project always lets through. ETS does the same: an address that is used on one
    side only is not in its table.
  - A link of any device can change the filter table. Then only the table is written.
  - Older couplers (0x0910, 0x0911 and some of 0x0912) have two bus coupling units, and both get
    the settings. An address such as `2:0x011C` means the second one. They restart before the
    filter table is written. They do not say whether they were loaded before, so
    `commission_device` cannot refuse a coupler that is in use already.
  - For a Theben coupler (0x0911), three recordings of ETS have the same telegrams and the same
    result, except for one part: ETS loads a program of its own into the coupler to clear the filter
    table. KnxCraft writes zeros instead and reads them back. For Merten and Hager couplers
    (0x0912), the settings are the same. ETS refused to load the filter table into the simulated
    coupler, so that part could not be compared. The type 0x0910 was not recorded.
  - No real coupler was programmed yet.
- For an interface of the type 0x0012 (MDT SCN-IP000.03), only its settings are programmed.
  Its IP address, name and tunnel addresses stay as they are, and a new one needs ETS. In a
  recording of ETS 6.4.1, both send the same telegrams when a setting changes. The device
  restarts afterwards and closes all its tunnels. KnxCraft refuses to program the interface
  that it uses itself, because an interrupted download could cut off the access to the bus.
  Interfaces with KNX Secure in use were not tried.
- A project with new products from a product file was not compared with ETS yet. Pictures and
  signatures in the product file are not copied.
- `find_interfaces` only reaches the network of the computer that runs the server. If a
  firewall blocks the answers, give it the address of the interface.
- Settings that are hidden are not written if the product says so, or if it was made for a
  version before ETS 5. The second rule comes from recordings that others have published, not
  from our own. Products with another rule are refused.
- A device whose application ETS has not loaded yet according to the project is loaded with
  `plan_commissioning` and `commission_device`. The device has to be empty: one with another
  address or another application is refused. Only one device may be in programming mode:
  look at the programming LEDs, because two new devices may look like one on the bus. A
  device of another product is noticed after it has got the address, and keeps it. In
  recordings of ETS 6.4.1 with one push button, the telegrams that change the device are the
  same, for the address and for the full download. This has only been tried with the
  simulator.
- No devices with KNX Data Secure or with a BCU key.
- If a product calculates settings from others, `set_parameter` does the same. This follows
  the product data and was compared with ETS for one change of one push button only. The
  change is refused if a script fails, or if the result would have to be rounded or is out of range.
- A group object that a setting hides loses its links, as in ETS. `set_parameter` refuses
  this until the user has agreed to it.

## Recording what ETS sends

`knx-sim` simulates an interface with one device and writes all telegrams to a file:

```sh
cargo run -p knx-sim -- 1.1.2 0705 telegrams.log 0/78=000000000A01
```

With `new` instead of the address, the device is empty and in programming mode, so that
it can get an individual address.

ETS also reads the manufacturer, so a product may need `0/12=` with its manufacturer code. With
`07B0` instead of `0705`, the device is of the type System B. With `4/13=` and
the identification of the application, ETS takes it as loaded and leaves out the application.
With `0/56=00FE`, the telegrams may be longer, which is faster for devices with much memory.

In ETS, add a connection of the type KNXnet/IP Tunnelling (UDP) to 127.0.0.1, port 3671,
and choose it before you program. Use a project made for tests. The recording contains
data of the product, so do not commit it.

To compare a recording with KnxCraft, export the project after each download, and give the
lines of the recording that belong to it. The first download has to be a full one. For `07B0`,
give the same `4/13=` as in the recording, if there was one:

```sh
cargo run -p knx-load --example compare_recording -- telegrams.log 1.1.2 \
  step1.knxproj@1-1027 step2.knxproj@1028-1496 0/78=000000000A01
```
