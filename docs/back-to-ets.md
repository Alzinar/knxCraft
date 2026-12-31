# Switching back to ETS

This guide shows how to continue a project in ETS after working on it in KnxCraft.

> **As of December 2026, checked with ETS 6.4.1.** KnxCraft is still in development.
> [Still open](#still-open) lists what is missing or has not been checked. Try the
> switch on a copy first.

The names of ETS menu items were checked in the German version of ETS. The English
names in this guide are translations and may differ slightly.

## What comes back and what does not

ETS does not import a project file that KnxCraft has edited, because its digital
signature is no longer valid. The way back therefore uses the original ETS project.

| Content | Way back |
|---|---|
| Group addresses with name, description, datapoint type, central function, filter and security setting | Import into ETS |
| Main and middle groups | Import into ETS |
| Changed device parameters and links | Enter by hand in ETS |
| Added or removed devices | Enter by hand in ETS |
| Comments on group addresses | Enter by hand in ETS |
| Names, descriptions and other texts of devices, buildings, rooms, areas and lines | Enter by hand in ETS |

## Before you switch to KnxCraft

1. Right-click the project in the ETS overview and choose **Export**.
2. Keep this `.knxproj` file unchanged. You need it for the way back.
3. Work on a copy of the file in KnxCraft.

If the project has a password, KnxCraft asks for it. It encrypts the project again with
the same password when saving. Exported files, such as the group addresses and
the settings page, are not encrypted.

## The way back

### 1. Export the group addresses from KnxCraft

**To export only what you have changed**, open your project in KnxCraft and choose
**View > Compare projects**. Choose the original file as project 2. Then choose **Export groups for
ETS > New and changed ones from project 1**. The window also shows the groups that you have
deleted: they are missing in project 1. An AI assistant can do the same with
`export_comparison` of the [MCP server](mcp-server.md#comparing-projects).

**To export all group addresses**, run this command in the source code folder. It
needs [Rust](https://www.rust-lang.org/tools/install).

```
cargo run --example export_groups -- my-project.knxproj group-addresses.xml
```

An existing file is not overwritten.

### 2. Get the original project ready in ETS

- **The project is still in ETS:** right-click it, choose **Duplicate** and continue
  with the copy.
- **The project is no longer in ETS:** choose **Import project** and open the
  `.knxproj` file you kept.

### 3. Import the group addresses into ETS

1. Open the project and select the **Group addresses** view on the left.
2. Right-click the top entry, **Group addresses**.
3. Choose **Import group addresses** and open `group-addresses.xml`.

ETS matches by address, not by name. It adds new addresses and overwrites the data of
existing ones. Links between devices and addresses stay, even if an address has a new name.

### 4. Tidy up the group addresses

The import deletes nothing, so check the following:

- **Addresses you deleted in KnxCraft** are still in ETS. Delete them there.
- **Addresses you changed in KnxCraft**, for example from 1/0/2 to 1/0/5, now exist
  twice. Link the devices to the new address, then delete the old one.
- **Reused addresses:** if you used an address for a different function in KnxCraft,
  devices of the old function may still be linked to it in ETS.
- **Central function switched off:** it stays on in ETS. Switch it off there.
- **Several datapoint types:** ETS keeps only the first one.

### 5. Enter the device settings

Enter every change to devices, parameters and links that you made in KnxCraft by hand
in ETS. Without this step, the ETS project still has the settings from before the
switch. This also applies to devices that you have already programmed with KnxCraft: they
keep their new settings only until you program them from ETS, which then writes the old
values back.

If you made changes through the [MCP server](mcp-server.md), save them with `save_project`
first. Unsaved changes are not on the page below, even if they are already in the device.

This command writes a searchable HTML page with all current settings. It marks what
differs from the original ETS project:

```
cargo run --release -p knx-report -- my-project.knxproj --reference original.knxproj --language en
```

1. Open the page in a browser and choose **Show: Changes only**.
2. Go through the devices from the list at the top. The pages and parameters are in the
   same order as in ETS, and the previous value is next to the new one.
3. Work from top to bottom, because some values make further parameters visible.

The page shows changed names and descriptions of devices. It does not show changed comments and
installation notes, or changed texts of buildings, rooms, areas and lines, so write those down.

The page also lists new, replaced and removed devices, and changed links and flags of
the group objects. It is saved next to the project as `my-project.knxproj.html`, or where
`--output` says. An existing file with the same name is replaced.

> **Caution:** the page can contain passwords and PINs that are set in devices.

### 6. Check first, then program

1. Check a few devices: are their parameters and links correct?
2. Program a single device that is not critical and test it.
3. Then program the other devices.

> **Caution:** programming from ETS overwrites the settings in the device. A change you
> missed in step 5 is then lost in the device as well, even if you programmed it with
> KnxCraft.

## Still open

- The import of a file that contains only the changed groups was not tried in ETS yet. It has the same
  format as the complete one.
- The import was checked with three-level group addresses only.
- Importing the unchanged original file again was not checked separately.
- The page for step 5 was compared with projects saved by ETS 4, ETS 5.7 and ETS 6.4.1. It
  showed the same group objects as ETS on all 54 devices. 88 parameters on ten pages
  were compared with the ETS screen, and all of them match.
- Values that a product calculates with a script are shown as ETS last saved them.
- Times in packed units are shown as stored, followed by "(ETS)".
- KnxCraft can program changed parameters and links, but only on some devices, and links
  have only been tried on one type of push button. See the [limits of the MCP server](mcp-server.md#limits).
