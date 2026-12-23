# ATU-100 EXT hardware reference

Facts about the N7DDC ATU-100 Extended board (rev 2.0, PIC16F1938) and how
this project's interface board connects to it. Sources: the N7DDC schematic
(`kicad/reference/Schematic_ATU-100 7x7.pdf`) and user manual
(`kicad/reference/230403 ENG_ATU-100_Extended_Board_User_Manual.pdf`).
Values marked *(calc)* are worked out here, not stated in those documents.

## Matching network

An L network: seven switched series inductors, seven switched shunt
capacitors, and one relay (S8) that moves the capacitor bank to the input or
the output side of the inductors. Every relay is an HK4100F-DC12V driven by
a 2N7002 from a PIC pin, **active high** (pin high = relay on).

| Relay | Element | Value | PIC pin |
|---|---|---|---|
| S1 | L1 | 0.05 µH | RB3 (24) |
| S2 | L2 | 0.1 µH | RA2 (4) |
| S3 | L3 | 0.22 µH | RB4 (25) |
| S4 | L4 | 0.45 µH | RA3 (5) |
| S5 | L5 | 1.0 µH | RB5 (26) |
| S6 | L6 | 2.2 µH | RA5 (7) |
| S7 | L7 | 4.4 µH | RA4 (6) |
| S8 | C bank input/output side | - | RC0 (11) |
| S9 | C1 | 10 pF | RC7 (18) |
| S10 | C2 | 22 pF | RC3 (14) |
| S11 | C3 | 47 pF | RC6 (17) |
| S12 | C4 | 100 pF | RC2 (13) |
| S13 | C5 | 220 pF | RC5 (16) |
| S14 | C6 | 470 pF | RC1 (12) |
| S15 | C7 | 1000 pF | RC4 (15) |

- Each inductor relay's resting contact shorts its inductor, so energising
  the relay puts the inductor in circuit and all-off is 0 µH (manual cell 0F
  inverts this for normally-open relays). Each relay coil has a 1 µF
  capacitor beside it on the schematic.
- Totals: 8.42 µH *(calc, sum of the values above; the manual quotes 8.53 µH)*
  and 1869 pF. Steps are roughly binary, so 7 bits each give 128 settings.
- Capacitors C1-C7 are silver mica 500 V. L1-L3 air core, L4-L7 on T68-2.
- The manual's display convention: L shown on the top line means C is on
  the output (antenna) side; L on the bottom line means C is on the input.
- The UART pins RC6/RC7 drive relays, so the PIC has no serial port free.

## RF measurement

- Tandem match T1/T2: BN43-202 cores, 1:10, 50 Ω loads R1/R2 (2512, 1 W).
- Peak detectors D1/D2 (BAT41 or 1N5711) with 10 nF, then 68 kΩ / 34 kΩ
  dividers (÷3) and 10 nF filters into the ADC.
- **Reflected (RVS) → RA0/AN0 (pin 2); forward (FWD) → RA1/AN1 (pin 3).**
- ADC full scale 4.096 V (PIC16F1938 fixed reference, per the manual) ⇒
  12.3 V at the detector ⇒ 123 V peak on the line ⇒ about 151 W into 50 Ω
  *(calc)*, matching the manual's "maximum measured power 150 W".
- Diode non-linearity is corrected in software (EEPROM cell 0E).
- Manual figures: 0.1-150 W measured, ±10 %, 0.1 W steps below 10 W.
  At least 5 W is needed to tune (EEPROM cell 05).

## Controls and other I/O

| Signal | PIC pin | Circuit | Function |
|---|---|---|---|
| Tune button | RB0 (21) | 10 kΩ pull-up (R19), 1 kΩ series (R5), 100 nF | short (< 250 ms): reset L/C; longer: tune |
| Bypass button | RB1 (22) | 10 kΩ pull-up (R17) | toggle bypass |
| Auto button | RB2 (23) | 10 kΩ pull-up (R18) | toggle automatic mode (stored) |
| Tx_req | RA7 (9) | output | high while tuning: ask the radio for carrier |
| /Tx_req | RA6 (10) | output | inverse of Tx_req |
| Display / ICSP clock | RB6 (27) | PROG pin 5 | I2C SCL to the display; ICSPCLK |
| Display / ICSP data | RB7 (28) | PROG pin 4 | I2C SDA; ICSPDAT |
| MCLR | pin 1 | 10 kΩ pull-up (R16), PROG pin 1 | reset; Vpp for programming |

All buttons are active low. Every PIC pin is used.

Power: 12 V (10-15 V) through D3 (RL201) to the relays and a 78L05 for the
PIC. Manual: 150-200 mA typical, 400 mA maximum (all relays on).

Power-on modes from the manual: Tune + Bypass + Auto held = fast test (all
relays on); Bypass + Auto held = step-by-step test mode.

## Settings in EEPROM (from the manual, firmware 3.x)

Addresses are hex. "Two digits" values are written as they read: 13 means 1.3.

| Cell | Meaning | Default |
|---|---|---|
| 00 | Display I2C address (4E/7E LCD expander, 78/7A OLED) | 4E |
| 01 | Display type: 0 LED, 1 1602 LCD, 2/3 OLED 128x32 (3 inverted), 4/5 OLED 128x64 (5 inverted) | 01 |
| 02 | Automatic mode on (written by the Auto button) | 00 |
| 03 | Relay settle time, ms (includes detector settling) | 15 |
| 04 | Auto mode SWR threshold (13 = 1.3) | 13 |
| 05 | Minimum power to tune, W (×10 W in high-power mode) | 05 |
| 06 | Maximum power to tune, W; 00 = no check | 00 |
| 07 | OLED row offset (down) | 01 |
| 08 | OLED column offset (left) | 02 |
| 09 | Maximum starting SWR to tune; 00 = no check | 00 |
| 0A | Number of inductors (5-7) | 07 |
| 0B | Inductors in linear steps | 00 |
| 0C | Number of capacitors (5-7) | 07 |
| 0D | Capacitors in linear steps | 00 |
| 0E | Software detector linearity correction | 01 |
| 0F | Inverted inductor control (normally-open relays) | 00 |
| 10-1D | Inductor values, nH, two BCD-style cells each, smallest first | |
| 20-2D | Capacitor values, pF, two cells each | |
| 30 | High-power measurement mode (to 9999 W) | 00 |
| 31 | Tandem match turns ratio (10 → about 150 W full scale) | 10 |
| 32 | Display / backlight on-time, s; 00 = always (this firmware: FF, never written, also = always) | 00 |
| 33 | Extra indication: antenna power and efficiency | 01 |
| 34 | Feeder loss, dB (12 = 1.2 dB) | 12 |
| 35 | Stock 3.2: relays off while the display is off. This firmware ignores it and keeps the match | 00 |

Automatic mode (manual): retune when SWR is above the threshold (cell 04)
and has changed by more than (threshold - 1) since the last tune.

## How this project connects

The interface board plugs into the 5-pin PROG header (MCLR, +5 V, GND, DAT,
CLK; pin 1 = MCLR) and the OLED moves to the board's J2. The ESP32 is an I2C
slave at 0x42 on the display bus; the PIC exchanges a status frame and a
command frame with it once per main-loop pass (`pic/src/esp_link.h`). For
ICSP the ESP32 switches about 8.5 V onto MCLR and drives DAT/CLK directly,
with the OLED disconnected. See `kicad/ESP32_Interface` and the README.

Commands the ESP32 can send today: tune, reset L/C, bypass on/off, auto
on/off, **set L/C relays** (ind bits, cap bits, C side), display on, and
text messages. The status frame reports power, SWR, the relay bits, L in nH,
C in pF and the mode flags.
