# ATU100-ESP32

N7DDC ATU-100 Extended board (PIC16F1938) with Wi-Fi remote control and
in-circuit PIC programming from an ESP32-WROOM-32E interface board. Open `ATU100-ESP32.code-workspace` in VS Code.

| Folder   | What                                                              |
|----------|-------------------------------------------------------------------|
| `pic/`   | ATU-100 firmware V3.2 ported from mikroC to MPLAB XC8 v3.00, plus the ESP32 link |
| `esp32/` | Rust (esp-idf) firmware: I2C slave, Wi-Fi, web page, PIC programmer |
| `kicad/` | `ESP32_Interface` KiCad 9 project (schematic only so far: 12 V in, 3.3 V buck, ~8.5 V Vpp, ESP32-WROOM-32E with CH340C USB programming, level-shifted PROG-header link that also lets the ESP32 program the PIC), `FacePlates` KiCad 5 panel PCB, `reference/` schematics + manual + N7DDC PCB files, `mechanical/` panel DXF/SVG and STL |

The tuner firmware is based on David Fainitski's (N7DDC)
[ATU-100 firmware](https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards).
That repository has no licence file, so check with the author before
publishing this port.

## Build everything

Run `build-all.bat` (or `build-all.bat clean`). It builds the PIC and the
ESP32 firmware and prints where the outputs are:
`pic\build\ATU100-ESP32.hex`, and `D:\atu-tgt\xtensa-esp32-espidf\release\atu100-esp32`
(ELF) plus `D:\atu-tgt\atu100-esp32.bin` for the ESP32.

## How the PIC and ESP32 talk

The PIC16F1938 has no free pins (the hardware UART pins drive the
Cap_47/Cap_10 relays), so the ESP32 joins the **display I2C bus**
(RB6 = SCL, RB7 = SDA) as an I2C slave at address `0x42`. The OLED keeps
working. Once per main-loop pass the PIC writes a 16-byte status frame and
reads a 7-byte command frame back; see `pic/src/esp_link.h`. If no ESP32
answers, the PIC carries on as normal.

The link only runs when an I2C display type is set in EEPROM cell 1
(type 0, the two-colour LED, uses RB6/RB7 as outputs).

### Wiring

The interface board (`kicad/ESP32_Interface`) plugs into the ATU-100's
5-pin PROG header, and the OLED plugs into the board.

| PROG header      | ESP32-WROOM-32E                          |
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
   (leave the SSID empty for an open access point `ATU-100` at http://192.168.71.1/).
2. Build: `ESP32: Build` task (`cargo build --release`). The first build
   downloads ESP-IDF and takes a while. Build output goes to `D:\atu-tgt`
   (set in `esp32/.cargo/config.toml`) because ESP-IDF fails on long
   Windows paths; that folder is safe to delete.
3. Flash: `ESP32: Flash + monitor` task, which prints the IP address.

Web API: `GET /api/status` (JSON), `POST /api/cmd?c=tune|reset|wake`,
`?c=bypass&on=0|1`, `?c=auto&on=0|1`, `?c=set&ind=0-127&cap=0-127&sw=0|1`.

### Programming the PIC from the ESP32

Open the web page, expand **PIC firmware**, pick `pic/build/ATU100-ESP32.hex`
and press **Program PIC**. The ESP32 stops the I2C link, puts ~8.5 V on MCLR,
and checks the device ID; it refuses anything that isn't a PIC16F1938. It
then erases and writes flash, verifies it, and writes the config words last.
It keeps the EEPROM (your settings) unless **Also write EEPROM** is ticked.
Then it resets the PIC, which boots the new firmware. It needs the 12 V
supply. **Read chip ID** checks the wiring without changing anything.

From a PC without the page:

```powershell
curl.exe -X POST --data-binary "@pic/build/ATU100-ESP32.hex" "http://atu100/api/pic/program?eeprom=0"
curl.exe http://atu100/api/pic/status
```
