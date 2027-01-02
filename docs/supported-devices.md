# Supported devices

These are the devices that KnxCraft can program, by manufacturer. The goal is to support all
devices for the bus cable (twisted pair, TP). Other devices can still be edited in a project: the
limits here are only about programming.

- **Version** is the version of the application program, as ETS shows it.
- **Supported** means in theory: the code accepts the device. A device that is not listed may work
  too. KnxCraft checks before it writes, and says why it refuses a device.
- **Tested** is "yes" if KnxCraft has programmed a real device and its memory was correct
  afterwards. "Simulator" means that only the telegrams were compared with those of ETS 6.4.1.

## ABB

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| LK/S4.2 line/area coupler | 3.1 | partly | simulator | Not as a repeater, and not if group addresses were added to its filter table by hand |

## GIRA Giersiepen

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 2074 00 Wetterstation Plus | 2.7 | yes | simulator | |

## Hager Electro

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| TYF130 line coupler | 0.1 | partly | simulator | Not as a repeater, and not if group addresses were added to its filter table by hand. The filter table could not be compared: ETS did not load it into the simulator |

## Hugo Müller

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| AS 36.03 knx | 1.0 | yes | no | |

## MDT technologies

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| AKD-0224V.02 LED controller, 2 channels | 2.6 | yes | yes | |
| AKD-0224V.02 LED controller, 2 channels | 2.8 | yes | yes | |
| AKD-0424R.02 LED controller, 4 channels/RGBW, rail mounted | 2.5 | yes | yes | |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.5 | yes | yes | |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.6 | yes | yes | |
| AKD-0424V.02 LED controller, 4 channels/RGBW | 2.8 | yes | yes | |
| AKH-0600.03 heating actuator, 6 channels | 3.3 | yes | no | |
| AKH-0800.03 heating actuator, 8 channels | 3.3 | yes | no | |
| AKH-0800.03 heating actuator, 8 channels | 3.4 | yes | simulator | |
| AMS-1216.03 switch actuator with current measurement, 12 channels | 3.0 | yes | no | |
| BE-02001.02 push button interface, 2 channels | 3.2 | yes | no | |
| BE-GT2Tx.02 glass push button II Smart | 3.1 | yes | simulator | |
| BE-TAL55T4.01 push button Light 55, 4 buttons | 1.4 | yes | yes | |
| BE-TAL55T4.01 push button Light 55, 4 buttons | 1.5 | yes | simulator | |
| BE-TAL63T4.01 push button Light 63, 4 buttons | 1.4 | yes | no | |
| JAL-01UP.02 shutter actuator, 1 channel | 3.8 | yes | yes | |
| SCN-BWM55T.G2 motion detector | 4.4 | yes | simulator | |
| SCN-G360D3.03 glass presence detector | 4.4 | yes | no | |
| SCN-G360K3.03 glass presence detector | 4.4 | yes | no | |
| SCN-IP000.03 IP interface | 2.1 | partly | simulator | Only settings, and only through another interface. ETS is needed for a new device, for its IP address, name and tunnels, and with KNX Secure |
| SCN-IP000.03 IP interface, e-mail part | 2.0 | yes | simulator | |
| SCN-P360K3.03 presence detector | 4.4 | yes | simulator | |
| SCN-P360K4.03 presence detector | 4.4 | yes | no | |
| STC-0960.01 power supply with diagnosis, 960 mA | 1.1 | yes | no | |

## Merten

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 680204 coupler REG-K | 0.1 | partly | simulator | Not as a repeater, and not if group addresses were added to its filter table by hand. The filter table could not be compared: ETS did not load it into the simulator |

## Siemens

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 5WG1 140-1AB13 line/backbone coupler N 140/13 | 3.2 | partly | simulator | Not as a repeater, and not if group addresses were added to its filter table by hand |
| 5WG1 254-3EY02 dual sensor AP 254/02 | 1.2 | yes | simulator | |
| 5WG1 257-3AB22 weather station GPS AP 257/22 | 0.1 | yes | simulator | |
| 5WG1 262-1EB11 binary input N 262E/11 | 0.3 | yes | simulator | |
| 5WG1 524-1AB01 shutter switch DC N 524 | 0.2 | yes | simulator | |
| 5WG1 562-7AB02 valve actuator AP 562/02 | 0.1 | yes | simulator | |

## STEINEL professional

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 4007841056339 True Presence | 1.0 | yes | simulator | |

## Theben

| Device | Version | Supported | Tested | Comment |
|---|---|---|---|---|
| 9070398 line/area coupler | 1.0 | partly | simulator | Not as a repeater, and not if group addresses were added to its filter table by hand |

## Keeping this file up to date

A pull request that changes what can be programmed changes this file too. Only enter what was
really done. Do not write down addresses, names or serial numbers of a real installation.
