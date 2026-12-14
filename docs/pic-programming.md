# Programming the PIC16F1938

## Which programmer

The first flash needs a programmer that supports **high-voltage programming**. The stock
firmware 3.2 has LVP (low-voltage programming) turned off: configuration word 2 = `0x1233`, so
bit 13 is 0. That means the programmer has to raise MCLR to about 9 V to enter programming
mode.

| Programmer | First flash | Later flashes | Notes |
| --- | --- | --- | --- |
| **PICkit 5** (PG164150) | Yes | Yes | Microchip's current model. Recommended |
| PICkit 4 (PG164140) | Yes | Yes | Discontinued, but works if you already have one |
| MPLAB Snap (PG164100) | **No** | Yes | No high voltage on MCLR. It works once our firmware is in, because it turns LVP on |
| PICkit 3 and clones | Usually | Usually | Old. Support in current MPLAB releases varies, and clones are hit or miss |

No special cable is needed. The ATU's 5-pin **PROG** header uses the same pin order as the
first 5 pins of a PICkit, so 5 female-to-female jumpers will do. If the header pads are bare,
solder in a 5-pin 0.1" strip.

| ATU PROG pin | Signal | PICkit pin |
| --- | --- | --- |
| 1 | MCLR | 1 (marked with ▲) |
| 2 | +5V | 2 (VDD, sense only) |
| 3 | GND | 3 |
| 4 | DAT (RB7) | 4 (PGD) |
| 5 | CLK (RB6) | 5 (PGC) |

## Before the first flash

1. **Power the ATU from its own 12 V supply.** Do not let the PICkit power it, because the
   relays draw far more than the PICkit can supply. In MPLAB, set "Power target from tool" to off.
2. **Disconnect the ESP32 link.** It uses the same RB6 and RB7 pins. The interface board has a
   pass-through PROG header, so the PICkit plugs in there instead.
3. **Back up the original.** In MPLAB IPE, choose **Read** and then **Export → Hex**. Code
   protection is off in 3.2 (configuration word 1 = `0x3FC4`), so this saves both the program
   and the EEPROM. The EEPROM holds your board's settings and calibration. Keep the file. Flashing
   it back restores stock exactly.

## Flashing

- From VS Code: the MPLAB extension's **Program** action, once the XC8 project exists (step 2).
- Or MPLAB IPE: select device PIC16F1938 and your tool, then **Browse** to the hex file and
  click **Program**.

Our firmware keeps the original EEPROM layout, so settings in cells 0 to 0x35 carry over. Set
"Preserve EEPROM" in IPE if you want them kept.
