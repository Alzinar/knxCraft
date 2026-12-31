# Supported devices

This file says which devices KnxCraft can program, and which of them were really tested.
The goal is to support all devices for the bus cable (twisted pair, TP). Projects with other
devices can still be opened and edited: the limits here are only about programming.

## System types

Each product has a system type, which decides how a device is programmed. In the product
data, it is the `MaskVersion` of the application program. These are the system types for the
bus cable in the master data of ETS 6.4.1:

| System type | Name | Programming |
|---|---|---|
| 0x0010, 0x0011, 0x0012, 0x0013 | System 1 (BCU 1) | no |
| 0x0020, 0x0021, 0x0025 | System 2 (BCU 2) | no |
| 0x0300 | System 300 | no |
| 0x0700, 0x0701 | System 7 | no |
| 0x0705 | System 7 | **yes**, with the limits below |
| 0x07B0 | System B | no |
| 0x0900, 0x0910, 0x0911, 0x0912, 0x091A | Couplers | no |

KnxCraft refuses other system types before it writes anything.

For 0x0705, these are refused too:

- **Links and the full download** if a group object reads its value after a start, or if the
  product has a load step that KnxCraft does not know.
- **Everything** if the product does not have a load procedure of its own.

The other limits are in [the description of the MCP server](mcp-server.md#limits).

## Products

The columns say different things, so one does not follow from another:

- **Accepted:** the code does not refuse the product with the settings that were tried. Other
  settings can lead to a refusal. This alone is not a test.
- **Compared with ETS:** KnxCraft sends the same telegrams to the simulator as ETS 6.4.1 in a
  recording.
- **Real device:** KnxCraft has programmed a real device, and its memory was as expected
  afterwards.

An empty cell means that nobody has tried it.

### System type 0x0705

| Product | Accepted | Compared with ETS | Real device |
|---|---|---|---|
| MDT BE-TAL55T4.01 | everything | settings, links, full download | settings, links |
| MDT BE-GT2Tx.02 | everything | links, full download | |
| MDT AKD-0224V.02 | everything | | links |
| MDT AKD-0424V.02 | everything | | links |
| MDT AKD-0424R.02 | everything | | links |
| MDT JAL-01UP.02 | everything | | links [^pei] |
| MDT AMS-1216.03 | everything | | |
| MDT BE-02001.02 | everything | | |
| MDT BE-TAL63T4.01 | everything | | |
| MDT STC-0960.01 | everything | | |
| MDT SCN-BWM55T.G2 | settings | | |
| MDT SCN-G360D3.03 | settings | | |
| MDT SCN-G360K3.03 | settings | | |
| MDT SCN-P360K3.03 | settings | | |
| MDT SCN-P360K4.03 | settings | | |
| STEINEL True Presence | settings | | |

[^pei]: Programmed with a version before 0.1.5, which wrote 0 instead of 1 as the type of the
    physical external interface. The version since then has not been tried with this product.

For the MDT products with "settings", a group object reads its value after a start. The
STEINEL True Presence has the unknown load step `LdCtrlTaskCtrl1`.

### Refused because of the system type

| Product | System type |
|---|---|
| MDT AKH-0600.03 | 0x07B0 |
| MDT AKH-0800.03 | 0x07B0 |
| MDT SCN-IP000.03, e-mail part | 0x07B0 |
| MDT SCN-IP000.03, interface | 0x0012 |
| AS 36.03 knx | 0x07B0 |
| Wetterstation Plus (2074 00) | 0x07B0 |

## Keeping this file up to date

A pull request that changes what can be programmed changes this file too. Only enter what
was really done, and leave a cell empty if you are not sure. Do not write down addresses,
names or serial numbers of a real installation.
