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

The PIC stays on the board and keeps doing the tuning. The ESP32 plugs into the 5-pin **PROG**
header, where the display used to go. It uses that header for two jobs:

- **Normal running:** a serial link on DAT and CLK (RB7 and RB6).
- **Programming the PIC:** high-voltage ICSP on all of MCLR, DAT and CLK. The ESP32 can back up,
  flash and verify the PIC, so no PICkit is needed. Firmware for both chips updates over the
  ESP32's USB port, or later over Wi-Fi.

| PROG pin | PIC signal | Display used | Interface board |
| --- | --- | --- | --- |
| 1 | MCLR | — | HV switch: 9 V for programming, 0 V for reset, released (the board's R16 holds it at 5 V) for run |
| 2 | +5V | power | 5 V side of the level shifter (reference only) |
| 3 | GND | ground | GND |
| 4 | DAT / RB7 | SDA | BSS138 level shifter to ESP32 GPIO17 (UART TX, and ICSP data, which goes both ways) |
| 5 | CLK / RB6 | SCL | BSS138 level shifter to ESP32 GPIO16 (UART RX, and ICSP clock) |

The shifter is needed for two reasons. In programming mode, the PIC's DAT and CLK inputs need
0.8 × VDD (4 V) to read a high. And the PIC's 5 V TX must not drive an ESP32 pin directly.

The ESP32 DevKit is powered from the board's 12 V through a Recom R-78E5.0-1.0. That feeds the
DevKit's 5V pin through a Schottky diode, so plugging in USB at the same time is safe, and the
DevKit's own regulator makes its 3.3 V. The ATU's 78L05 is rated for about 100 mA and must not
power the ESP32.

The ATU board has a 0.1 uF capacitor (C20) from MCLR to ground. With R7 (330 ohm), the rise to
Vpp takes about 30 us. PICkits program these boards through the same header, so this should be
fine. If entering programming mode fails on the bench, lower R7 or remove C20. C20 only filters
the reset line.

## Interface board (step 1)

KiCad 9 project in `hardware/kicad/`:

- an ESP32-DevKitC V4 (38-pin, WROOM-32) on 2 x 19 sockets, with USB for flashing both chips
  and for logs
- a 500 mA polyfuse and a reverse-polarity Schottky, then a Recom R-78E5.0-1.0 (12 V in, 5 V out
  at 1 A) for the DevKit
- a 12 V input connector, wired in parallel with the ATU's DC jack
- a 5-pin cable connector to the ATU's PROG header
- a 2-channel BSS138 bidirectional level shifter between 3.3 V and the ATU's 5 V, for DAT and CLK
- Vpp: an LM317L set to 8.7 V. The PIC16F1938 needs 8.0 to 9.0 V on MCLR for programming.
- the MCLR switch: a high-side PNP (Q1), driven by an NPN (Q2) from GPIO25, connects Vpp through
  R7. A second NPN (Q3) on GPIO26 pulls MCLR to 0 V for reset. With both off, the ATU's R16
  holds MCLR at 5 V and the PIC runs. Pull-downs keep both switches off while the ESP32 boots.

The schematic is in `hardware/kicad/`, with a PDF copy beside it. The BOM is `hardware/bom/atu100-esp32-interface-bom.csv`.
