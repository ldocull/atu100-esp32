# WR9R ESP32-ATU100 enclosure: generates a native, editable FreeCAD Part
# Design model (freecad/out/atu100_case.FCStd).
#
# Run once (or again to start over):
#   "C:\Program Files\FreeCAD 26.3\bin\FreeCADCmd.exe" freecad\make_partdesign.py
#
# After that, edit atu100_case.FCStd in FreeCAD like any model:
#   - Params (spreadsheet): every dimension by name. Change a value,
#     press Recompute (Ctrl+R), and the sketches, pads and pockets follow.
#   - Base and Lid (Part Design bodies): feature trees of sketches, pads and
#     pockets. Sketch dimensions are bound to Params (shown with an "f(x)").
#     Clear a binding (right-click the dimension > Expression > delete) to
#     drag or type it freely in the sketch.
#   - Labels are ShapeString objects: edit their String in the properties.
#   - Reference (group): the two boards, OLED and shield plate, positioned
#     from Params, for a fit check. Not for printing.
#   - Export for printing: select Base (or Lid) > File > Export > STL.
#     Print the lid outside face down (flip it in the slicer).
#
# This script never overwrites an existing atu100_case.FCStd (it may hold
# your edits): delete the file, or set ATU_CASE_OVERWRITE=1, to start over.
# The first build also writes out/base.stl and out/lid.stl.

import os
import re
import FreeCAD as App
import Part
import Sketcher
from FreeCAD import Vector as V, Placement, Rotation

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
IF_STEP = os.path.join(HERE, "..", "kicad", "ESP32_Interface", "ESP32_Interface.step")
FONT = "C:/Windows/Fonts/arialbd.ttf"

# ----------------------------------------------------------------- parameters
# (alias, value or formula, note). Formulas use other aliases.
# "from the interior left" = X measured from the inside of the left wall
# (looking at the front panel); Z heights are above the floor's top face.
PARAMS = [
    ("Shell", None, None),
    ("WALL", 2.5, "side wall thickness"),
    ("FLOOR", 2.5, "floor thickness"),
    ("LID_T", 2.5, "lid plate thickness"),
    ("CLEAR", 0.3, "fit clearance (lid lip)"),
    ("IN_H", 34.0, "inside height, floor top to lid underside"),
    ("END_MARGIN", 9.0, "left/right room beside the ATU board (lid bosses)"),
    ("FRONT_ZONE", 20.0, "clear depth behind the front panel (buttons, OLED)"),
    ("GAP", 12.0, "between the two boards (shield)"),
    ("REAR_MARGIN", 4.0, "behind the ATU board"),
    ("Boards", None, None),
    ("ATU_L", 120.0, "ATU-100 board, across"),
    ("ATU_W", 62.0, "ATU-100 board, front to back"),
    ("ATU_HOLE_IN", 5.0, "ATU mounting holes in from each edge"),
    ("ATU_PARTS_H", 22.0, "(measure) tallest ATU part above its board"),
    ("PCB_T", 1.6, "board thickness"),
    ("IF_L", 80.01, "interface board, across"),
    ("IF_W", 70.0, "interface board, front to back"),
    ("IF_OVERHANG", 3.03, "DevKitC antenna past the board's right edge"),
    ("IF_HX1", 5.549, "interface hole X from the board's left edge"),
    ("IF_HX2", 74.129, "interface hole X from the board's left edge"),
    ("IF_HY1", 4.445, "interface hole Y from the board's front edge"),
    ("IF_HY2", 65.439, "interface hole Y from the board's front edge"),
    ("STANDOFF_H", 6.0, "board underside above the floor"),
    ("STANDOFF_D", 7.0, "standoff diameter"),
    ("SCREW_HOLE", 2.6, "M3 self-tapping (4.0 for heat-set inserts)"),
    ("Shield", None, None),
    ("SHIELD_T", 1.0, "shield plate thickness"),
    ("RAIL_T", 1.5, "rail thickness"),
    ("RAIL_DEPTH", 3.0, "rail depth from the wall"),
    ("NOTCH_L", 24.0, "cable notch in the plate, length"),
    ("NOTCH_H", 10.0, "cable notch, height"),
    ("Lid", None, None),
    ("LIP_H", 4.0, "lid lip depth"),
    ("LIP_T", 1.6, "lid lip thickness"),
    ("LID_SCREW", 3.4, "M3 clearance"),
    ("BOSS_D", 7.0, "lid screw boss diameter"),
    ("BOSS_Y1", 10.0, "front bosses, from the interior front"),
    ("BOSS_BACK", 10.0, "rear bosses, from the interior back"),
    ("BOSS_SCREW_L", 12.0, "screw hole depth in the bosses"),
    ("VENT_L", 45.0, "vent slot length"),
    ("VENT_W", 2.5, "vent slot width"),
    ("VENT_PITCH", 6.0, "vent slot spacing"),
    ("VENT_N", 8, "vent slots per column"),
    ("VENT_GAP", 10.0, "between the two vent columns"),
    ("Front panel", None, None),
    ("PANEL_Z", 15.0, "OLED and button centre line height"),
    ("OLED_X", 28.0, "OLED centre, from the interior left"),
    ("OLED_WIN_W", 25.0, "OLED window width"),
    ("OLED_WIN_H", 14.0, "OLED window height"),
    ("OLED_WIN_DZ", 1.0, "(measure) window centre above the module centre"),
    ("OLED_PITCH_X", 23.3, "(measure) OLED mounting holes, across"),
    ("OLED_PITCH_Z", 23.8, "(measure) OLED mounting holes, up"),
    ("OLED_HOLE_D", 1.8, "M2 self-tapping"),
    ("OLED_POST_D", 4.5, "OLED post diameter"),
    ("OLED_GLASS_T", 1.6, "post height: glass + tape"),
    ("BUTTON_D", 7.2, "(measure) button hole"),
    ("BTN1_X", 70.0, "TUNE, from the interior left"),
    ("BTN2_X", 92.0, "BYP"),
    ("BTN3_X", 114.0, "AUTO"),
    ("Rear panel", None, None),
    ("RF_Z", 17.0, "SO-239 / jack / stud centre height"),
    ("SO239_HOLE", 16.0, "SO-239 body hole (5/8 in)"),
    ("SO239_PITCH", 18.3, "SO-239 screw spacing"),
    ("SO239_SCREW_D", 3.2, "SO-239 screw holes"),
    ("SO239_1_X", 25.0, "TX, from the interior left (seen from the front)"),
    ("SO239_2_X", 113.0, "ANT"),
    ("DC_D", 8.0, "(measure) DC jack hole"),
    ("DC_X", 62.0, "DC jack, from the interior left"),
    ("GND_D", 5.0, "ground stud hole"),
    ("GND_X", 90.0, "ground stud, from the interior left"),
    ("Labels", None, None),
    ("LABEL_SIZE", 4.0, "panel label text height"),
    ("TITLE_SIZE", 6.0, "lid title text height"),
    ("ENGRAVE", 0.6, "engraving depth"),
    ("Derived (formulas)", None, None),
    ("IN_L", "=END_MARGIN * 2 + ATU_L", "inside, across"),
    ("IN_W", "=FRONT_ZONE + IF_W + GAP + ATU_W + REAR_MARGIN", "inside, front to back"),
    ("OUT_L", "=IN_L + 2 * WALL", "outside, across"),
    ("OUT_W", "=IN_W + 2 * WALL", "outside, front to back"),
    ("OUT_H", "=FLOOR + IN_H", "base height"),
    ("ATU_X0", "=WALL + END_MARGIN", "ATU board left edge"),
    ("ATU_Y0", "=WALL + IN_W - REAR_MARGIN - ATU_W", "ATU board front edge"),
    ("IF_X0", "=WALL + IN_L - END_MARGIN - IF_L - IF_OVERHANG", "interface board left edge"),
    ("IF_Y0", "=WALL + FRONT_ZONE", "interface board front edge"),
    ("BOARD_Z", "=FLOOR + STANDOFF_H", "board underside height (absolute)"),
    ("SHIELD_Y", "=IF_Y0 + IF_W + GAP / 2", "shield plate centre"),
    ("NOTCH_X", "=IF_X0 + 5", "notch centre (over J1/J2)"),
    ("BOSS_X1", "=WALL + BOSS_D / 2 - 1", "left boss centre"),
    ("BOSS_X2", "=OUT_L - WALL - BOSS_D / 2 + 1", "right boss centre"),
    ("BOSS_YA", "=WALL + BOSS_Y1", "front boss centre"),
    ("BOSS_YB", "=OUT_W - WALL - BOSS_BACK", "rear boss centre"),
]

VALUES = {}
ORDER = []

def compute_values():
    env = {}
    for alias, v, _ in PARAMS:
        if v is None:
            continue
        if isinstance(v, str):
            env[alias] = eval(v[1:], {}, dict(env))
        else:
            env[alias] = float(v)
    VALUES.update(env)

def ev(expr):
    """Numeric value of an expression written with aliases."""
    return float(eval(expr, {}, dict(VALUES)))

def fc(expr):
    """The same expression for FreeCAD: aliases become Params.<alias>."""
    return re.sub(r"\b([A-Z][A-Z0-9_]*)\b", lambda m: "Params." + m.group(1) if m.group(1) in VALUES else m.group(1), expr)

# ----------------------------------------------------------------- sketch helpers
class Sk:
    """A sketch with dimensions bound to Params."""

    def __init__(self, body, name, plane, offset_expr="0"):
        self.sk = body.newObject("Sketcher::SketchObject", name)
        origin_plane = [f for f in body.Origin.OriginFeatures if f.Role == plane][0]
        self.sk.AttachmentSupport = [(origin_plane, "")]
        self.sk.MapMode = "FlatFace"
        self.sk.AttachmentOffset = Placement(V(0, 0, ev(offset_expr)), Rotation())
        if offset_expr != "0":
            self.sk.setExpression(".AttachmentOffset.Base.z", fc(offset_expr))
        self.binds = []

    def _dist(self, kind, g, pos, value_expr, name):
        c = self.sk.addConstraint(Sketcher.Constraint(kind, -1, 1, g, pos, ev(value_expr)))
        self.sk.renameConstraint(c, name)
        self.binds.append((name, value_expr))

    def rect(self, name, x, y, w, h):
        """Rectangle with its lower-left corner at (x, y) in sketch coordinates."""
        X, Y, W, H = ev(x), ev(y), ev(w), ev(h)
        p = [V(X, Y, 0), V(X + W, Y, 0), V(X + W, Y + H, 0), V(X, Y + H, 0)]
        g0 = self.sk.addGeometry([Part.LineSegment(p[i], p[(i + 1) % 4]) for i in range(4)], False)
        g = list(g0) if isinstance(g0, (list, tuple)) else list(range(g0, g0 + 4))
        cons = [Sketcher.Constraint("Coincident", g[i], 2, g[(i + 1) % 4], 1) for i in range(4)]
        cons += [Sketcher.Constraint("Horizontal", g[0]), Sketcher.Constraint("Horizontal", g[2]),
                 Sketcher.Constraint("Vertical", g[1]), Sketcher.Constraint("Vertical", g[3])]
        self.sk.addConstraint(cons)
        self._dist("DistanceX", g[0], 1, x, name + "_x")
        self._dist("DistanceY", g[0], 1, y, name + "_y")
        c = self.sk.addConstraint(Sketcher.Constraint("DistanceX", g[0], 1, g[0], 2, W))
        self.sk.renameConstraint(c, name + "_w")
        self.binds.append((name + "_w", w))
        c = self.sk.addConstraint(Sketcher.Constraint("DistanceY", g[1], 1, g[1], 2, H))
        self.sk.renameConstraint(c, name + "_h")
        self.binds.append((name + "_h", h))

    def circle(self, name, x, y, d):
        g = self.sk.addGeometry(Part.Circle(V(ev(x), ev(y), 0), V(0, 0, 1), ev(d) / 2), False)
        c = self.sk.addConstraint(Sketcher.Constraint("Diameter", g, ev(d)))
        self.sk.renameConstraint(c, name + "_d")
        self.binds.append((name + "_d", d))
        self._dist("DistanceX", g, 3, x, name + "_x")
        self._dist("DistanceY", g, 3, y, name + "_y")

    def bind(self):
        for n, e in self.binds:
            self.sk.setExpression(f".Constraints.{n}", fc(e))
        return self.sk

def pad(body, name, sk, length, reversed_=False, midplane=False):
    f = body.newObject("PartDesign::Pad", name)
    f.Profile = sk
    f.Length = ev(length)
    f.setExpression("Length", fc(length))
    f.Reversed = reversed_
    f.Midplane = midplane
    sk.Visibility = False
    return f

def pocket(body, name, prof, length=None, through=False, midplane=False, reversed_=False):
    f = body.newObject("PartDesign::Pocket", name)
    f.Profile = prof
    if through:
        f.Type = "ThroughAll"
    else:
        f.Length = ev(length)
        f.setExpression("Length", fc(length))
    f.Midplane = midplane
    f.Reversed = reversed_
    prof.Visibility = False
    return f

# Sketch planes: XY sketches are global (x, y); XZ sketches are global
# (x, z) with the normal pointing -Y, so an offset of -Y0 puts one at y = Y0.

# ----------------------------------------------------------------- base
def build_base(doc):
    body = doc.addObject("PartDesign::Body", "Base")

    s = Sk(body, "SkOuter", "XY_Plane")
    s.rect("outer", "0", "0", "OUT_L", "OUT_W")
    pad(body, "Shell", s.bind(), "OUT_H")

    s = Sk(body, "SkCavity", "XY_Plane", "OUT_H")
    s.rect("cavity", "WALL", "WALL", "IN_L", "IN_W")
    pocket(body, "Cavity", s.bind(), "IN_H")

    s = Sk(body, "SkStandoffs", "XY_Plane", "FLOOR")
    for i, (hx, hy) in enumerate([("ATU_HOLE_IN", "ATU_HOLE_IN"), ("ATU_L - ATU_HOLE_IN", "ATU_HOLE_IN"),
                                  ("ATU_HOLE_IN", "ATU_W - ATU_HOLE_IN"), ("ATU_L - ATU_HOLE_IN", "ATU_W - ATU_HOLE_IN")]):
        s.circle(f"atu{i+1}", f"ATU_X0 + {hx}", f"ATU_Y0 + {hy}", "STANDOFF_D")
    for i, (hx, hy) in enumerate([("IF_HX1", "IF_HY1"), ("IF_HX2", "IF_HY1"), ("IF_HX1", "IF_HY2"), ("IF_HX2", "IF_HY2")]):
        s.circle(f"if{i+1}", f"IF_X0 + {hx}", f"IF_Y0 + {hy}", "STANDOFF_D")
    sk_standoffs = s.bind()
    pad(body, "Standoffs", sk_standoffs, "STANDOFF_H")

    s = Sk(body, "SkBosses", "XY_Plane", "FLOOR")
    for i, (bx, by) in enumerate([("BOSS_X1", "BOSS_YA"), ("BOSS_X2", "BOSS_YA"), ("BOSS_X1", "BOSS_YB"), ("BOSS_X2", "BOSS_YB")]):
        s.circle(f"boss{i+1}", bx, by, "BOSS_D")
    pad(body, "Bosses", s.bind(), "IN_H")

    s = Sk(body, "SkRails", "XY_Plane", "FLOOR")
    lo = "SHIELD_Y - SHIELD_T / 2 - CLEAR / 2 - RAIL_T"
    hi = "SHIELD_Y + SHIELD_T / 2 + CLEAR / 2"
    for side, y in (("front", lo), ("back", hi)):
        s.rect(f"rail_l_{side}", "WALL - 0.5", y, "RAIL_DEPTH + 0.5", "RAIL_T")
        s.rect(f"rail_r_{side}", "OUT_L - WALL - RAIL_DEPTH", y, "RAIL_DEPTH + 0.5", "RAIL_T")
    pad(body, "ShieldRails", s.bind(), "IN_H")

    s = Sk(body, "SkFloorRails", "XY_Plane", "FLOOR")
    s.rect("floor_front", "WALL", lo, "IN_L", "RAIL_T")
    s.rect("floor_back", "WALL", hi, "IN_L", "RAIL_T")
    pad(body, "FloorRails", s.bind(), "2")

    s = Sk(body, "SkStandoffHoles", "XY_Plane", "BOARD_Z")
    for i, (hx, hy) in enumerate([("ATU_HOLE_IN", "ATU_HOLE_IN"), ("ATU_L - ATU_HOLE_IN", "ATU_HOLE_IN"),
                                  ("ATU_HOLE_IN", "ATU_W - ATU_HOLE_IN"), ("ATU_L - ATU_HOLE_IN", "ATU_W - ATU_HOLE_IN")]):
        s.circle(f"atu{i+1}", f"ATU_X0 + {hx}", f"ATU_Y0 + {hy}", "SCREW_HOLE")
    for i, (hx, hy) in enumerate([("IF_HX1", "IF_HY1"), ("IF_HX2", "IF_HY1"), ("IF_HX1", "IF_HY2"), ("IF_HX2", "IF_HY2")]):
        s.circle(f"if{i+1}", f"IF_X0 + {hx}", f"IF_Y0 + {hy}", "SCREW_HOLE")
    pocket(body, "StandoffHoles", s.bind(), "STANDOFF_H - 1")

    s = Sk(body, "SkBossHoles", "XY_Plane", "OUT_H")
    for i, (bx, by) in enumerate([("BOSS_X1", "BOSS_YA"), ("BOSS_X2", "BOSS_YA"), ("BOSS_X1", "BOSS_YB"), ("BOSS_X2", "BOSS_YB")]):
        s.circle(f"hole{i+1}", bx, by, "SCREW_HOLE")
    pocket(body, "BossHoles", s.bind(), "BOSS_SCREW_L")

    # OLED posts on the inside of the front wall (XZ sketch at the post middle)
    s = Sk(body, "SkOledPosts", "XZ_Plane", "-(WALL + OLED_GLASS_T / 2)")
    for i, (sx, sz) in enumerate([("-", "-"), ("+", "-"), ("-", "+"), ("+", "+")]):
        s.circle(f"post{i+1}", f"WALL + OLED_X {sx} OLED_PITCH_X / 2", f"FLOOR + PANEL_Z {sz} OLED_PITCH_Z / 2", "OLED_POST_D")
    pad(body, "OledPosts", s.bind(), "OLED_GLASS_T + 0.2", midplane=True)

    # Front panel cut-outs (XZ sketch on the front face, cut both ways)
    s = Sk(body, "SkFrontPanel", "XZ_Plane", "0")
    s.rect("oled_window", "WALL + OLED_X - OLED_WIN_W / 2", "FLOOR + PANEL_Z + OLED_WIN_DZ - OLED_WIN_H / 2", "OLED_WIN_W", "OLED_WIN_H")
    for i, b in enumerate(["BTN1_X", "BTN2_X", "BTN3_X"]):
        s.circle(f"button{i+1}", f"WALL + {b}", "FLOOR + PANEL_Z", "BUTTON_D")
    for i, (sx, sz) in enumerate([("-", "-"), ("+", "-"), ("-", "+"), ("+", "+")]):
        s.circle(f"oled_hole{i+1}", f"WALL + OLED_X {sx} OLED_PITCH_X / 2", f"FLOOR + PANEL_Z {sz} OLED_PITCH_Z / 2", "OLED_HOLE_D")
    pocket(body, "FrontPanel", s.bind(), "2 * (WALL + OLED_GLASS_T)", midplane=True)

    # Rear panel cut-outs (XZ sketch on the rear face)
    s = Sk(body, "SkRearPanel", "XZ_Plane", "-OUT_W")
    for n, x in (("tx", "SO239_1_X"), ("ant", "SO239_2_X")):
        s.circle(n, f"WALL + {x}", "FLOOR + RF_Z", "SO239_HOLE")
        for j, (dx, dz) in enumerate([("-", "-"), ("+", "-"), ("-", "+"), ("+", "+")]):
            s.circle(f"{n}_screw{j+1}", f"WALL + {x} {dx} SO239_PITCH / 2", f"FLOOR + RF_Z {dz} SO239_PITCH / 2", "SO239_SCREW_D")
    s.circle("dc_jack", "WALL + DC_X", "FLOOR + RF_Z", "DC_D")
    s.circle("gnd_stud", "WALL + GND_X", "FLOOR + RF_Z", "GND_D")
    pocket(body, "RearPanel", s.bind(), "2 * WALL + 0.2", midplane=True)
    return body

# ----------------------------------------------------------------- lid
def build_lid(doc):
    body = doc.addObject("PartDesign::Body", "Lid")

    s = Sk(body, "SkLidPlate", "XY_Plane", "OUT_H")
    s.rect("plate", "0", "0", "OUT_L", "OUT_W")
    pad(body, "Plate", s.bind(), "LID_T")

    s = Sk(body, "SkLip", "XY_Plane", "OUT_H")
    s.rect("lip_outer", "WALL + CLEAR", "WALL + CLEAR", "IN_L - 2 * CLEAR", "IN_W - 2 * CLEAR")
    s.rect("lip_inner", "WALL + CLEAR + LIP_T", "WALL + CLEAR + LIP_T", "IN_L - 2 * (CLEAR + LIP_T)", "IN_W - 2 * (CLEAR + LIP_T)")
    pad(body, "Lip", s.bind(), "LIP_H", reversed_=True)

    s = Sk(body, "SkLipClearance", "XY_Plane", "OUT_H")
    for i, (bx, by) in enumerate([("BOSS_X1", "BOSS_YA"), ("BOSS_X2", "BOSS_YA"), ("BOSS_X1", "BOSS_YB"), ("BOSS_X2", "BOSS_YB")]):
        s.circle(f"boss{i+1}", bx, by, "BOSS_D + 2 * CLEAR + 0.4")
    s.rect("rails", "WALL - 1", "SHIELD_Y - 4", "IN_L + 2", "8")
    pocket(body, "LipClearance", s.bind(), "LIP_H + 0.5")

    s = Sk(body, "SkLidScrews", "XY_Plane", "OUT_H + LID_T")
    for i, (bx, by) in enumerate([("BOSS_X1", "BOSS_YA"), ("BOSS_X2", "BOSS_YA"), ("BOSS_X1", "BOSS_YB"), ("BOSS_X2", "BOSS_YB")]):
        s.circle(f"screw{i+1}", bx, by, "LID_SCREW")
    pocket(body, "LidScrews", s.bind(), through=True)

    s = Sk(body, "SkVent", "XY_Plane", "OUT_H + LID_T")
    s.rect("vent_left", "ATU_X0 + 10", "ATU_Y0 + 5", "VENT_L", "VENT_W")
    s.rect("vent_right", "ATU_X0 + 10 + VENT_L + VENT_GAP", "ATU_Y0 + 5", "VENT_L", "VENT_W")
    vent = pocket(body, "Vent", s.bind(), through=True)
    lp = body.newObject("PartDesign::LinearPattern", "VentPattern")
    lp.Originals = [vent]
    lp.Direction = (s.sk, ["V_Axis"])
    lp.Length = ev("(VENT_N - 1) * VENT_PITCH")
    lp.setExpression("Length", fc("(VENT_N - 1) * VENT_PITCH"))
    lp.Occurrences = int(VALUES["VENT_N"])
    lp.setExpression("Occurrences", fc("VENT_N"))
    body.Tip = lp
    return body

# ----------------------------------------------------------------- labels
def add_labels(doc, base, lid):
    """Engraved text: ShapeStrings pocketed into the bodies (edit String to change)."""
    try:
        import Draft
    except Exception as e:
        print("labels skipped (Draft not available):", e)
        return

    def label(body, name, text, size, place, xyz_exprs, rot):
        ss = Draft.make_shapestring(text, FONT, ev(size))
        ss.Label = name
        ss.Justification = "Middle-Center"
        ss.setExpression("Size", fc(size))
        ss.Placement = Placement(V(*[ev(e) for e in xyz_exprs]), rot)
        for axis, e in zip("xyz", xyz_exprs):
            ss.setExpression(f".Placement.Base.{axis}", fc(e))
        body.addObject(ss)
        p = body.newObject("PartDesign::Pocket", name + "Engrave")
        p.Profile = ss
        p.Length = ev("ENGRAVE")
        p.setExpression("Length", fc("ENGRAVE"))
        ss.Visibility = False
        return p

    front = Rotation(V(1, 0, 0), 90)                     # text in XZ, facing -Y (out of the front)
    rear = Rotation(V(0, 0, 1), 180).multiply(front)     # facing +Y, reads from behind
    for b, text in (("BTN1_X", "TUNE"), ("BTN2_X", "BYP"), ("BTN3_X", "AUTO")):
        label(base, "Label" + text, text, "LABEL_SIZE", None,
              (f"WALL + {b}", "0", "FLOOR + PANEL_Z + BUTTON_D / 2 + 4.5"), front)
    for x, text in (("SO239_1_X", "TX"), ("SO239_2_X", "ANT"), ("GND_X", "GND"), ("DC_X", "12V")):
        label(base, "Label" + text, text, "LABEL_SIZE", None,
              (f"WALL + {x}", "OUT_W", "FLOOR + RF_Z - 15"), rear)
    label(lid, "LabelTitle", "WR9R ESP32-ATU100", "TITLE_SIZE", None,
          ("OUT_L / 2", "IF_Y0 + IF_W / 2", "OUT_H + LID_T"), Rotation())

# ----------------------------------------------------------------- reference parts
def add_reference(doc):
    grp = doc.addObject("App::DocumentObjectGroup", "Reference")

    def pbox(name, l, w, h, x, y, z):
        b = doc.addObject("Part::Box", name)
        for prop, e in (("Length", l), ("Width", w), ("Height", h)):
            setattr(b, prop, ev(e))
            b.setExpression(prop, fc(e))
        b.Placement = Placement(V(ev(x), ev(y), ev(z)), Rotation())
        for axis, e in zip("xyz", (x, y, z)):
            b.setExpression(f".Placement.Base.{axis}", fc(e))
        grp.addObject(b)
        return b

    pbox("ATU_board", "ATU_L", "ATU_W", "PCB_T", "ATU_X0", "ATU_Y0", "BOARD_Z")
    pbox("ATU_parts_envelope", "ATU_L - 16", "ATU_W - 16", "ATU_PARTS_H", "ATU_X0 + 8", "ATU_Y0 + 8", "BOARD_Z + PCB_T")
    pbox("ShieldPlate", "IN_L - 0.4", "SHIELD_T", "IN_H - 1", "WALL + 0.2", "SHIELD_Y - SHIELD_T / 2", "FLOOR + 0.2")
    pbox("OLED_glass", "26", "1.4", "19", "WALL + OLED_X - 13", "WALL", "FLOOR + PANEL_Z - 9.5")
    pbox("OLED_pcb", "27.3", "1.2", "27.8", "WALL + OLED_X - 13.65", "WALL + OLED_GLASS_T", "FLOOR + PANEL_Z - 13.9")
    if os.path.exists(IF_STEP):
        sh = Part.Shape()
        sh.read(IF_STEP)
        o = doc.addObject("Part::Feature", "ESP32_Interface")
        o.Shape = sh
        # The STEP is in KiCad coordinates (Y negated); turn it 180 degrees and
        # move its board edge (63.501, -55.8) to the interface board position.
        o.Placement = Placement(V(ev("IF_X0") + 143.51, ev("IF_Y0") - 55.8, ev("BOARD_Z")), Rotation(V(0, 0, 1), 180))
        o.setExpression(".Placement.Base.x", fc("IF_X0 + 143.51"))
        o.setExpression(".Placement.Base.y", fc("IF_Y0 - 55.8"))
        o.setExpression(".Placement.Base.z", fc("BOARD_Z"))
        grp.addObject(o)
    else:
        print("interface STEP not found:", IF_STEP)
    return grp

# ----------------------------------------------------------------- build
def build():
    compute_values()
    doc = App.newDocument("atu100_case")
    sheet = doc.addObject("Spreadsheet::Sheet", "Params")
    sheet.set("A1", "Name")
    sheet.set("B1", "Value")
    sheet.set("C1", "Notes")
    row = 2
    for alias, v, note in PARAMS:
        if v is None:
            sheet.set(f"A{row}", alias.upper())
            row += 1
            continue
        sheet.set(f"A{row}", alias)
        sheet.set(f"B{row}", v if isinstance(v, str) else (str(int(v)) if alias == "VENT_N" else str(v)))
        sheet.setAlias(f"B{row}", alias)
        sheet.set(f"C{row}", note or "")
        row += 1
    sheet.setColumnWidth("A", 130)
    sheet.setColumnWidth("C", 360)
    doc.recompute()

    base = build_base(doc)
    lid = build_lid(doc)
    add_labels(doc, base, lid)
    add_reference(doc)
    doc.recompute()
    return doc

def export_stls(doc):
    """base.stl as built; lid.stl turned outside face down for printing."""
    import Mesh
    base = doc.getObject("Base").Shape.copy()
    lid = doc.getObject("Lid").Shape.copy()
    bb = lid.BoundBox
    lid.rotate(bb.Center, V(1, 0, 0), 180)
    lid.translate(V(0, 0, -lid.BoundBox.ZMin))
    for name, shape in (("base", base), ("lid", lid)):
        Mesh.Mesh(shape.tessellate(0.05)).write(os.path.join(OUT, name + ".stl"))


path = os.path.join(OUT, "atu100_case.FCStd")
if os.path.exists(path) and os.environ.get("ATU_CASE_OVERWRITE") != "1":
    # Never replace a model that may have been edited by hand.
    print("not rebuilding:", path, "already exists. It may hold your own edits.")
    print("To start over from this script, delete it (or set ATU_CASE_OVERWRITE=1).")
else:
    doc = build()
    bad = [o.Name for o in doc.Objects if "Invalid" in o.State or "Error" in str(o.State)]
    print("objects with errors:", bad or "none")
    for n in ("Base", "Lid"):
        b = doc.getObject(n)
        print(n, "volume", round(b.Shape.Volume, 1), "bbox", b.Shape.BoundBox)
    os.makedirs(OUT, exist_ok=True)
    export_stls(doc)
    doc.saveAs(path)
    print("saved", path, "and base.stl / lid.stl")
