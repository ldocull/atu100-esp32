# ATU-100 ESP32

Network control for the N7DDC **ATU-100 Extended** antenna tuner. An ESP32 takes the place of
the display and talks to the tuner's PIC16F1938 over a 3-wire serial link. When the rig changes
frequency, the ESP32 sends the tuner a stored, known-good L/C setting before you transmit.
Auto-tune fills in anything it hasn't seen yet.

```
radio --serial--> rigctld :4532 --> WSJT-X, VarAC, ...
                     |
                     +--TCP--> ESP32 (Wi-Fi) --serial 3 wires--> PIC16F1938 --> relays
                                 ^  frequency -> L/C memory          auto-tune, SWR, buttons
                                 |
                 TCP :4649  tuner:: lines (same as KAT500 Server)
                 UDP :4650  discovery
          K3_P3 Control, server app, telnet
```

## Layout

| Folder | What | Tools |
| --- | --- | --- |
| [`esp32/`](esp32/) | ESP32 firmware: Wi-Fi setup, network protocol, memory, rigctld | Rust, ESP-IDF, VS Code |
| [`pic/`](pic/) | PIC16F1938 firmware: stock 3.2 plus serial commands, no display | MPLAB XC8, VS Code |
| [`hardware/`](hardware/) | Interface board: ESP32 DevKit, Recom 3.3 V supply, connectors | KiCad 9 |
| [`docs/`](docs/) | [Hardware](docs/hardware.md), [serial protocol](docs/serial-protocol.md), [PIC programming](docs/pic-programming.md) | |

Open `atu100-esp32.code-workspace` in VS Code to get all folders at once, with each folder's
tasks and extension recommendations.

## Plan

1. Interface board: KiCad 9 schematic and BOM (DigiKey, Mouser).
2. PIC firmware: port 3.2 to XC8, drop the display code, add the serial commands.
3. ESP32 firmware: Wi-Fi setup hotspot, UDP discovery, `tuner::` server on port 4649,
   frequency memory, rigctld.
4. PC side and bench test: server app and K3_P3 Control support, calibration.

## Credits

The tuner hardware and original firmware are by David Fainitski, N7DDC:
<https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards>.
