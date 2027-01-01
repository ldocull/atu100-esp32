# ATU100-ESP32

The ATU100-ESP32 converts a typical ATU-100 (N7DDC) into a frequency-agile tuner over WiFi or Bluetooth. The ESP32 works as a manager to the ATU-100, remembering tunings for previously learned frequencies and provides instant band switching. When paired with an Amplifier like a GPA100 Xiegu, a controller app like the GPA100_Server (https://github.com/ldocull/gpa100_server) allows the amp and tuner to switch together preventing SWR faults at the amp. If the antenna changes, the ATU100-ESP32 automatically (or manually) relearns the new tunings.

N7DDC ATU-100 Extended board (PIC16F1938) with Wi-Fi remote control and
in-circuit PIC programming from an ESP32-DevKitC-32E on an interface board. Open `ATU100-ESP32.code-workspace` in VS Code.
<img width="3024" height="4032" alt="IMG_4444" src="https://github.com/user-attachments/assets/741e89f8-5a05-4960-90fa-bd4df22ff0be" />
<img width="4032" height="3024" alt="IMG_4434" src="https://github.com/user-attachments/assets/aaa44274-63c8-4bc3-a4ca-2a53fdbfc70a" />

| Folder   | What                                                              |
|----------|-------------------------------------------------------------------|
| `pic/`   | ATU-100 firmware V3.2 ported from mikroC to MPLAB XC8 v3.00, plus the ESP32 link |
| `esp32/` | Rust (esp-idf) firmware: I2C slave, Wi-Fi, web page, PIC programmer |
| `pc/`    | Rust Windows app **ATU-100 Panel**: control panel window plus a TCP bridge for other programs |
| `kicad/` | `ESP32_Interface` KiCad 9 project (schematic only so far: 12 V in, 5 V buck feeding a socketed ESP32-DevKitC-32E, ~8.5 V Vpp, level-shifted PROG-header link that also lets the ESP32 program the PIC), `FacePlates` KiCad 5 panel PCB, `reference/` schematics + manual + N7DDC PCB files, `mechanical/` panel DXF/SVG and STL |

The tuner firmware is based on David Fainitski's (N7DDC)
[ATU-100 firmware](https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards).
The repository has no licence file, but his user manual (the 2023 English
edition, `kicad/reference/230403 ENG_ATU-100_Extended_Board_User_Manual.pdf`)
opens with: *"There are no restrictions and prohibitions on the use of this
material for any purpose, as well as all related materials, the author of
which is N7DDC."* The PIC firmware in `pic/` is a port of his V3.2 sources
under that grant. Credit to David Fainitski, N7DDC, for the tuner design and
its firmware.

The ESP32 firmware (`esp32/`), the Windows app (`pc/`), the tools and the
interface board (`kicad/ESP32_Interface`) are this project's own work; the
ESP32 uses its own font and display code, not the tuner firmware's.

## Build everything

Run `build-all.bat` (or `build-all.bat clean`). It builds the PIC and the
ESP32 firmware and prints where the outputs are:
`pic\build\ATU100-ESP32.hex`, and `D:\atu-tgt\xtensa-esp32-espidf\release\atu100-esp32`
(ELF) plus `D:\atu-tgt\atu100-esp32.bin` for the ESP32.

## How the PIC and ESP32 talk

The PIC16F1938 has no free pins (the hardware UART pins drive the
Cap_47/Cap_10 relays), so the ESP32 joins the **display I2C bus**
(RB6 = SCL, RB7 = SDA) as an I2C slave at address `0x42`. The OLED keeps
working. Once per main-loop pass the PIC writes a 24-byte status frame and
reads a 7-byte command frame back; see `pic/src/esp_link.h` (protocol v2;
the ESP32 still accepts the 16-byte v1 frames of older PIC firmware). If no
ESP32 answers, the PIC carries on as normal.

The status frame carries the PIC's four user ID words, which hold a
fingerprint of the firmware it runs (stamped in by the ESP32 when it
programs the PIC), and the display type. The ESP32 can also send up to four
lines of text that the PIC shows on its display for a few seconds (the IP
address, "PIC update", ...). The message goes away early on RF (10 W or
more), a tune, or a button press.

The link only runs when an I2C display type is set in EEPROM cell 1
(type 0, the two-colour LED, uses RB6/RB7 as outputs).

### Wiring

The interface board (`kicad/ESP32_Interface`) plugs into the ATU-100's
5-pin PROG header, and the OLED plugs into the board.

| PROG header      | ESP32-DevKitC-32E                        |
|------------------|------------------------------------------|
| DAT / SDA (RB7)  | GPIO21, via BSS138 level shifter         |
| CLK / SCL (RB6)  | GPIO22, via BSS138 level shifter         |
| MCLR             | GPIO25 switches ~8.5 V Vpp on, GPIO26 pulls it low |
| +5V, GND         | +5V powers only the PIC-side pull-ups     |

GPIO27 disconnects the OLED while the PIC is being programmed; GPIO2 is a
status LED (on while programming). ESP32 pins are not 5 V tolerant, so
don't wire them straight to the header.

## PIC firmware (`pic/`)

- **Build:** Ctrl+Shift+B (`pic/build.ps1`, XC8 v3.00). Output `pic/build/ATU100-ESP32.hex`.
- **Flash:** run the `Flash` task. It uses MPLAB IPE 6.20 and **keeps the
  EEPROM already on the chip** (`-Z`), so your display type, relay values
  and calibration survive. It powers the board from the programmer (`-OL`);
  remove `-OL` from `pic/.vscode/tasks.json` if the board has its own supply.
- EEPROM defaults from the original firmware are in `pic/src/eeprom_defaults.c`.

## ESP32 firmware (`esp32/`)

One-time setup (already done on this PC): `cargo install espup ldproxy espflash`,
then `espup install --targets esp32`.

1. Copy `esp32/cfg.toml.example` to `esp32/cfg.toml` and set your Wi-Fi
   (or leave the SSID empty and set it up from a phone, see **Wi-Fi** below).
2. Build: `ESP32: Build` task (`cargo build --release`). The first build
   downloads ESP-IDF and takes a while. Build output goes to `D:\atu-tgt`
   (set in `esp32/.cargo/config.toml`) because ESP-IDF fails on long
   Windows paths; that folder is safe to delete.
3. Flash: `ESP32: Flash + monitor` task, which prints the IP address.
   It writes the partition table from `esp32/partitions.csv` (named in
   `esp32/espflash.toml`), which adds the 64 kB `pichex` partition for the
   stored PIC firmware. **A board flashed before this table existed must be
   flashed once over USB** this way; until then the firmware runs but cannot
   store a PIC image. NVS (saved Wi-Fi) stays where it was, so it survives.

### Wi-Fi

Credentials saved from the web page win over the ones built in from
`cfg.toml`. The ESP32 tries the network three times at boot. If that fails,
or no network is set, it opens the access point **ATU-100** (no password):
join it with a phone, browse to http://192.168.71.1/, open **Wi-Fi**, enter
the network and press **Save and restart**. While the access point is up the
ESP32 keeps trying the configured network every 30 s and restarts normally
once it answers. **Forget saved** goes back to the `cfg.toml` network.

The tuner's own display shows the address, so no serial monitor is needed:
`WiFi <network>` / `<IP>` at boot, whenever the PIC (re)starts talking and
when the address changes; in setup mode `WiFi ATU-100` / `192.168.71.1`
every minute. On the 128x64 displays (types 4 and 5) it is split over four
short lines.

Web API: `GET /api/status` (JSON), `POST /api/cmd?c=tune|reset|wake`,
`?c=bypass&on=0|1`, `?c=auto&on=0|1`, `?c=set&ind=0-127&cap=0-127&sw=0|1`;
`GET|POST|DELETE /api/pic/firmware` (stored firmware, see below);
`GET /api/wifi`, `POST /api/wifi` (form fields `ssid`, `psk`),
`POST /api/wifi/forget`; `GET|POST /api/esp/firmware` and
`POST /api/esp/rollback` (the ESP32's own firmware, see below);
`POST /api/freq` and `/api/memory` (next section).

### Band memory

The tuner can't measure frequency, so it has to be told where the radio is.
Then it sets the last good L/C for that spot before you transmit, instead of
tuning from wherever the relays were. There are three ways to tell it:

- **Band buttons** on the Tuner tab of the Windows app, or on the module's web
  page. Press one after changing band on the radio.
- **Follow the radio** in the Windows app: it reads the frequency from Hamlib
  `rigctld`, port 4532. GPA100 Server runs one, so with that open just tick
  the box; the server needs no change.
- **Another program**: `FREQ <hz>` on the TCP bridge, or
  `POST /api/freq?hz=<hz>` to the module. Send it on every change and repeat it
  every few seconds.

How it behaves:

- Relays only switch when there is no RF: the PIC measures again just before
  it acts, and skips the change at 1 W or more. It takes about half a second, so
  give it a second or two after changing band before keying, or it autotunes.
  This needs the PIC firmware from this version as well.
- A match is saved once SWR has been steady at 2.0 or better for about 1.5 s
  of transmitting, however it was found (Auto, TUNE, or by hand).
- After a band button or TUNE, one transmission is saved. Later ones aren't,
  so a radio moved to another band without telling the tuner doesn't spoil
  what is saved. While a program repeats the frequency, saving stays on.
- With a frequency, settings are kept per 3 kHz, up to 24 per band, and the
  ones in between are estimated ([how](docs/tuning-memory.md)). A full band
  drops the point whose neighbours are closest together, so the points stay
  spread out. With a button there is one per band.
- Nothing saved for a band: the relays are left alone.
- To see everything saved, open **Saved settings** on the module's web page. It
  has a link to save the table as a CSV file for Excel (also at
  `http://atu100/api/memory.csv`).
- With a different antenna, **Forget** the band, or just tune again.

Web API: `POST /api/freq?hz=<hz>` or `?band=20m`; `GET /api/memory` lists what
is saved, `GET /api/memory.csv` the same for a spreadsheet, `POST /api/memory` saves the present L/C, `DELETE
/api/memory?band=20m|all` forgets. `/api/status` adds `freq`, `band`,
`band_note` and `saved_bands`. The memory is in NVS, so firmware updates over
Wi-Fi or USB keep it; `--erase-parts nvs` clears it.

### Updating the ESP32 over Wi-Fi

After one USB flash of a version that has this, the ESP32's own firmware can
be updated without the cable:

1. Run `build-all.bat`. It makes `D:\atu-tgt\atu100-esp32.bin`. (The
   `ESP32: Build` task alone doesn't make that file; the task
   **ESP32: Build .bin for Wi-Fi update** does.)
2. In ATU-100 Panel open **Module firmware**, check the build time shown for
   the file, and press **Update module**. Or open the module's web page,
   expand **Module firmware (ESP32)**, pick the file and press
   **Update module**.
3. The module restarts by itself. Leave it on for a minute.

The new version goes into the app slot that isn't running, so the version
that works stays in the module. The file is checked before it is used, and
the new version then runs on trial: once it has been on Wi-Fi for 20 s it is
kept. If it crashes or is switched off before that, or isn't on Wi-Fi within
3 minutes, the module goes back to the version before it, and the app and
the page say so. **Go back to previous** does the same by hand.

Things to know:

- **The first USB flash must include the bootloader**, because the bootloader
  does the going back. `ESP32: Flash + monitor` does that: `esp32/espflash.toml`
  names the bootloader from this build. It also clears `otadata`, so that the
  version flashed over USB is the one that starts. Saved Wi-Fi and the stored
  PIC firmware are kept.
- If your router is off during the restart, a good version is given up too.
  Just update again.
- An update is refused while the PIC is being programmed or there is RF, and
  the restart waits for RF to stop. The PIC isn't updated during the trial.
- Older versions, which can't be updated over Wi-Fi, are refused; use USB to
  go back to one.
- Anyone on your network can update the module, as with the PIC firmware.

From a PC without the app (the header is required; it stops other web sites
from sending firmware through your browser):

```powershell
curl.exe -H "X-ATU-Update: 1" --data-binary "@D:/atu-tgt/atu100-esp32.bin" http://atu100/api/esp/firmware
curl.exe http://atu100/api/esp/firmware
```

### Bluetooth LE (optional build)

For portable use the tuner can also be reached over Bluetooth LE, and it
looks like a second Xiegu GPA100 to
[gpa100_server](https://github.com/ldocull/gpa100_server): service `0xFFE0`,
characteristic `0xFFE1` (write, write without response, notify), advertised
as **ATU-100** or **ATU-100 &lt;callsign&gt;** (for example `ATU-100 WR9R`),
with the FFE0 UUID in the advertisement too. The GPA100 advertises FFE0 with
no name, so a name starting `ATU` marks the tuner. Set the callsign with
`callsign = "WR9R"` in `cfg.toml`, or over Bluetooth with `CALLSIGN WR9R`
(saved; `CALLSIGN NONE` clears it, `CALLSIGN` alone reads it), up to 10
letters, digits, `/` or `-`. The server keeps two links, one to the amp and one to the
tuner, and sends both the same CI-V frames (IC-705 style, radio `0xA4`,
controller `0xE0`):

| Server sends | Tuner does |
|---|---|
| `FE FE E0 A4 03 <5 BCD bytes> FD` (also cmd `00`) | takes the frequency, and from it the band |
| `FE FE E0 A4 1C 00 <00/01> FD` | notes TX state |

When a client turns on notifications the tuner sends a greeting line and
asks for the frequency itself (`FE FE A4 E0 03 FD`), as the amp does. The
tuner's own commands go as text lines (ended by CR, LF or the end of the
BLE write) on the same
characteristic, the same commands as the TCP bridge above, answered by the
module itself, plus `FREQ`, `FREQ <hz>` and `BAND`; `STATUS` adds
`freq=<hz> band=<name> tx=0|1` at the end. Text never holds `0xFE`/`0xFD`,
so the server's CI-V parser skips it. One client at a time, like the amp,
but the newest connection wins, so a client that lost the link gets back at
once.
Wi-Fi keeps working alongside (the two share the radio).

It is off in the normal build. To build it (PowerShell, in `esp32/`):

```powershell
$env:ESP_IDF_SDKCONFIG_DEFAULTS = "$PWD\sdkconfig.defaults;$PWD\sdkconfig.bluetooth"
$env:CARGO_TARGET_DIR = "D:/atu-tgt-bt"
cargo build --release --features bluetooth
```

or run the `ESP32: Build with Bluetooth` task. It builds into its own
folder so switching between the two builds doesn't rebuild ESP-IDF each
time. To try it without the server, any BLE terminal app (nRF Connect,
LightBlue, Serial Bluetooth Terminal) can connect to **ATU-100**, turn on
notifications on `FFE1` and write `STATUS`, `WATCH ON` or `FREQ 14074000`.

### Programming the PIC from the ESP32

Open the web page, expand **PIC firmware**, pick `pic/build/ATU100-ESP32.hex`
and press **Program PIC**. The ESP32 stops the I2C link, puts ~8.5 V on MCLR,
and checks the device ID; it refuses anything that isn't a PIC16F1938. It
then erases and writes flash (8 words at a time), verifies it, and writes the user
IDs and config words last.
It keeps the EEPROM (your settings) unless **Also write EEPROM** is ticked.
Then it resets the PIC, which boots the new firmware. It needs the 12 V
supply. **Read chip ID** checks the wiring without changing anything.

From a PC without the page:

```powershell
curl.exe -X POST --data-binary "@pic/build/ATU100-ESP32.hex" "http://atu100/api/pic/program?eeprom=0"
curl.exe http://atu100/api/pic/status
```

### Automatic PIC update

Upload the `.hex` once to the ESP32 and it keeps the PIC on that firmware:
expand **PIC firmware**, pick the file and press **Store for auto-update**
(or `curl.exe -X POST --data-binary "@pic/build/ATU100-ESP32.hex" http://atu100/api/pic/firmware`).
The file is checked and kept in the ESP32's flash, so it survives a reboot.

Whenever the PIC reports a different fingerprint (or runs firmware too old
to report one), the ESP32 waits for 5 s with no RF and no tune, shows
**PIC update / Do not transmit** on the tuner's display for 3 s, then
programs and verifies the PIC and resets it. The EEPROM (your settings) is
kept. If it is empty, on a new PIC or because erasing a read-protected one
cleared it, the defaults from the file are written, with the display that
answers on the bus: an OLED (`oled_type` in `cfg.toml` says which kind) or a
1602 LCD. Each image is tried once per boot, so a failure doesn't loop; storing
the file again retries. **Remove stored** turns automatic updates off. The page shows
the stored and running fingerprints and what the updater is doing.

If the PIC never talks after boot (blank, crashed, or no link firmware),
the ESP32 looks at it once over ICSP 12 s after boot: it updates it from
the stored image if there is one. If the PIC is blank and nothing is stored,
the ESP32 drives the OLED itself (PIC held in reset) to show where to upload
the firmware.

Things to know:

- A silent PIC gets one ICSP entry (MCLR reset, Vpp) per ESP32 boot, even
  if it was only quiet because its display type is 0 (LED, no link).
- Programming needs the 12 V supply. Don't key the transmitter while
  "PIC update" is shown; the update only starts with no RF, but it doesn't
  stop if RF appears part-way.
- The setup access point has no password; anyone in range can reach the
  page while it is up. It only opens when the configured network can't be
  joined.

## Band buttons on a phone (`web/`)

`web/index.html` is a single page of band buttons for the Xiegu GPA100 amp and
this tuner. It connects to each over Bluetooth LE and sends both the same
frequency. It needs a browser with Web Bluetooth: the free
[Bluefy](https://apps.apple.com/app/id1492822055) on an iPhone, or Chrome or
Edge on a PC. Safari doesn't have it. The page must be served over HTTPS.

- The amp takes one Bluetooth connection at a time, so close gpa100_server or
  nRF Connect first. The amp must be in **[A]** (automatic) mode with
  **BLUETOOTH** selected as its channel.
- The tuner needs the optional Bluetooth build of the ESP32 firmware.
- The page always tells the amp the radio is receiving. Key the amp with its
  KEY jack, and don't change bands while transmitting.

## Windows app (`pc/`)

**ATU-100 Panel** talks to the ESP32 over Wi-Fi through the same web API as
the module's page. It works without the tuner attached: Wi-Fi settings,
stored PIC firmware and the module's status all come from the ESP32.

Build and run (normal stable Rust, not the ESP toolchain):

```
cd pc
cargo run --release
```

The exe is `pc\target\release\atu100-panel.exe`; it needs nothing else.

- **Finding the module:** at start it tries the last address that worked,
  the name `atu100`, the setup access point (192.168.71.1), then scans this
  PC's own /24 network. **Find** repeats that; or type the IP and press
  **Connect**.
- **Tabs:** Tuner (SWR, power, L/C, Tune / Bypass / Auto / Reset, manual
  L/C), PIC firmware (store for auto-update, program once, read chip ID),
  Module firmware (update the ESP32 itself, go back to the previous version),
  Wi-Fi (join another network, forget), Bridge, Log.
- **Bluetooth:** with the module's Bluetooth build (see **Bluetooth LE**
  above), press **Bluetooth** to operate the tuner without Wi-Fi: the
  Tuner tab (status, Tune / Bypass / Auto / Reset, manual L/C, band
  buttons), Follow the radio and the TCP bridge all work over it. Type the
  name in the box beside it (`ATU-100 WR9R`) or leave it empty for the first
  ATU-100 found; the app remembers it and reconnects at start. The PIC
  firmware, Module firmware and Wi-Fi tabs and the saved-settings list need
  Wi-Fi: **Connect** or **Find** switches back. The module serves one
  Bluetooth client at a time and the newest connection takes over, so close
  Bluefy or gpa100_server's link to it first, or they take turns.
- **Settings** are kept in `%APPDATA%\ATU100-Panel\settings.json`.

### TCP bridge

Other programs (loggers, scripts, a future rig-following server) can use the
tuner through the app: connect to `127.0.0.1:4590` (port and "allow other
computers" are on the Bridge tab) and send one command per line:

| Command | Reply |
|---|---|
| `STATUS` | `STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100 ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0 freq=14074000 band=20m` (or `module=1 tuner=0`, `module=0 tuner=0`) |
| `WATCH ON` / `WATCH OFF` | `OK`, then a `STATUS` line whenever it changes |
| `TUNE` | `OK` |
| `BYPASS ON` / `BYPASS OFF`, `AUTO ON` / `AUTO OFF` | `OK` |
| `SET <ind> <cap> <sw>` | `OK` (0-127, 0-127, 0/1) |
| `RESET`, `WAKE` | `OK` |
| `FREQ <hz>`, `BAND <name>` | `OK band=20m`; recalls the saved L/C (see [Band memory](#band-memory)) |
| `FREQ`, `BAND` | `FREQ 14074000 band=20m` or `FREQ none`; `BAND 20m` or `BAND none` |
| `HELP`, `QUIT` | command list, `BYE` |

Errors are `ERR <message>`.

### Planned: follow the radio

This app is meant to grow into the
[gpa100_server](https://github.com/ldocull/gpa100_server) role (same Rust /
eframe stack). Reading the rig's frequency through Hamlib `rigctld` and
presetting the tuner from it are done (see [Band memory](#band-memory)).
Driving the GPA100 amplifier's band over Bluetooth is still to do.


### Planned: whole-system updates over Wi-Fi

Deferred until a tuner is running on the current firmware. The goal: one
downloadable update file, and a small applet (in the Windows app, or the
module's web page) that updates the whole system, ESP32 and PIC, with no
USB. End users never open the box.

- ESP32: done, see **Updating the ESP32 over Wi-Fi**. The update file would
  carry its `.bin`.
- PIC: already handled. The update file carries the PIC hex too, which goes
  into `pichex`, and the existing automatic update programs the tuner.
- **Flash layout:** done. `esp32/partitions.csv` now has two 1.75 MB app
  slots (`ota_0` boots first), `otadata`, `pichex` at its old address and a
  384 KB `tunemem` reserve for the tuning memory; it needs the 4 MB flash of
  the DevKitC-32D/E. Moving a module from the old one-slot table takes one
  USB flash that also clears `nvs` and `otadata`:
  `espflash flash --port COMx --erase-parts nvs,otadata <elf>` (Wi-Fi saved
  through the web page is lost; `cfg.toml`'s network still works). The log
  shows `running from app slot ota_0` at boot.
