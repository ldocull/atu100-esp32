# ESP32 ↔ PIC serial protocol (draft v0)

- **Link:** software UART on the PIC's display pins. PIC TX = RB6 (SCL), PIC RX = RB7 (SDA).
  9600 baud, 8N1, idle high.
- **Levels:** the PIC TX (5 V) goes through a 10k / 20k divider to ESP32 GPIO16. ESP32 GPIO17
  (3.3 V) connects straight to RB7.
- **Framing:** ASCII lines ending in `\n`. Senders may add `\r`, and receivers ignore it. Maximum
  line length is 64 bytes.
- The PIC answers each command with one line. It may also send `D` and `I` lines on its own at
  any time.

## Commands (ESP32 → PIC)

| Command | Meaning | Reply |
| --- | --- | --- |
| `T` | Start the stock auto-tune. It needs RF, and asserts Tx_req as the Tune button does | `OK`, then `D …` when the tune ends |
| `X` | Cancel a tune in progress | `OK`, then `D …` with the state it stopped at |
| `S <l> <c> <w>` | Set the relays. l and c are 0 to 127, and w is 0 (capacitors on the input side) or 1 (output side). No RF needed | `OK` |
| `R` | Report the current state | `R …` |
| `B 1` / `B 0` | Bypass on or off | `OK` |
| `A 1` / `A 0` | The PIC's own SWR-triggered Auto mode on or off. Saved to EEPROM cell 2, as the button does | `OK` |
| `V` | Firmware version | `I ATU-100 EXT 3.2-esp <n>` |

An unknown or malformed command gets `E <reason>`. A command other than `X`, `R` or `V`
received during a tune gets `E busy`.

## Status fields (in `R` and `D` lines)

Fields are `key=value` pairs, separated by spaces, in any order. Receivers ignore keys they
don't know, so new fields can be added later.

| Key | Value |
| --- | --- |
| `L` | Inductor relay code, 0 to 127 (bit 0 = 0.05 uH … bit 6 = 4.4 uH) |
| `C` | Capacitor relay code, 0 to 127 (bit 0 = 10 pF … bit 6 = 1000 pF) |
| `W` | Capacitor side: 0 = input, 1 = output |
| `F` | Forward detector, mV at the pin |
| `V` | Reverse detector, mV at the pin |
| `P` | Forward power in 0.1 W, or whole watts when P_High (EEPROM 0x30) is set |
| `S` | SWR × 100. 112 means 1.12:1, and 999 means no reading |
| `M` | `A` auto, `M` manual, `B` bypass |

Example: `D L=45 C=12 W=1 P=850 S=112 M=A`

A `D` line is sent after **every** tune, whether it was started by `T`, the Tune button, or the
PIC's Auto mode. The ESP32 learns from all of them.
