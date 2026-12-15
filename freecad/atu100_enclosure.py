# WR9R ESP32-ATU100 enclosure: FreeCAD script (parametric).
#
# Holds the N7DDC ATU-100 EXT 7x7 board, the ESP32 interface board, a 0.96"
# SSD1306 OLED and three panel buttons (Tune, Bypass, Auto), with rails for
# a metal shield plate between the RF board and the ESP32.
#
# Run it either way:
#   - FreeCAD GUI: Macro > Macros... > (this file) > Execute
#   - headless:    "C:\Program Files\FreeCAD 26.3\bin\FreeCADCmd.exe" atu100_enclosure.py
# It writes into ./out next to this file:
#   atu100_enclosure.FCStd  base, lid, shield plate and both boards for a fit check
#   base.stl, lid.stl       for the slicer (print the base open side up, the lid
#                           outside face down)
#   atu100_enclosure.step   everything, for editing elsewhere
#
# Layout (X across the front panel, Y front to back): the ESP32 interface
# board sits behind the front panel, parallel to the ATU board at the rear,
# with a shield plate between them. The DevKitC antenna end faces the right
# side wall. Front: OLED + 3 buttons, with room behind them for the button
# bodies. Rear: TX and ANT SO-239s with the DC jack and ground stud between.
# Lid: four screws into the side walls, vent slots over the RF board.
#
# MEASURE BEFORE PRINTING the values marked (measure): they come from
# datasheets and typical modules, not from your parts.

import os
import FreeCAD as App
import Part
from FreeCAD import Vector as V

# ----------------------------------------------------------------- parameters
WALL = 2.5            # side walls
FLOOR = 2.5           # base floor
LID_T = 2.5           # lid plate
CLEAR = 0.3           # fit clearance for lips and slots

# ATU-100 EXT board (from the N7DDC gerbers)
ATU_L, ATU_W = 120.0, 62.0
ATU_HOLES = [(5, 5), (5, 57), (115, 57), (115, 5)]     # 3.5 mm holes
ATU_PARTS_H = 22.0    # (measure) tallest part above the board's top face
ATU_PCB_T = 1.6

# ESP32 interface board (KiCad rev1, kicad/ESP32_Interface)
IF_L, IF_W = 80.01, 70.0
IF_OVERHANG = 3.03    # DevKitC antenna end past the board edge
IF_EDGE_X0, IF_EDGE_Y0 = 63.501, 55.8     # KiCad board edge origin
IF_EDGE_X1 = 143.51
IF_HOLES_KICAD = [(69.381, 60.245), (69.381, 121.239), (137.961, 121.239), (137.961, 60.245)]
IF_STEP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "kicad", "ESP32_Interface", "ESP32_Interface.step")

STANDOFF_H = 6.0      # board underside above the floor (pins are ~3-4.5 mm)
STANDOFF_D = 7.0
SCREW_HOLE = 2.6      # M3 self-tapping into plastic (4.0 for heat-set inserts)

# Interior
END_MARGIN = 9.0      # left/right: room for the lid-screw bosses
FRONT_ZONE = 20.0     # behind the front panel, for button bodies and the OLED
GAP = 12.0            # between the boards, holds the shield rails
REAR_MARGIN = 4.0
IN_L = END_MARGIN + ATU_L + END_MARGIN                              # X, across
IN_W = FRONT_ZONE + IF_W + GAP + ATU_W + REAR_MARGIN                # Y, front to back
IN_H = 34.0           # floor top to lid underside; >= STANDOFF_H + 1.6 + ATU_PARTS_H + 3

OUT_L, OUT_W, OUT_H = IN_L + 2 * WALL, IN_W + 2 * WALL, FLOOR + IN_H

# Lid
LIP_H, LIP_T = 4.0, 1.6
LID_SCREW = 3.4       # clearance for M3
BOSS_D = 7.0
BOSS_Y = [10.0, IN_W - 10.0]   # along each side wall, from the interior front
BOSS_INSET = BOSS_D / 2 - 1.0  # boss centre in from the side wall's inner face

# Shield plate (aluminium or copper, cut by hand)
SHIELD_T = 1.0
RAIL_T, RAIL_DEPTH = 1.5, 3.0
SHIELD_NOTCH = (24.0, 10.0)    # top notch for the PROG and OLED cables

# Front panel: 0.96" OLED module (measure: modules vary)
OLED_PCB = (27.3, 27.8)
OLED_HOLE_PITCH = (23.3, 23.8)
OLED_HOLE_D = 1.8     # M2 self-tapping
OLED_GLASS_T = 1.6    # glass + tape: the post height so the glass sits on the wall
OLED_WINDOW = (25.0, 14.0)     # active area 21.7 x 10.9, plus margin
OLED_WINDOW_DZ = 1.0  # (measure) active-area centre above the PCB centre
OLED_X = 28.0         # from the interior left
PANEL_Z = 15.0        # height of the OLED/button centre line above the floor top

BUTTON_D = 7.2        # (measure) 7 mm round momentary buttons; 12.2 for 12 mm ones
BUTTON_X = [70.0, 92.0, 114.0]
BUTTON_LABELS = ["TUNE", "BYP", "AUTO"]

# Rear panel
SO239_HOLE = 16.0     # 5/8" for the body
SO239_SCREW_PITCH = 18.3
SO239_SCREW_D = 3.2
SO239_X = [25.0, 113.0]
SO239_LABELS = ["TX", "ANT"]
SO239_Z = 17.0        # above the floor top; the 25.4 mm flange must fit
GND_STUD_D = 5.0
GND_STUD_X = 90.0

DC_JACK_D = 8.0       # (measure) panel-mount 5.5x2.1 jack; many need 11-12 mm
DC_JACK_X = 62.0      # between the SO-239s
DC_JACK_Z = 17.0

LABEL_FONT = "C:/Windows/Fonts/arialbd.ttf"
LABEL_SIZE = 4.0
ENGRAVE = 0.6
TITLE = "WR9R ESP32-ATU100"

# ----------------------------------------------------------------- helpers
def box(x, y, z, l, w, h):
    return Part.makeBox(l, w, h, V(x, y, z))

def cyl(x, y, z, d, h, axis=V(0, 0, 1)):
    return Part.makeCylinder(d / 2, h, V(x, y, z), axis)

# Interior origin in base coordinates
IX, IY, IZ = WALL, WALL, FLOOR

ATU_X0 = IX + END_MARGIN
ATU_Y0 = IY + IN_W - REAR_MARGIN - ATU_W
IF_X0 = IX + IN_L - END_MARGIN - IF_L - IF_OVERHANG   # interface board's left edge (after turning it)
IF_Y0 = IY + FRONT_ZONE
SHIELD_Y = IF_Y0 + IF_W + GAP / 2      # shield plate centre plane
NOTCH_X = IF_X0 + 5.0                  # over J1/J2, where the cables cross

def if_to_box(kx, ky):
    """KiCad interface-board point to box XY, board turned 180 degrees."""
    return IF_X0 + (IF_EDGE_X1 - kx), IF_Y0 + (ky - IF_EDGE_Y0)

def text_solid(text, size, depth):
    try:
        wires = Part.makeWireString(text, LABEL_FONT, size, 0)
    except Exception as e:
        print("labels skipped:", e)
        return None
    faces = []
    for char in wires:
        if not char:
            continue
        faces.append(Part.Face(char, "Part::FaceMakerBullseye"))
    if not faces:
        return None
    sh = Part.makeCompound(faces)
    return sh.extrude(V(0, 0, depth))

def text_width(solid):
    return solid.BoundBox.XLength if solid else 0

def label_on_front(text, cx, cz):
    """Engraving solid on the front face (y = 0), centred at x = cx, z = cz."""
    t = text_solid(text, LABEL_SIZE, ENGRAVE + 0.1)
    if t is None:
        return None
    t.rotate(V(0, 0, 0), V(1, 0, 0), 90)     # text up -> +Z, extrusion -> -Y
    bb = t.BoundBox
    t.translate(V(cx - bb.Center.x, -0.1 - bb.YMin, cz - bb.Center.z))
    return t

def label_on_rear(text, cx, cz):
    t = text_solid(text, LABEL_SIZE, ENGRAVE + 0.1)
    if t is None:
        return None
    t.rotate(V(0, 0, 0), V(1, 0, 0), 90)
    t.rotate(V(0, 0, 0), V(0, 0, 1), 180)    # read correctly from behind
    bb = t.BoundBox
    t.translate(V(cx - bb.Center.x, OUT_W - bb.YMax + 0.1, cz - bb.Center.z))
    return t

# ----------------------------------------------------------------- base
def make_base():
    outer = box(0, 0, 0, OUT_L, OUT_W, OUT_H)
    inner = box(IX, IY, IZ, IN_L, IN_W, IN_H + 1)
    base = outer.cut(inner)

    adds = []
    # ATU standoffs
    for hx, hy in ATU_HOLES:
        adds.append(cyl(ATU_X0 + hx, ATU_Y0 + hy, IZ - 0.1, STANDOFF_D, STANDOFF_H + 0.1))
    # interface standoffs
    for kx, ky in IF_HOLES_KICAD:
        x, y = if_to_box(kx, ky)
        adds.append(cyl(x, y, IZ - 0.1, STANDOFF_D, STANDOFF_H + 0.1))
    # lid bosses on both end walls (half-round pillars, full height)
    for x in (IX + BOSS_INSET, IX + IN_L - BOSS_INSET):
        for by in BOSS_Y:
            adds.append(cyl(x, IY + by, IZ - 0.1, BOSS_D, IN_H + 0.1))
    # shield rails: both side walls and the floor, one pair each side of the plate
    for side in (-1, 1):
        ry = SHIELD_Y + side * (SHIELD_T / 2 + CLEAR / 2) + (0 if side > 0 else -RAIL_T)
        adds.append(box(IX - 0.1, ry, IZ - 0.1, RAIL_DEPTH + 0.1, RAIL_T, IN_H + 0.1))
        adds.append(box(IX + IN_L - RAIL_DEPTH, ry, IZ - 0.1, RAIL_DEPTH + 0.1, RAIL_T, IN_H + 0.1))
        adds.append(box(IX, ry, IZ - 0.1, IN_L, RAIL_T, 2.0))
    # OLED posts on the inside of the front wall
    oled_cx, oled_cz = IX + OLED_X, IZ + PANEL_Z
    for sx in (-1, 1):
        for sz in (-1, 1):
            px = oled_cx + sx * OLED_HOLE_PITCH[0] / 2
            pz = oled_cz + sz * OLED_HOLE_PITCH[1] / 2
            adds.append(cyl(px, IY - 0.1, pz, 4.5, OLED_GLASS_T + 0.1, V(0, 1, 0)))
    for a in adds:
        base = base.fuse(a)

    cuts = []
    # screw holes in standoffs, bosses
    for hx, hy in ATU_HOLES:
        cuts.append(cyl(ATU_X0 + hx, ATU_Y0 + hy, IZ + 1.0, SCREW_HOLE, STANDOFF_H))
    for kx, ky in IF_HOLES_KICAD:
        x, y = if_to_box(kx, ky)
        cuts.append(cyl(x, y, IZ + 1.0, SCREW_HOLE, STANDOFF_H))
    for x in (IX + BOSS_INSET, IX + IN_L - BOSS_INSET):
        for by in BOSS_Y:
            cuts.append(cyl(x, IY + by, OUT_H - 12.0, SCREW_HOLE, 12.1))
    # OLED window and post holes
    cuts.append(box(oled_cx - OLED_WINDOW[0] / 2, -0.1, oled_cz + OLED_WINDOW_DZ - OLED_WINDOW[1] / 2,
                    OLED_WINDOW[0], WALL + 0.2, OLED_WINDOW[1]))
    for sx in (-1, 1):
        for sz in (-1, 1):
            px = oled_cx + sx * OLED_HOLE_PITCH[0] / 2
            pz = oled_cz + sz * OLED_HOLE_PITCH[1] / 2
            cuts.append(cyl(px, IY - 1.0, pz, OLED_HOLE_D, OLED_GLASS_T + 1.2, V(0, 1, 0)))
    # buttons
    for bx in BUTTON_X:
        cuts.append(cyl(IX + bx, -0.1, IZ + PANEL_Z, BUTTON_D, WALL + 0.2, V(0, 1, 0)))
    # rear: SO-239s and ground stud
    for sx in SO239_X:
        cx, cz = IX + sx, IZ + SO239_Z
        cuts.append(cyl(cx, OUT_W - WALL - 0.1, cz, SO239_HOLE, WALL + 0.2, V(0, 1, 0)))
        for dx in (-1, 1):
            for dz in (-1, 1):
                cuts.append(cyl(cx + dx * SO239_SCREW_PITCH / 2, OUT_W - WALL - 0.1, cz + dz * SO239_SCREW_PITCH / 2,
                                SO239_SCREW_D, WALL + 0.2, V(0, 1, 0)))
    cuts.append(cyl(IX + GND_STUD_X, OUT_W - WALL - 0.1, IZ + SO239_Z, GND_STUD_D, WALL + 0.2, V(0, 1, 0)))
    # rear: DC jack
    cuts.append(cyl(IX + DC_JACK_X, OUT_W - WALL - 0.1, IZ + DC_JACK_Z, DC_JACK_D, WALL + 0.2, V(0, 1, 0)))

    # labels
    for bx, lab in zip(BUTTON_X, BUTTON_LABELS):
        t = label_on_front(lab, IX + bx, IZ + PANEL_Z + BUTTON_D / 2 + 4.5)
        if t:
            cuts.append(t)
    for sx, lab in zip(SO239_X, SO239_LABELS):
        t = label_on_rear(lab, IX + sx, IZ + SO239_Z - 15.0)
        if t:
            cuts.append(t)
    for lab, x in (("GND", GND_STUD_X), ("12V", DC_JACK_X)):
        t = label_on_rear(lab, IX + x, IZ + SO239_Z - 15.0)
        if t:
            cuts.append(t)

    for c in cuts:
        base = base.cut(c)
    return base.removeSplitter()

# ----------------------------------------------------------------- lid
def make_lid():
    """Built in place on top of the base (z = OUT_H up)."""
    lid = box(0, 0, OUT_H, OUT_L, OUT_W, LID_T)
    lip_out = box(IX + CLEAR, IY + CLEAR, OUT_H - LIP_H, IN_L - 2 * CLEAR, IN_W - 2 * CLEAR, LIP_H + 0.1)
    lip_in = box(IX + CLEAR + LIP_T, IY + CLEAR + LIP_T, OUT_H - LIP_H - 0.1,
                 IN_L - 2 * (CLEAR + LIP_T), IN_W - 2 * (CLEAR + LIP_T), LIP_H + 0.3)
    lip = lip_out.cut(lip_in)
    # clear the lip around the bosses and the shield rails
    for x in (IX + BOSS_INSET, IX + IN_L - BOSS_INSET):
        for by in BOSS_Y:
            lip = lip.cut(cyl(x, IY + by, OUT_H - LIP_H - 1, BOSS_D + 2 * CLEAR + 0.4, LIP_H + 2))
    lip = lip.cut(box(IX - 1, SHIELD_Y - 4.0, OUT_H - LIP_H - 1, IN_L + 2, 8.0, LIP_H + 2))
    lid = lid.fuse(lip)
    # screw holes
    for x in (IX + BOSS_INSET, IX + IN_L - BOSS_INSET):
        for by in BOSS_Y:
            lid = lid.cut(cyl(x, IY + by, OUT_H - 1, LID_SCREW, LID_T + 2))
            lid = lid.cut(Part.makeCone(LID_SCREW / 2, 3.3, 1.7, V(x, IY + by, OUT_H + LID_T - 1.69)))
    # vent slots over the RF board
    slot_l, slot_w, pitch = 45.0, 2.5, 6.0
    n = int((ATU_W - 10) // pitch)
    for col in range(2):
        x0 = ATU_X0 + 10 + col * (slot_l + 10)
        for i in range(n):
            y0 = ATU_Y0 + 5 + i * pitch
            lid = lid.cut(box(x0, y0, OUT_H - 1, slot_l, slot_w, LID_T + 2))
    # title on top, over the ESP32 side
    t = text_solid(TITLE, 6.0, ENGRAVE + 0.1)
    if t:
        bb = t.BoundBox
        t.translate(V(IX + IN_L / 2 - bb.Center.x, IF_Y0 + IF_W / 2 - bb.Center.y, OUT_H + LID_T - ENGRAVE))
        lid = lid.cut(t)
    return lid.removeSplitter()

# ----------------------------------------------------------------- shield and boards (fit check)
def make_shield():
    h = IN_H - 1.0
    p = box(IX + 0.2, SHIELD_Y - SHIELD_T / 2, IZ + 0.2, IN_L - 0.4, SHIELD_T, h)
    nl, nh = SHIELD_NOTCH
    p = p.cut(box(NOTCH_X - nl / 2, SHIELD_Y - 1, IZ + 0.2 + h - nh, nl, 2, nh + 1))
    return p

def make_atu_dummy():
    z = IZ + STANDOFF_H
    pcb = box(ATU_X0, ATU_Y0, z, ATU_L, ATU_W, ATU_PCB_T)
    for hx, hy in ATU_HOLES:
        pcb = pcb.cut(cyl(ATU_X0 + hx, ATU_Y0 + hy, z - 1, 3.5, 4))
    parts = box(ATU_X0 + 8, ATU_Y0 + 8, z + ATU_PCB_T, ATU_L - 16, ATU_W - 16, ATU_PARTS_H)
    return pcb, parts

def place_interface(doc):
    if not os.path.exists(IF_STEP):
        print("interface STEP not found:", IF_STEP)
        return None
    sh = Part.Shape()
    sh.read(IF_STEP)
    # STEP is KiCad XY with Y negated, board underside at z = 0.
    # Box XY = (IF_X0 + X1 - kx, IF_Y0 + ky - Y0) with ky = -y_step
    sh.rotate(V(0, 0, 0), V(0, 0, 1), 180)      # (x, y) -> (-x, -y)
    sh.translate(V(IF_X0 + IF_EDGE_X1, IF_Y0 - IF_EDGE_Y0, IZ + STANDOFF_H))
    return sh

def make_oled_dummy():
    cx, cz = IX + OLED_X, IZ + PANEL_Z
    glass = box(cx - 13.0, IY, cz - 9.5, 26.0, 1.4, 19.0)
    pcb = box(cx - OLED_PCB[0] / 2, IY + OLED_GLASS_T, cz - OLED_PCB[1] / 2, OLED_PCB[0], 1.2, OLED_PCB[1])
    return glass.fuse(pcb)

# ----------------------------------------------------------------- build
def main():
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
    os.makedirs(out, exist_ok=True)
    doc = App.newDocument("atu100_enclosure")

    base = make_base()
    lid = make_lid()
    objs = {}
    for name, shape in [("Base", base), ("Lid", lid), ("ShieldPlate", make_shield()), ("OLED", make_oled_dummy())]:
        o = doc.addObject("Part::Feature", name)
        o.Shape = shape
        objs[name] = o
    pcb, parts = make_atu_dummy()
    for name, shape in [("ATU_board", pcb), ("ATU_parts_envelope", parts)]:
        o = doc.addObject("Part::Feature", name)
        o.Shape = shape
        objs[name] = o
    ifs = place_interface(doc)
    if ifs is not None:
        o = doc.addObject("Part::Feature", "ESP32_Interface")
        o.Shape = ifs
        objs["ESP32_Interface"] = o
    doc.recompute()

    # colours / transparency in the GUI
    if App.GuiUp:
        import FreeCADGui as Gui
        for n, col, tr in [("Base", (0.25, 0.3, 0.35), 40), ("Lid", (0.25, 0.3, 0.35), 70), ("ShieldPlate", (0.8, 0.5, 0.2), 0),
                           ("ATU_board", (0.1, 0.5, 0.2), 0), ("ATU_parts_envelope", (0.9, 0.9, 0.2), 70), ("OLED", (0.1, 0.1, 0.4), 0)]:
            if n in objs:
                objs[n].ViewObject.ShapeColor = col
                objs[n].ViewObject.Transparency = tr
        Gui.SendMsgToActiveView("ViewFit")

    # lid printed outside face down: flip it for the STL
    lid_print = lid.copy()
    lid_print.rotate(V(0, 0, OUT_H + LID_T / 2), V(1, 0, 0), 180)
    lid_print.translate(V(0, OUT_W, -lid_print.BoundBox.ZMin))
    import Mesh
    for name, shape in [("base", base), ("lid", lid_print)]:
        m = Mesh.Mesh(shape.tessellate(0.05))
        m.write(os.path.join(out, name + ".stl"))
    Part.export([o for o in objs.values()], os.path.join(out, "atu100_enclosure.step"))
    doc.saveAs(os.path.join(out, "atu100_enclosure.FCStd"))

    # simple interference checks
    report = []
    for a in ("ATU_parts_envelope", "ESP32_Interface", "OLED", "ShieldPlate"):
        if a in objs:
            for b in ("Base", "Lid"):
                v = objs[a].Shape.common(objs[b].Shape).Volume
                report.append(f"{a} x {b}: overlap {v:.1f} mm3")
    if "ESP32_Interface" in objs and "ShieldPlate" in objs:
        report.append(f"ESP32_Interface x ShieldPlate: overlap {objs['ESP32_Interface'].Shape.common(objs['ShieldPlate'].Shape).Volume:.1f} mm3")
    print(f"outside {OUT_L:.1f} x {OUT_W:.1f} x {OUT_H + LID_T:.1f} mm (L x W x H with lid)")
    print(f"shield plate {IN_L - 0.4:.1f} x {IN_H - 1.0:.1f} x {SHIELD_T} mm, top notch {SHIELD_NOTCH[0]} x {SHIELD_NOTCH[1]} centred {NOTCH_X - IX - 0.2:.1f} mm from its left end")
    print("\n".join(report))
    print("written to", out)

main()
