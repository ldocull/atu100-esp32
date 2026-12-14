# Hardware

## The ATU-100 Extended board

From N7DDC's schematic, rev 2.0 (28-07-2020), and firmware 3.2:

- 7 inductor relays (0.05 to 4.4 uH), 7 capacitor relays (10 to 1000 pF), and 1 relay that
  moves the capacitors between the input and output sides. That's 15 HK4100F 12 V relays, each
  switched by a 2N7002.
- PIC16F1938-I/SS (SSOP-28) running from a 78L05 at 5 V.
- Tandem-match SWR bridge with FWD and RVS read by the PIC's ADC (4.096 V full scale).
- Tune, Auto and Bypass buttons, optional I2C display on RB6/RB7, and Tx_req outputs on RA6/RA7.

## How the ESP32 connects

The PIC stays on the board and keeps doing the tuning. The ESP32 replaces the display, using the
display pins as a serial link. Only 3 wires go to the ATU.

| ATU display header | Signal | ESP32 (WROOM-32 DevKit) |
| --- | --- | --- |
| GND | ground | GND |
| SCL (RB6) | PIC TX, 5 V | GPIO16 (U2RXD) through a 10k / 20k divider |
| SDA (RB7) | PIC RX | GPIO17 (U2TXD), 3.3 V |
| +5V | not used | |

The ESP32 gets its own 3.3 V from the board's 12 V supply, through a Recom R-78E3.3-1.0 on the
interface board. On the bench, USB powers it. The ATU's 78L05 is rated for about 100 mA and
must not power the ESP32.

## Interface board (step 1)

KiCad 9 project in `hardware/kicad/`:

- an ESP32-WROOM-32 DevKit on headers. A module-down version can come later.
- a Recom R-78E3.3-1.0, taking 12 V in and giving 3.3 V at 1 A, with input and output capacitors
- a 12 V input connector, wired in parallel with the ATU's DC jack
- a 4-pin cable connector to the ATU display header
- the RX divider
- a 5-pin PROG pass-through, so a PICkit can stay connected next to the ESP32
- an optional 2-channel level shifter footprint (BSS138), if 3.3 V into RB7 turns out to be
  marginal

The BOM uses DigiKey and Mouser part numbers.
