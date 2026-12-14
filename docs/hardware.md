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

The ESP32 gets its own 3.3 V from the board's 12 V supply, through a Recom R-78E3.3-1.0 on the
interface board. The ATU's 78L05 is rated for about 100 mA and must not power the ESP32.

## Interface board (step 1)

KiCad 9 project in `hardware/kicad/`:

- an ESP32-WROOM-32 DevKit on 2 x 19 headers, with USB for flashing both chips and for logs
- a Recom R-78E3.3-1.0 (12 V in, 3.3 V out at 1 A) with input and output capacitors, and a
  reverse-polarity diode
- a 12 V input connector, wired in parallel with the ATU's DC jack
- a 5-pin cable connector to the ATU's PROG header
- a 2-channel BSS138 bidirectional level shifter between 3.3 V and the ATU's 5 V, for DAT and CLK
- the MCLR switch: a 78L09 from 12 V, and a high-side PNP switched by an NPN from one ESP32
  GPIO for 9 V. A second NPN from another GPIO pulls MCLR to 0 V. With both off, MCLR floats
  and the board's R16 pull-up holds it at 5 V.

Part numbers for the BOM come from DigiKey and Mouser.
