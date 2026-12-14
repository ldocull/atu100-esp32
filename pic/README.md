# PIC16F1938 firmware (MPLAB XC8)

A port of N7DDC's ATU-100 Extended firmware 3.2 from mikroC PRO to **MPLAB XC8** (free), with
these changes:

- **Kept:** auto-tune, the buttons (Tune, Auto, Bypass), the PIC's SWR-triggered Auto mode,
  Tx_req, the power and SWR measurement, and the EEPROM settings.
- **Removed:** the display driver and fonts. The display pins RB6 and RB7 become the serial link
  to the ESP32, and dropping that code frees flash. Firmware 3.2 uses 93 % of flash and 85 % of RAM.
- **Added:** a software UART at 9600 8N1 on RB6 (TX) and RB7 (RX), with the command set in
  [docs/serial-protocol.md](../docs/serial-protocol.md).
- **LVP enabled** in the configuration word. After the first flash, an MPLAB Snap works too.

Status: **not started** (step 2 of the plan). The VS Code project files, the `src/` folder and
the XC8 build are added in that step.

## Setup

1. Install [MPLAB XC8](https://www.microchip.com/xc8) (free edition).
2. Install VS Code's **MPLAB Extension Pack** (`microchip.mplab-extension-pack`). VS Code offers
   it when you open this folder. You can also use MPLAB X IDE instead.
3. To read the original sources side by side, run the task **Fetch original 3.2 sources**
   (Terminal → Run Task). It puts them in `upstream/`, which git ignores.

How to connect the programmer: [docs/pic-programming.md](../docs/pic-programming.md).
