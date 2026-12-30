# knxCraft
A knx editor like ETS but running available for free, with MCP and running on the major operating systems.

## The app

The app opens an ETS project (`.knxproj`), also with a password. On the left it shows the
devices by building or by topology, next to them the group addresses with the devices that use
them, and in the rest of the window everything about the selected entry. It is in German and
English.

You can change the settings of devices, add, change and delete group addresses, and link them to
group objects. If a change deletes links, the app asks first. All edits can be undone. ETS does not
import a project that was changed outside of ETS, so keep the original file. The app cannot
program devices yet.

```
cargo run --release -p knx-app
```

To try it without a project of your own, create a made-up one with
`cargo run -p knx-app --example demo_project -- demo.knxproj`.

## Test builds

The [Release workflow](https://github.com/Alzinar/knxCraft/actions/workflows/release.yml)
builds the app and the command-line tools for macOS, Windows and Linux and puts them into a draft
release. Start it with **Run workflow**, or push a tag such as `v0.1.0`. Drafts are only
visible to people who can write to this repository. A release contains a `.dmg` for macOS and an
`.msi` for Windows that install the app. The release notes explain how.

## Contributing

Want to use a new KNX device with knxCraft, or build your own? See [CONTRIBUTING.md](CONTRIBUTING.md).

## Switching back to ETS

You can continue a project in ETS, with some manual work. See
[Switching back to ETS](docs/back-to-ets.md).

## Use with an AI assistant

`knx-mcp` is an MCP server for editing projects and programming devices. See
[The MCP server](docs/mcp-server.md).
