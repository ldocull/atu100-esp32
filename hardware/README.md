# Interface board (KiCad 9)

Status: **schematic draft 0.1**. No PCB layout yet.

| File | What |
| --- | --- |
| `kicad/atu100-esp32-interface.kicad_pro` | KiCad project. Open it in KiCad 9 and accept the file-format upgrade |
| `kicad/atu100-esp32-interface.kicad_sch` | Schematic, 1 sheet (A3) |
| `kicad/atu100-esp32-interface.pdf` | Same, as a PDF for viewing on GitHub |
| `bom/atu100-esp32-interface-bom.csv` | BOM with manufacturer part numbers. Search them on DigiKey or Mouser |
| `tools/gen_schematic.py` | The script that drew the first draft. From here on, edit in KiCad |

What's on the board, and why: [docs/hardware.md](../docs/hardware.md).

Notes:

- Every connection in the draft is made with net labels at the pins, so it is correct as drawn
  but not pretty. Rearrange it and draw wires as you like. The netlist was checked with KiCad's
  command-line netlist export.
- The symbols are KiCad's standard libraries, embedded in the file. Footprints are KiCad
  standard ones.
- The BOM part numbers were chosen as common parts stocked by both DigiKey and Mouser. They
  have not been checked for live stock or price.
- J4 and J5 take an ESP32-DevKitC-32E (38-pin). Measure the spacing between its two pin
  rows before placing the sockets on the PCB.
- J3 (PICkit pass-through) is marked do-not-populate. It is there for recovery only.
