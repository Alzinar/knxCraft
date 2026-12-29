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

## Before you switch to KnxCraft

1. Right-click the project in the ETS overview and choose **Export**.
2. Keep this `.knxproj` file unchanged. You need it for the way back.
3. Work on a copy of the file in KnxCraft.

If the project has a password, KnxCraft asks for it. It encrypts the project again with
the same password when saving. The files exported for ETS, such as the group addresses,
are not encrypted.

## The way back

### 1. Export the group addresses from KnxCraft

KnxCraft has no user interface yet. Run this command in the source code folder. It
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
existing ones.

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
switch.

A searchable HTML page for this is in progress. It shows all current parameters and
marks the differences from a reference project, in this case the original ETS project.

### 6. Check first, then program

1. Check a few devices: are their parameters and links correct?
2. Program a single device that is not critical and test it.
3. Then program the other devices.

> **Caution:** programming from ETS overwrites the settings in the device. A change you
> missed in step 5 is then lost in the device as well.

## Still open

- It has not been checked whether links to devices survive the import of group
  addresses. ETS keeps the internal IDs of the addresses, but the test project had no
  devices.
- The import was checked with three-level group addresses only.
- Importing the unchanged original file again was not checked separately.
- The HTML page for step 5 does not exist yet.
- KnxCraft cannot change or program devices yet. Until then, step 5 does not apply.
