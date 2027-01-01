![CUK-CUK MODBUS](assets/logo/banner.png)

# CUK-CUK MODBUS

A Modbus RTU and ASCII master for Windows: read, set up and test sensors and other devices on an RS-485 line.

The program and its built-in manual are in **English, Latvian and German**. More languages can be added with a text file.

![Three real sensors on one line](docs/three-sensors.png)

*Three real sensors on one RS-485 line: two THM-V6 and one M701.*

![Seven values of an M701 air quality sensor](docs/read-write.png)

*The tab "Read / write" with a real M701 air quality sensor.*

![R4DCB08 module with eight DS18B20 sensors](docs/r4dcb08.jpg)

*A real R4DCB08 module with eight DS18B20 temperature sensors: [wiring and registers (PDF)](docs/R4DCB08.pdf).*

![PTA8E16 module with two test resistors](docs/pta8e16.jpg)

*A real PTA8E16 module for 16 PT100 sensors, here with two test resistors: [wiring and registers (PDF)](docs/PTA8E16.pdf).*

![N4DAC02 and N4IOA01 output modules](docs/n4-modules.jpg)

*Two output modules: N4DAC02 gives 0–5 V and 0–10 V ([PDF](docs/N4DAC02.pdf)), N4IOA01 gives 4–20 mA ([PDF](docs/N4IOA01.pdf)).*

## What it does

- **Sensors:** reads several devices on one line, with live values, charts and history.
- **Outputs:** sets the voltage or current of an output module from its card, within the limits of the profile.
- **ID search:** calls IDs 1 to 247 and shows what answers.
- **Read and write:** registers and coils (functions 1 to 6, 15 and 16), 16 and 32 bit values, byte and word order.
- **Builder:** assembles a command, explains every byte and sends saved commands in order.
- **Profiles:** a device description in one JSON file that you can share.
- **Scripts:** read, compare, send and wait, step by step.
- **Look:** dark, light or your own colours.
- **Simulator:** try the program without a device.

## Install

1. Download `CUK-CUK-MODBUS-...-setup.exe` from [Releases](../../releases).
2. Run it. An administrator password is not needed.
3. The installer is not signed, so Windows may show "Windows protected your PC". Press **More info**, then **Run anyway**.

You need 64-bit Windows 10 or 11 and a USB-RS485 adapter with its driver.

## Quick start

1. Connect the adapter: A to A, B to B.
2. Choose the COM port at the top and press **Connect**. To try without a device, choose **Simulator (no device)**.
3. In the tab **Sensors** press **Add sensor**, check the **Device ID** and press **Start**.

The full manual is in the tab **About**.

## Device profiles

| Profile | Device | Tested on a real device |
|---|---|---|
| `THM-V6.json` | Temperature and humidity sensor | Yes |
| `M701.json` | Air quality sensor | Yes, except temperatures below zero |
| `FLM.json` | Heat pump | **Not yet** |
| `DTSU666.json` | CHINT DTSU666 three-phase energy meter | **Not yet** |
| `R4DCB08.json` | Module for 8 DS18B20 temperature sensors ([description, PDF](docs/R4DCB08.pdf)) | Yes, except temperatures below zero |
| `PTA8E16.json` | eletechsup PTA8E16 module for 16 PT100 temperature sensors ([description, PDF](docs/PTA8E16.pdf)) | **Not yet with a PT100**, only with 100 Ω resistors on two channels. For version A, −40 to +220 °C |
| `PTA8E16-B.json` | The same module, version B, −40 to +500 °C | **Not yet** |
| `N4DAC02.json` | eletechsup N4DAC02 module with 0–5 V and 0–10 V outputs ([description, PDF](docs/N4DAC02.pdf)) | Yes; the voltage was not measured with a meter |
| `N4IOA01.json` | eletechsup N4IOA01 module with a 4–20 mA output ([description, PDF](docs/N4IOA01.pdf)) | Yes; the current was not measured with a meter |

THM-V6 is built in. For the others press **Import...** in the tab **Profiles** and choose the file. The files are in the [profiles](profiles) folder here and next to the installed program. Setting outputs from the card needs version 0.1.2 or newer.

Writing coils (functions 5 and 15), scripts and Modbus ASCII have been tested only with the simulator and automatic tests.

**Careful:** writing changes the device. Check the register in the manufacturer's description first.

## Build it yourself

Install [Rust](https://rustup.rs) with the Microsoft C++ build tools, then run in the project folder:

```
cargo test
cargo run --release
```

The installer is made with [Inno Setup 6](https://jrsoftware.org/isinfo.php) from `installer/windows.iss`.

## License

| Who | May use it |
|---|---|
| Private persons, for noncommercial use | Free |
| Schools, charities, government institutions | Free |
| Companies and self-employed persons with a yearly revenue of up to 50,000 USD | Free |
| Companies with a higher revenue | Ask for a license: atis@casno.lv |

The table is about the program and is only a summary. The program may not be sold or included in a product for sale without permission. These are the terms:

- **Program and source code** (everything except `docs/`): [PolyForm Noncommercial License 1.0.0](LICENSE-CODE.txt), with an additional [permission for small businesses](SMALL-BUSINESS-PERMISSION.md).
- **Pictures and documents in `docs/`:** [Creative Commons Attribution-NonCommercial 4.0 International (CC BY-NC 4.0)](LICENSE-DOCS.txt). You may share and adapt them for noncommercial purposes if you name the author.

Libraries and fonts by other authors keep their own licenses: [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

## Latviski

Programma Modbus RTU un ASCII ierīču lasīšanai, iestatīšanai un pārbaudei. Valodu izvēlies augšā pa labi, pamācība ir cilnē "Par programmu". Privātpersonām nekomerciālai lietošanai un uzņēmumiem ar apgrozījumu līdz 50 000 USD gadā programma ir bez maksas; lielākiem uzņēmumiem vajag atļauju: atis@casno.lv.

Licences: programmai un kodam [PolyForm Noncommercial 1.0.0](LICENSE-CODE.txt) ar [papildu atļauju maziem uzņēmumiem](SMALL-BUSINESS-PERMISSION.md), attēliem un dokumentiem mapē `docs/` [CC BY-NC 4.0](LICENSE-DOCS.txt).

---

Copyright 2026 Auzzii, atis@casno.lv
