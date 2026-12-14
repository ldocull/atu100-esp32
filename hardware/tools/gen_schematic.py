#!/usr/bin/env python3
"""Generates hardware/kicad/atu100-esp32-interface.kicad_sch from the netlist below.

Every pin is tied to its net with a label (or a power symbol) at the pin's end, so the drawing is
correct by construction. The layout is tidy enough to read and is meant to be rearranged in
KiCad. After that, edit the schematic in KiCad, not here: this script is only for the first
version.

Run:  python3 hardware/tools/gen_schematic.py [path to KiCad symbols dir]
Needs the KiCad symbol libraries (default /usr/share/kicad/symbols).
Writes KiCad 7 file format (20230121); KiCad 8 and 9 open it and offer to upgrade it.
"""

import math
import os
import sys
import uuid

SYMDIR = sys.argv[1] if len(sys.argv) > 1 else "/usr/share/kicad/symbols"
HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "kicad", "atu100-esp32-interface.kicad_sch")
PROJECT = "atu100-esp32-interface"

# --------------------------------------------------------------------------------------------
# Tiny s-expression reader / writer
# --------------------------------------------------------------------------------------------

class Q(str):
    """A quoted string atom."""


def parse(text):
    pos = 0
    n = len(text)

    def skip():
        nonlocal pos
        while pos < n and text[pos] in " \t\r\n":
            pos += 1

    def read():
        nonlocal pos
        skip()
        c = text[pos]
        if c == "(":
            pos += 1
            out = []
            while True:
                skip()
                if text[pos] == ")":
                    pos += 1
                    return out
                out.append(read())
        if c == '"':
            pos += 1
            buf = []
            while text[pos] != '"':
                if text[pos] == "\\":
                    pos += 1
                buf.append(text[pos])
                pos += 1
            pos += 1
            return Q("".join(buf))
        start = pos
        while pos < n and text[pos] not in ' \t\r\n()':
            pos += 1
        return text[start:pos]

    return read()


def dump(x, indent=0):
    if isinstance(x, Q):
        return '"' + x.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'
    if isinstance(x, str):
        return x
    if isinstance(x, (int, float)):
        return fmt(x)
    inner = [dump(e, indent + 1) for e in x]
    flat = "(" + " ".join(inner) + ")"
    if len(flat) < 100 and "\n" not in flat:
        return flat
    pad = "  " * (indent + 1)
    return "(" + inner[0] + "".join("\n" + pad + s for s in inner[1:]) + "\n" + "  " * indent + ")"


def fmt(v):
    s = ("%.4f" % v).rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def head(x):
    return x[0] if isinstance(x, list) and x else None


def child(x, name):
    for e in x:
        if head(e) == name:
            return e
    return None


# --------------------------------------------------------------------------------------------
# Library access
# --------------------------------------------------------------------------------------------

_libs = {}


def lib_symbol(lib_id):
    """Returns the flattened library symbol (list), named lib_id, ready for lib_symbols."""
    lib, name = lib_id.split(":")
    if lib not in _libs:
        with open(os.path.join(SYMDIR, lib + ".kicad_sym"), encoding="utf-8") as f:
            _libs[lib] = {e[1]: e for e in parse(f.read()) if head(e) == "symbol"}
    syms = _libs[lib]
    sym = syms[name]
    ext = child(sym, "extends")
    if ext:
        parent = syms[ext[1]]
        props = [e for e in sym if head(e) == "property"]
        names = {p[1] for p in props}
        flat = ["symbol", Q(name)]
        for e in parent[2:]:
            if head(e) == "property" and e[1] in names:
                continue
            if head(e) == "symbol":  # units: rename parent_N_M -> name_N_M
                e = ["symbol", Q(name + e[1][len(parent[1]):])] + e[2:]
            flat.append(e)
        flat[2:2] = props
        sym = flat
    out = ["symbol", Q(lib_id)] + sym[2:]
    return out


def pins(sym):
    """[(number, name, x, y, angle)] for unit 1 / common unit."""
    res = []
    for unit in sym:
        if head(unit) != "symbol":
            continue
        parts = unit[1].rsplit("_", 2)
        if parts[-2] not in ("0", "1"):
            continue
        for p in unit:
            if head(p) == "pin":
                at = child(p, "at")
                res.append((child(p, "number")[1], child(p, "name")[1],
                            float(at[1]), float(at[2]), float(at[3])))
    return res


# --------------------------------------------------------------------------------------------
# Schematic building
# --------------------------------------------------------------------------------------------

ROOT = str(uuid.uuid4())
items = []
used_libs = {}
FONT = ["effects", ["font", ["size", "1.27", "1.27"]]]
POWER_NETS = {"GND": ("power:GND", 270), "+12V": ("power:+12V", 90), "+3V3": ("power:+3V3", 90)}
_pwr_count = [0]


def uid():
    return str(uuid.uuid4())


def snap(v):
    return round(v / 1.27) * 1.27


def xform(x, y, X, Y, rot):
    r = math.radians(rot)
    rx = x * math.cos(r) - y * math.sin(r)
    ry = x * math.sin(r) + y * math.cos(r)
    return snap(X + rx), snap(Y - ry)


def place_symbol(lib_id, ref, value, X, Y, rot=0, footprint="", props=None, conns=None,
                 text_side="right", in_bom=True, nc_names=None, dnp=False):
    """conns: {pin number: net}. Pins not in conns get a no-connect flag."""
    if lib_id not in used_libs:
        used_libs[lib_id] = lib_symbol(lib_id)
    sym = used_libs[lib_id]
    conns = conns or {}
    is_power = ref.startswith("#")
    plist = pins(sym)
    if is_power:
        # value text beyond the symbol, in the direction it points
        d = math.radians(rot + (270 if "GND" in lib_id else 90))
        vx, vy = X + 4.45 * math.cos(d), Y - 4.45 * math.sin(d)
        rp, vp = (X, Y), (vx, vy)
        hz = abs(math.cos(d)) > 0.5
        just = (["justify", "left" if math.cos(d) > 0 else "right"] if hz else None)
    elif text_side == "right":
        rp, vp = (X + 5.08, Y - 1.27), (X + 5.08, Y + 1.27)
        just = ["justify", "left"]
    else:  # above the topmost pin
        top = min(xform(px, py, X, Y, rot)[1] for _, _, px, py, _ in plist) if plist else Y
        top = min(top, Y - 5.08)
        rp, vp = (X, top - 5.08), (X, top - 2.54)
        just = None

    def prop(name, val, at, hide=False, j=None):
        eff = ["effects", ["font", ["size", "1.27", "1.27"]]]
        if j:
            eff.append(j)
        if hide:
            eff.append("hide")
        return ["property", Q(name), Q(val), ["at", fmt(snap(at[0])), fmt(snap(at[1])), "0"], eff]

    s = ["symbol", ["lib_id", Q(lib_id)], ["at", fmt(X), fmt(Y), fmt(rot)], ["unit", "1"],
         ["in_bom", "yes" if in_bom else "no"], ["on_board", "yes" if in_bom else "no"],
         ["dnp", "yes" if dnp else "no"], ["uuid", uid()],
         prop("Reference", ref, rp, hide=is_power, j=just),
         prop("Value", value, vp, j=just),
         prop("Footprint", footprint, (X, Y), hide=True),
         prop("Datasheet", "~", (X, Y), hide=True)]
    for k, v in (props or {}).items():
        s.append(prop(k, v, (X, Y), hide=True))
    seen = set()
    for num, name, px, py, pa in plist:
        if num in seen:
            continue
        seen.add(num)
        s.append(["pin", Q(num), ["uuid", uid()]])
    s.append(["instances", ["project", Q(PROJECT), ["path", Q("/" + ROOT),
                                                      ["reference", Q(ref)], ["unit", "1"]]]])
    items.append(s)
    if is_power:
        return
    seen = set()
    for num, name, px, py, pa in plist:
        if num in seen:
            continue
        seen.add(num)
        sx, sy = xform(px, py, X, Y, rot)
        away = (pa + 180 + rot) % 360
        net = conns.get(num)
        if net is None:
            items.append(["no_connect", ["at", fmt(sx), fmt(sy)], ["uuid", uid()]])
            if nc_names and num in nc_names:
                add_text(nc_names[num], sx + 2.0, sy, small=True)
            continue
        attach(net, sx, sy, away, point_away=lib_id.startswith("Connector"))


def attach(net, sx, sy, away, point_away=False):
    dx, dy = math.cos(math.radians(away)), -math.sin(math.radians(away))
    if net in POWER_NETS:
        ex, ey = snap(sx + 2.54 * dx), snap(sy + 2.54 * dy)
        items.append(["wire", ["pts", ["xy", fmt(sx), fmt(sy)], ["xy", fmt(ex), fmt(ey)]],
                      ["stroke", ["width", "0"], ["type", "default"]], ["uuid", uid()]])
        lib_id, natural = POWER_NETS[net]
        _pwr_count[0] += 1
        # Power symbols stay upright (+V up, GND down) at the end of a short stub, except on
        # connector pins, where they point away so they don't run into the next pin's label.
        rot = (away - natural) % 360 if point_away else 0
        place_symbol(lib_id, "#PWR%03d" % _pwr_count[0], net, ex, ey, rot=rot)
        return
    a = int(round(away)) % 360
    j = "left" if a in (0, 90) else "right"
    items.append(["label", Q(net), ["at", fmt(sx), fmt(sy), str(a)], ["fields_autoplaced"],
                  ["effects", ["font", ["size", "1.27", "1.27"]], ["justify", j, "bottom"]],
                  ["uuid", uid()]])


def add_text(t, x, y, small=False, size=1.27):
    sz = "1" if small else fmt(size)
    items.append(["text", Q(t), ["at", fmt(x), fmt(y), "0"],
                  ["effects", ["font", ["size", sz, sz]], ["justify", "left"]], ["uuid", uid()]])


def pwr_flag(net, X, Y):
    _pwr_count[0] += 1
    place_symbol("power:PWR_FLAG", "#FLG%03d" % _pwr_count[0], "PWR_FLAG", X, Y)
    attach(net, X, Y, 270)


# --------------------------------------------------------------------------------------------
# The circuit
# --------------------------------------------------------------------------------------------

FP_R = "Resistor_SMD:R_0805_2012Metric"
FP_R1206 = "Resistor_SMD:R_1206_3216Metric"
FP_C = "Capacitor_SMD:C_0805_2012Metric"
FP_SOT23 = "Package_TO_SOT_SMD:SOT-23"


def R(ref, val, mpn, X, Y, a, b, fp=FP_R):
    place_symbol("Device:R", ref, val, X, Y, footprint=fp, props={"MPN": mpn},
                 conns={"1": a, "2": b})


def C(ref, val, mpn, X, Y, a, b, fp=FP_C):
    place_symbol("Device:C", ref, val, X, Y, footprint=fp, props={"MPN": mpn},
                 conns={"1": a, "2": b})


def yageo(val_code):
    return "Yageo RC0805FR-07%sL" % val_code


G = 2.54

# Title notes
add_text("ATU-100 Extended ESP32 interface board", 20, 15, size=2.54)
add_text("ESP32-DevKitC-32E (38-pin) plugs into J4/J5. Cable J2 goes to the ATU PROG header "
         "(where the display was). See docs/hardware.md.", 20, 21)

# ---- 12 V in and 5 V for the DevKit ---------------------------------------------------------
add_text("12 V input, protection, 5 V for the ESP32 DevKit", 20, 32, size=1.778)
place_symbol("Connector:Screw_Terminal_01x02", "J1", "12V IN", 30.48, 50.8,
             footprint="TerminalBlock_Phoenix:TerminalBlock_Phoenix_MKDS-1,5-2-5.08_1x02_P5.08mm_Horizontal",
             props={"MPN": "Phoenix Contact 1729128"}, conns={"1": "VIN_RAW", "2": "GND"},
             text_side="above")
place_symbol("Device:Polyfuse", "F1", "500mA hold", 50.8, 50.8,
             footprint="Fuse:Fuse_1812_4532Metric", props={"MPN": "Bourns MF-MSMF050-2"},
             conns={"1": "VIN_RAW", "2": "VIN_F"})
place_symbol("Device:D_Schottky", "D1", "SS14", 68.58, 50.8, rot=180, footprint="Diode_SMD:D_SMA",
             props={"MPN": "Vishay SS14-E3/61T"}, conns={"2": "VIN_F", "1": "+12V"},
             text_side="above")
C("C1", "10uF 50V", "Murata GRM32ER71H106KA12L", 86.36, 50.8, "+12V", "GND",
  fp="Capacitor_SMD:C_1210_3225Metric")
C("C2", "100nF", "Samsung CL21B104KBCNNNC", 101.6, 50.8, "+12V", "GND")
place_symbol("Regulator_Switching:R-78E5.0-1.0", "U1", "R-78E5.0-1.0", 124.46, 50.8,
             footprint="Converter_DCDC:Converter_DCDC_RECOM_R-78E-0.5_THT",
             props={"MPN": "RECOM R-78E5.0-1.0"},
             conns={"1": "+12V", "2": "GND", "3": "+5V_REG"}, text_side="above")
C("C3", "22uF 10V", "Samsung CL31A226KPHNNNE", 144.78, 50.8, "+5V_REG", "GND",
  fp="Capacitor_SMD:C_1206_3216Metric")
place_symbol("Device:D_Schottky", "D2", "SS14", 165.1, 50.8, rot=180, footprint="Diode_SMD:D_SMA",
             props={"MPN": "Vishay SS14-E3/61T"}, conns={"2": "+5V_REG", "1": "+5V_ESP"},
             text_side="above")
add_text("D2 stops the DevKit's USB 5 V from back-feeding the Recom.", 150, 62)
pwr_flag("+12V", 86.36, 66.04)
pwr_flag("GND", 101.6, 66.04)

# ---- Vpp: 8.7 V for high-voltage programming -------------------------------------------------
add_text("Vpp source: LM317L set to 8.7 V (PIC16F1938 VIHH = 8.0 to 9.0 V)", 20, 82, size=1.778)
C("C4", "100nF", "Samsung CL21B104KBCNNNC", 30.48, 101.6, "+12V", "GND")
place_symbol("Regulator_Linear:LM317L_TO92", "U2", "LM317L", 53.34, 101.6,
             footprint="Package_TO_SOT_THT:TO-92_Inline",
             props={"MPN": "Texas Instruments LM317LZ/LFT3"},
             conns={"3": "+12V", "2": "VPP_SRC", "1": "VPP_ADJ"}, text_side="above")
R("R1", "240", yageo("240R"), 76.2, 101.6, "VPP_SRC", "VPP_ADJ")
R("R2", "1.43k", yageo("1K43"), 88.9, 101.6, "VPP_ADJ", "GND")
C("C5", "1uF 25V", "Samsung CL21B105KAFNNNE", 101.6, 101.6, "VPP_SRC", "GND")
add_text("Vout = 1.25 x (1 + R2/R1) = 8.70 V", 20, 121.92)

# ---- MCLR switch --------------------------------------------------------------------------
add_text("MCLR control. Both off: MCLR held at 5 V by the ATU's R16 (PIC runs).", 20, 132, size=1.778)
add_text("VPP_EN high: MCLR = Vpp (program). MCLR_LO high: MCLR = 0 V (reset). "
         "Never both: R7 limits the current if firmware gets it wrong.", 20, 137)
R("R3", "47k", yageo("47K"), 25.4, 160.02, "VPP_SRC", "Q1_B")
place_symbol("Transistor_BJT:MMBT3906", "Q1", "MMBT3906", 53.34, 160.02, footprint=FP_SOT23,
             props={"MPN": "onsemi MMBT3906LT1G"},
             conns={"1": "Q1_B", "2": "VPP_SRC", "3": "VPP_SW"})
R("R4", "10k", yageo("10K"), 76.2, 160.02, "Q1_B", "Q2_C")
place_symbol("Transistor_BJT:MMBT3904", "Q2", "MMBT3904", 104.14, 160.02, footprint=FP_SOT23,
             props={"MPN": "onsemi MMBT3904LT1G"},
             conns={"1": "Q2_B", "2": "GND", "3": "Q2_C"})
R("R5", "4.7k", yageo("4K7"), 127.0, 160.02, "VPP_EN", "Q2_B")
R("R6", "100k", yageo("100K"), 142.24, 160.02, "Q2_B", "GND")
R("R7", "330", "Yageo RC1206FR-07330RL", 162.56, 160.02, "VPP_SW", "MCLR", fp=FP_R1206)
place_symbol("Transistor_BJT:MMBT3904", "Q3", "MMBT3904", 190.5, 160.02, footprint=FP_SOT23,
             props={"MPN": "onsemi MMBT3904LT1G"},
             conns={"1": "Q3_B", "2": "GND", "3": "MCLR"})
R("R8", "4.7k", yageo("4K7"), 213.36, 160.02, "MCLR_LO", "Q3_B")
R("R9", "100k", yageo("100K"), 228.6, 160.02, "Q3_B", "GND")

# ---- Level shifter ------------------------------------------------------------------------
add_text("3.3 V <-> 5 V level shifter (bidirectional, for UART and ICSP)", 20, 190, size=1.778)
for i, (sig, x) in enumerate((("DAT", 30.48), ("CLK", 101.6))):
    q = "Q%d" % (4 + i)
    ra, rb = "R%d" % (10 + 2 * i), "R%d" % (11 + 2 * i)
    R(ra, "10k", yageo("10K"), x, 213.36, "+3V3", sig + "_3V3")
    place_symbol("Transistor_FET:BSS138", q, "BSS138", x + 20.32, 213.36, footprint=FP_SOT23,
                 props={"MPN": "onsemi BSS138"},
                 conns={"1": "+3V3", "2": sig + "_3V3", "3": sig + "_5V"})
    R(rb, "10k", yageo("10K"), x + 40.64, 213.36, "+5V_ATU", sig + "_5V")
add_text("DAT = RB7 = PIC RX (UART) and ICSPDAT. CLK = RB6 = PIC TX (UART) and ICSPCLK.", 20, 230)
pwr_flag("+5V_ATU", 170.18, 228.6)

# ---- ATU connectors -----------------------------------------------------------------------
add_text("To the ATU PROG header (cable), and PICkit pass-through", 255, 32, size=1.778)
prog = {"1": "MCLR", "2": "+5V_ATU", "3": "GND", "4": "DAT_5V", "5": "CLK_5V"}
for ref, val, x in (("J2", "To ATU PROG", 284.48), ("J3", "PICkit (DNP)", 345.44)):
    place_symbol("Connector_Generic:Conn_01x05", ref, val, x, 55.88,
                 footprint="Connector_PinHeader_2.54mm:PinHeader_1x05_P2.54mm_Vertical",
                 props={"MPN": "Sullins PREC005SAAN-RC"}, conns=prog, text_side="above",
                 dnp=(ref == "J3"))
add_text("Pin 1 MCLR, 2 +5V, 3 GND, 4 DAT (RB7), 5 CLK (RB6): same order as the ATU PROG\n"
         "header and PICkit pins 1-5. Unplug the PICkit while the ESP32 is in use.", 255, 72)

# ---- ESP32 DevKitC ------------------------------------------------------------------------
add_text("ESP32-DevKitC-32E (38-pin), on two 1x19 sockets. Check the row spacing on your board.",
         255, 95, size=1.778)
left = ["3V3", "EN", "VP/36", "VN/39", "IO34", "IO35", "IO32", "IO33", "IO25", "IO26", "IO27",
        "IO14", "IO12", "GND", "IO13", "SD2", "SD3", "CMD", "5V"]
right = ["GND", "IO23", "IO22", "TX0/1", "RX0/3", "IO21", "GND", "IO19", "IO18", "IO5", "IO17",
         "IO16", "IO4", "IO0", "IO2", "IO15", "SD1", "SD0", "CLK"]
lconn = {"1": "+3V3", "9": "VPP_EN", "10": "MCLR_LO", "14": "GND", "19": "+5V_ESP"}
rconn = {"1": "GND", "7": "GND", "11": "DAT_3V3", "12": "CLK_3V3"}
for ref, names, conn, x in (("J4", left, lconn, 289.56), ("J5", right, rconn, 350.52)):
    place_symbol("Connector_Generic:Conn_01x19", ref, "DevKitC " + ("left" if ref == "J4" else "right"),
                 x, 130.81, footprint="Connector_PinSocket_2.54mm:PinSocket_1x19_P2.54mm_Vertical",
                 props={"MPN": "Sullins PPTC191LFBN-RC"}, conns=conn, text_side="above",
                 nc_names=None)
    for i, n in enumerate(names):
        add_text(n, x + 3.81, 130.81 - 22.86 + i * 2.54 + 0.5, small=True)
add_text("IO17 = UART2 TX / ICSPDAT, IO16 = UART2 RX / ICSPCLK, IO25 = VPP_EN, IO26 = MCLR_LO.\n"
         "IO25 and IO26 float at boot; R6 and R9 keep both switches off.", 255, 165)
pwr_flag("+3V3", 279.4, 182.88)
pwr_flag("+5V_ESP", 297.18, 182.88)

# --------------------------------------------------------------------------------------------

doc = ["kicad_sch", ["version", "20230121"], ["generator", "eeschema"], ["uuid", ROOT],
       ["paper", Q("A3")],
       ["title_block", ["title", Q("ATU-100 Extended ESP32 interface")], ["rev", Q("0.1")],
        ["comment", "1", Q("github.com/ldocull/atu100-esp32")],
        ["comment", "2", Q("First draft, generated by hardware/tools/gen_schematic.py")]],
       ["lib_symbols"] + list(used_libs.values())]
doc += items
doc.append(["sheet_instances", ["path", Q("/"), ["page", Q("1")]]])

os.makedirs(os.path.dirname(OUT), exist_ok=True)
with open(OUT, "w", encoding="utf-8") as f:
    f.write(dump(doc) + "\n")
print("wrote", os.path.normpath(OUT), "with", sum(1 for i in items if head(i) == "symbol"), "symbols")
