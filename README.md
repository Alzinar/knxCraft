# knxCraft
A knx editor like ETS but running available for free, with MCP and running on the major operating systems.

## The app

The app opens an ETS project (`.knxproj`), also with a password. **New…** in the project menu
creates an empty project with a building and the line 1.1. On the left it shows the
devices by building or by topology, next to them the group addresses, and in the rest of the
window everything about the selected entry. It is in German and
English.

You can change the settings of devices, add, change and delete group addresses, and link them to
group objects: drag an object from the page of its device onto a group address. The page of the
group address removes links and sets the address that an object sends to. You can also change names, descriptions, comments and similar properties of
devices, buildings, rooms, lines and group addresses. If a change deletes links, the app asks first. All edits can be undone. ETS does not
import a project that was changed outside of ETS, so keep the original file.

To add a floor, a room or another location, right-click the place in the building view where it
belongs and choose **Add location…**. An empty part of the view adds a building.

To add a device, right-click a room or another part of a building and choose **Add device…**.
Take one of the products that the project has already, or load the product file (`.knxprod`) of
the manufacturer. The app copies the data of the chosen product into the project.

An icon marks every device that has other settings or links in the project than in its memory,
and everything above it in the trees. Right-click it and choose **Program…**, or **Program
all…** on a building, line or group. A dialog lists all steps and shows how far they are.
The app searches your network for KNX IP interfaces. It uses
the only one, or asks which one to take. You can also type an address. It then reads the devices
and shows what will change, and what else differs in them, for example after someone has
programmed them with another tool. It writes only after you agree, and shows each step and the
result. Many devices cannot be programmed yet, and the app says why.
[Supported devices](docs/supported-devices.md) lists the devices that work and those that
were tested. The [limits of the MCP server](docs/mcp-server.md#limits) apply here too.

**Program…** also puts a new device into operation. The dialog then has one more step: it waits
until you press the programming button of the device, gives it its address, and loads everything.
So far this was only tried with simulated devices, not with a real one.

If you program a device, save the project afterwards, so that it matches the device.

```
cargo run --release -p knx-app
```

To try it without a project of your own, create a made-up one with
`cargo run -p knx-app --example demo_project -- demo.knxproj`.

To try programming without a real device, run
`cargo run -p knx-app --example simulated_button -- button.knxproj`. Open that project, change a
setting of the button and program it through the interface `127.0.0.1`.

**View > Compare projects** opens a window that compares two projects. The project that is open
is the first one, and follows your edits. The window lists what differs, by devices and by groups.
You can save the list as an HTML report, and export the groups that are new or changed in one of
the projects for **Import group addresses** in ETS. Changed names of buildings, rooms, areas and lines
appear only in the location of the devices in them.

## Test builds

The [Release workflow](https://github.com/Alzinar/knxCraft/actions/workflows/release.yml)
builds the app, the command-line tools and the MCP server for macOS, Windows and Linux and puts them into a draft
release. Start it with **Run workflow**. Drafts are only
visible to people who can write to this repository. A release contains a `.dmg` for macOS and an
`.msi` for Windows that install the app. The release notes explain how.

Every release build raises the third number of the version, also for drafts: 0.1.1, 0.1.2 and so
on. The workflow marks each release with a tag such as `v0.1.1` and counts on from the highest
one, so keep these tags. To start a new series, push a tag such as `v0.2.0`. That builds
exactly this version. The app shows its version under **Help > About KnxCraft**, on macOS in the
**KnxCraft** menu. A version that you build yourself has the number from `Cargo.toml`.

## Contributing

Want to use a new KNX device with knxCraft, or build your own? See [CONTRIBUTING.md](CONTRIBUTING.md).

## Switching back to ETS

You can continue a project in ETS, with some manual work. See
[Switching back to ETS](docs/back-to-ets.md).

## Use with an AI assistant

`knx-mcp` is an MCP server for editing projects and programming devices. See
[The MCP server](docs/mcp-server.md).
