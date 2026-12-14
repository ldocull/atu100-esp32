# PIC16F1938 firmware (MPLAB XC8)

A port of N7DDC's ATU-100 Extended firmware 3.2 from mikroC PRO to **MPLAB XC8** (free), with
these changes:

- **Kept:** auto-tune (same algorithm and constants), the buttons (Tune, Auto, Bypass), the PIC's
  SWR-triggered Auto mode, Tx_req, the power and SWR measurement, the idle relay release
  (EEPROM 0x32 and 0x35), test mode and fast test mode, and the EEPROM layout.
- **Removed:** the display driver and fonts, the 2-colour LED option, the feeder-loss and
  efficiency display, and the feeder-loss entry screen (Tune held at power-up). The display pins
  RB6 and RB7 become the serial link to the ESP32.
- **Added:** an interrupt-driven software UART at 9600 8N1 on RB6 (TX) and RB7 (RX), with the
  command set in [docs/serial-protocol.md](../docs/serial-protocol.md). It keeps working during
  a tune, so `R`, `V` and `X` (cancel) are answered while tuning.
- **LVP enabled** in the configuration word. After the first flash, an MPLAB Snap works too.
  The other configuration bits match stock (including the watchdog being off).

Status: **ported, not yet run on hardware.** The host tests pass, and CI builds the hex with XC8.

## Files

| File | What |
| --- | --- |
| `src/main.c` | Start-up, main loop, buttons, Auto mode trigger, serial command handler |
| `src/atu.c` | Measurement and the tuning algorithm (stock `main.h`) |
| `src/uart.c` | Software UART: Timer2 clocks TX, RB7 edge + Timer4 clock RX |
| `src/hw.c` | Port setup, ADC, data EEPROM, delays, button debounce, default EEPROM image |
| `src/config.c` | Configuration words |
| `test/` | Host tests with gcc: UART timing simulation and command handler checks |

## Setup

1. Install [MPLAB XC8](https://www.microchip.com/xc8) (free edition), version 3.10 or later.
2. Install VS Code's **MPLAB Extension Pack** (`microchip.mplab-extension-pack`). VS Code offers
   it when you open this folder (or `atu100-esp32.code-workspace`).
3. Open the `pic` folder. The extension finds the project in `.vscode/atu100-pic.mplab.json`
   (device PIC16F1938, PICkit 5, XC8 at -O2). Use its **Build** and **Program** actions.
   If your XC8 or DFP versions differ, the extension offers to switch to the ones you have.

Other ways to build:

- **Terminal → Run Build Task** runs `xc8-cc` directly and writes `out/atu100-pic.hex`. It needs
  `xc8-cc` on PATH, and the environment variable `XC8_DFP` set to the device pack's `xc8` folder,
  because XC8 3.x doesn't include device support. The MPLAB extension downloads the pack to
  `~/.mchp_packs/Microchip/PIC12-16F1xxx_DFP/<version>/xc8`; that path works.
- The **Host tests (gcc)** task runs `make -C test` (needs gcc and make; on Windows use MSYS2 or
  WSL). No XC8 needed.
- To read the original sources side by side, run the task **Fetch original 3.2 sources**. It
  puts them in `upstream/`, which git ignores.

How to connect the programmer: [docs/pic-programming.md](../docs/pic-programming.md). The
project file turns off "power target from tool" and turns on "preserve EEPROM", so your board's
settings survive a flash.

## Notes on the port

- **Timing.** 16 MHz internal oscillator as stock. The UART uses Timer2 and Timer4 with a 1 us
  tick (104 us per bit, 0.16 % from 9600). Interrupts stretch busy-wait delays very slightly while
  bytes are moving, which doesn't matter for relay settling or the 3 ms peak-detector loop.
- **Stock bug fixed:** after a tune that ended early during the fine pass, 3.2 left `L_mult` (or
  `C_mult`) at 1, so later coarse tunes only reached a quarter of the inductor range until a
  power cycle. The port restores both multipliers on every exit.
- **Small changes:** a tune started while in bypass restores Auto mode afterwards (stock left it
  off). In test mode the capacitor step-up limit uses `C_mult` (stock used `L_mult`). An `S`
  command doesn't write EEPROM, so it doesn't wear it on every band change; the PIC still saves
  after each tune, as stock.
- **EEPROM defaults.** The hex carries the stock 3.2 default EEPROM image, so a blank chip starts
  with sensible settings. Program with "Preserve EEPROM" to keep the board's own.
- **Debugging** goes over the serial link: the ESP32 (or a USB-serial adapter on the PROG header
  at 5 V levels) sees the `I` banner at start-up and every reply. No in-circuit debugger needed.

## Licence of the original

N7DDC's repository has no licence file. `src/atu.c` and much of `src/main.c` are close ports of
his code, so this folder is a derivative of it. That's fine in this private repository, but ask
N7DDC (or rewrite those parts) before publishing it.
