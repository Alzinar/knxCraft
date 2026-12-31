# Supported devices

These are the devices that KnxCraft can program, by manufacturer. The goal is to support all
devices for the bus cable (twisted pair, TP). Other devices can still be edited in a project: the
limits here are only about programming.

- **Version** is the version of the application program, as ETS shows it.
- **Supported** means in theory: the code accepts the device. A device that is not listed may work
  too. KnxCraft checks before it writes, and says why it refuses a device.
- **Tested** is "yes" if KnxCraft has programmed a real device and its memory was correct
  afterwards. "Simulator" means that only the telegrams were compared with those of ETS 6.4.1.

## GIRA Giersiepen

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 2074 00 Wetterstation Plus | 2.7 | no | no | System type 0x07B0 (System B) |

## Hugo Müller

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| AS 36.03 knx | 1.0 | no | no | System type 0x07B0 (System B) |

## MDT technologies

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| AKD-0224V.02 LED controller, 2 channels | 2.6 | yes | yes | Tested: changed links |
| AKD-0224V.02 LED controller, 2 channels | 2.8 | yes | yes | Tested: changed links |
| AKD-0424R.02 LED controller, 4 channels/RGBW, rail mounted | 2.5 | yes | yes | Tested: changed links |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.5 | yes | yes | Tested: changed links |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.6 | yes | yes | Tested: changed links |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.8 | yes | yes | Tested: changed links |
| AKH-0600.03 heating actuator, 6 channels | 3.3 | no | no | System type 0x07B0 (System B) |
| AKH-0800.03 heating actuator, 8 channels | 3.3 | no | no | System type 0x07B0 (System B) |
| AMS-1216.03 switch actuator with current measurement, 12 channels | 3.0 | yes | no | |
| BE-02001.02 push button interface, 2 channels | 3.2 | yes | no | |
| BE-GT2Tx.02 glass push button II Smart | 3.1 | yes | simulator | Compared: full download, changed links |
| BE-TAL55T4.01 push button Light 55, 4 buttons | 1.4 | yes | yes | Tested: changed settings and links |
| BE-TAL55T4.01 push button Light 55, 4 buttons | 1.5 | yes | simulator | Compared: full download, changed settings and links |
| BE-TAL63T4.01 push button Light 63, 4 buttons | 1.4 | yes | no | Same application program as BE-TAL55T4.01 |
| JAL-01UP.02 shutter actuator, 1 channel | 3.8 | yes | yes | Tested: changed links, before 0.1.5. That version wrote a wrong interface type (PEI), which is fixed but was not tested again |
| SCN-BWM55T.G2 motion detector | 4.4 | partly | no | Only settings [^init] |
| SCN-G360D3.03 glass presence detector | 4.4 | partly | no | Only settings [^init] |
| SCN-G360K3.03 glass presence detector | 4.4 | partly | no | Only settings [^init] |
| SCN-IP000.03 IP interface | 2.1 | no | no | System type 0x0012 |
| SCN-IP000.03 IP interface, e-mail part | 2.0 | no | no | System type 0x07B0 (System B) |
| SCN-P360K3.03 presence detector | 4.4 | partly | no | Only settings [^init] |
| SCN-P360K4.03 presence detector | 4.4 | partly | no | Only settings [^init] |
| STC-0960.01 power supply with diagnosis, 960 mA | 1.1 | yes | no | |

[^init]: Links, a full download, and settings that show or hide group objects are refused, because
    a group object reads its value after a start.

## STEINEL professional

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 4007841056339 True Presence | 1.0 | partly | no | Only settings that show or hide no group objects. It has an unknown load step (`LdCtrlTaskCtrl1`) |

## Keeping this file up to date

A pull request that changes what can be programmed changes this file too. Only enter what was
really done. Do not write down addresses, names or serial numbers of a real installation.
