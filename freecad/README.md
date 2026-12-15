# Enclosure (FreeCAD)

A 3D-printable box for one tuner: the N7DDC ATU-100 EXT 7x7 board (as sold
assembled), the ESP32 interface board, a 0.96" SSD1306 OLED and three
panel buttons.

- `atu100_enclosure.py`: the whole design as a parametric FreeCAD script.
  Every dimension is a named value at the top.
- `out/`: what it builds:
  - `atu100_enclosure.FCStd`: base, lid, shield plate, OLED, the ATU board
    (board plus a box for its parts' height) and the interface board (from
    `kicad/ESP32_Interface/ESP32_Interface.step`), placed for a fit check;
  - `base.stl`, `lid.stl`: ready for Bambu Studio (lid already flipped,
    outside face down).
  - `atu100_enclosure.step` (git-ignored, 11 MB) is also written.

Rebuild after changing a value:

```powershell
& "C:\Program Files\FreeCAD 26.3\bin\FreeCADCmd.exe" freecad\atu100_enclosure.py
```

or in FreeCAD: Macro > Macros... > `atu100_enclosure.py` > Execute (that
also colours the parts and makes the lid see-through). The script prints any
overlap between the boards and the box: all should be 0.

## Layout

143 × 173 × 39 mm outside with the lid (wide × deep × high). Fits a
180 mm bed, so any Bambu printer including the A1 mini.

- **Front panel:** OLED window and TUNE / BYP / AUTO buttons (7 mm holes,
  labelled). 20 mm clear behind it for the button bodies.
- **Behind that:** the interface board on four M3 standoffs (6 mm), with
  the DevKitC's antenna end towards the right side wall (plastic, so Wi-Fi
  gets out: keep that wall uncoated if you shield the box). Its USB port
  faces inward; USB is for the builder only.
- **Middle:** rails on both side walls and the floor for a metal shield
  plate, 137.6 × 33 × 1 mm aluminium or copper, with a 24 × 10 mm notch
  at the top, centred 50.8 mm from its left end (looking from the front),
  for the PROG and OLED cables. Ground it to the ATU board's ground.
- **Rear:** the ATU-100 board on four M3 standoffs.
- **Rear panel:** TX and ANT SO-239s (16 mm hole, 4 screws on 18.3 mm), with
  the 12 V jack (8 mm hole) and GND stud between them.
- **Lid:** four M3 screws into bosses on the side walls, vent slots over the
  RF board, "WR9R ESP32-ATU100" engraved over the ESP32 side.

## Wiring

| From | To |
|---|---|
| TUNE button | ATU board BUTTON header (RB0) and GND |
| BYP button | ATU board RB1 pad and GND |
| AUTO button | ATU board RB2 pad and GND |
| OLED | interface board J2 (moved from the ATU board's display header) |
| Interface J1 | ATU board PROG header (5 wires, pin 1 = MCLR) |
| DC jack (rear) | interface board 12 V terminal block, and on to the ATU board's 12 V |
| SO-239s | ATU board RF in/out, short coax (RG-316) |

Buttons are active low to ground; the ATU board already has the pull-ups.

## Measure before printing

These come from datasheets or typical parts, not from yours:

- `ATU_PARTS_H` (22 mm): tallest part on the assembled ATU board above its
  top face. The box is 34 mm inside; more than about 25 mm needs `IN_H`
  raised.
- OLED module: `OLED_PCB`, `OLED_HOLE_PITCH`, `OLED_WINDOW_DZ` (where the
  lit area sits on the module); modules differ by a millimetre or two.
- `BUTTON_D` (7.2 mm for common 7 mm momentary buttons; 12.2 for 12 mm).
  Check the buttons' depth behind the panel against the ATU board's parts.
- `DC_JACK_D` (8 mm; many panel jacks need 11-12 mm).
- Where the RF in/out and PROG pads are on your ATU board, to choose which
  SO-239 is TX and which is ANT (`SO239_LABELS`).

## Printing

PETG or ASA rather than PLA: the toroids get warm at 100 W and PLA softens
around 55 °C. Base open side up, no supports needed except optionally
under the SO-239 and OLED holes (they bridge fine at these sizes). 3 walls,
20 % infill.

Plastic gives no shielding. The plate between the boards and short wiring
keep RF from the relays and toroids away from the ESP32; if the ESP32
misbehaves at full power, line the lid's ESP32 half with grounded copper
tape, keeping clear of the antenna end.
