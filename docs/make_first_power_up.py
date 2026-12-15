# Builds ATU100-ESP32_First-Power-Up.docx (needs: pip install python-docx).
# Usage: python make_first_power_up.py ATU100-ESP32_First-Power-Up.docx
import sys
from docx import Document
from docx.enum.table import WD_TABLE_ALIGNMENT
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Pt, Inches, RGBColor

FONT = "Arial"
NAVY = RGBColor(0x1F, 0x38, 0x64)

doc = Document()
sec = doc.sections[0]
sec.page_width, sec.page_height = Inches(8.5), Inches(11)
sec.left_margin = sec.right_margin = Inches(0.75)
sec.top_margin = sec.bottom_margin = Inches(0.7)
CONTENT = Inches(7.0)

st = doc.styles["Normal"]
st.font.name = FONT
st.font.size = Pt(10.5)
st.element.rPr.rFonts.set(qn("w:eastAsia"), FONT)
st.paragraph_format.space_after = Pt(3)

# ---- helpers: a "run spec" is a str, or a list of str / ("b", text) / ("m", text)

def add_runs(par, spec):
    if isinstance(spec, str):
        spec = [spec]
    for item in spec:
        if isinstance(item, str):
            par.add_run(item)
        else:
            kind, text = item
            r = par.add_run(text)
            if kind == "b":
                r.bold = True
            elif kind == "m":
                r.font.name = "Consolas"
                r.font.size = Pt(9.5)
    return par

def para(spec, after=3, size=None, color=None, bold=False):
    p = doc.add_paragraph()
    add_runs(p, spec)
    p.paragraph_format.space_after = Pt(after)
    for r in p.runs:
        if size:
            r.font.size = Pt(size)
        if color:
            r.font.color.rgb = color
        if bold:
            r.bold = True
    return p

def heading(text):
    p = doc.add_paragraph()
    r = p.add_run(text)
    r.bold, r.font.size, r.font.color.rgb = True, Pt(13), NAVY
    pf = p.paragraph_format
    pf.space_before, pf.space_after, pf.keep_with_next = Pt(9), Pt(3), True
    return p

def numbered(n, spec, container=None):
    p = (container or doc).add_paragraph()
    p.paragraph_format.left_indent = Inches(0.28)
    p.paragraph_format.first_line_indent = Inches(-0.22)
    p.paragraph_format.space_after = Pt(2)
    p.add_run(f"{n}.\t").bold = True
    p.paragraph_format.tab_stops.add_tab_stop(Inches(0.28))
    add_runs(p, spec)
    return p

def bullet(spec, container=None):
    p = (container or doc).add_paragraph()
    p.paragraph_format.left_indent = Inches(0.25)
    p.paragraph_format.first_line_indent = Inches(-0.17)
    p.paragraph_format.space_after = Pt(2)
    p.paragraph_format.tab_stops.add_tab_stop(Inches(0.25))
    p.add_run("•\t")
    add_runs(p, spec)
    return p

def shade(cell, fill):
    tcPr = cell._tc.get_or_add_tcPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear"); shd.set(qn("w:color"), "auto"); shd.set(qn("w:fill"), fill)
    tcPr.append(shd)

def cell_borders(cell, color, size):
    tcPr = cell._tc.get_or_add_tcPr()
    b = OxmlElement("w:tcBorders")
    for side in ("top", "left", "bottom", "right"):
        e = OxmlElement(f"w:{side}")
        e.set(qn("w:val"), "single"); e.set(qn("w:sz"), str(size)); e.set(qn("w:color"), color)
        b.append(e)
    tcPr.append(b)

def table(widths_in, rows, head="D9E2F3", trailing=True):
    t = doc.add_table(rows=len(rows), cols=len(widths_in))
    t.style = "Table Grid"
    t.alignment = WD_TABLE_ALIGNMENT.LEFT
    t.autofit = False
    for i, row in enumerate(rows):
        for j, val in enumerate(row):
            c = t.cell(i, j)
            c.width = Inches(widths_in[j])
            c.paragraphs[0].paragraph_format.space_after = Pt(0)
            add_runs(c.paragraphs[0], [("b", val)] if i == 0 else val)
            if i == 0:
                shade(c, head)
    for j, w in enumerate(widths_in):
        t.columns[j].width = Inches(w)
        grid = t._tbl.tblGrid.findall(qn("w:gridCol"))
        grid[j].set(qn("w:w"), str(int(w * 1440)))
    # mark header row to repeat
    trPr = t.rows[0]._tr.get_or_add_trPr()
    h = OxmlElement("w:tblHeader"); h.set(qn("w:val"), "true"); trPr.append(h)
    if trailing:
        doc.add_paragraph().paragraph_format.space_after = Pt(2)
    return t

def callout(title, items, fill="FBE5E5"):
    t = doc.add_table(rows=1, cols=1)
    t.autofit = False
    c = t.cell(0, 0)
    c.width = CONTENT
    shade(c, fill)
    cell_borders(c, "C00000", 12)
    p = c.paragraphs[0]
    r = p.add_run(title); r.bold = True; r.font.color.rgb = RGBColor(0xC0, 0, 0)
    p.paragraph_format.space_after = Pt(2)
    for it in items:
        bullet(it, container=c)
    doc.add_paragraph().paragraph_format.space_after = Pt(2)

# ---- content

para("ATU-100 ESP32 Interface", after=0, size=20, color=NAVY, bold=True)
para("First power-up and first PIC programming", after=8, size=12.5, color=RGBColor(0x40, 0x40, 0x40))

callout("Before you start", [
    [("b", "Never transmit"), " while the PIC is being programmed or while the tuner shows ", ("b", "PIC update / Do not transmit"), "."],
    "Power everything off before plugging or unplugging the ESP32 module or the PROG ribbon.",
    [("b", "Both test modules already hold the PIC firmware file."), " On a tuner running stock firmware they reprogram the PIC by themselves about 12 s after power-up (the settings in EEPROM are kept). To do it by hand instead, press ", ("b", "Remove stored"), " first (step 5)."],
])

heading("You need")
bullet("Bench supply, 12 V with current limit; multimeter")
bullet("ESP32-DevKitC-32E or -32D (38 pins, rows 1 in apart). Not a 30-pin “DevKit V1”.")
bullet(["PC on the HotBox2G network with ", ("b", "ATU-100 Panel"), " (", ("m", r"pc\target\release\atu100-panel.exe"), "), or any browser"])
bullet(["PIC file ", ("m", r"pic\build\ATU100-ESP32.hex"), " (run build-all.bat first if it is missing)"])

heading("1.  Power the bare board (no module, no tuner)")
numbered(1, "Inspect: no solder bridges on U1 (buck) and U2 (LM317L); D1, D2, D3 and C1 the right way round.")
numbered(2, ["Set the supply to 12 V, current limit about 250 mA. Connect it to ", ("b", "J5 12V IN"), " (pin 1 = +12 V)."])
numbered(3, "Power on. The idle current should be under about 20 mA. If it hits the limit, power off and look for a short.")
numbered(4, "Measure to GND:")
table([2.2, 1.4, 3.4], [
    ["Point", "Expect", "If not"],
    ["C5 / C6 (+5V_BUCK)", "4.9 – 5.1 V", "Check U1, L1, D1; is 12 V reaching C1?"],
    ["C7 (VPP)", "8.3 – 8.7 V", "Check U2, R5 (220 Ω) and R6 (1.27 kΩ)"],
    ["J3 pin 19 (module 5 V)", "about 4.6 V", "D2 backwards or open"],
])

heading("2.  Add the ESP32 module")
numbered(1, "Power off. Plug the DevKitC into J3/J4: the antenna end goes to the board edge with the antenna keep-out, with 3V3 (pin 1) at that end of J3. The USB socket points into the board.")
numbered(2, "Power on. The 12 V current rises to roughly 60 – 120 mA once Wi-Fi starts. Check 3.3 V on the module's 3V3 pin.")
numbered(3, ["Watch the ", ("b", "STATUS"), " LED (D4): fast blinking, then two short blinks every 2 s once Wi-Fi has joined (the tuner isn't connected yet)."])

heading("3.  Find it on the network")
numbered(1, ["Start ATU-100 Panel: it finds the module by itself (or press ", ("b", "Find"), "). In a browser use ", ("m", "http://atu100/"), "."])
numbered(2, ["If it can't join Wi-Fi it opens the open network ", ("b", "ATU-100"), ". Join it with a phone, browse to ", ("m", "http://192.168.71.1/"), ", set the network under ", ("b", "Wi-Fi"), " and press ", ("b", "Save and restart"), "."])

heading("4.  Connect the tuner").paragraph_format.page_break_before = True
numbered(1, "Power off the interface board and the tuner.")
numbered(2, ["Unplug the OLED from the tuner's PROG header and plug it into ", ("b", "J2 OLED"), " on the interface board."])
numbered(3, ["Connect ", ("b", "J1"), " to the tuner's 5-pin PROG header, pin 1 to pin 1:"])
table([0.8, 1.8, 0.8, 1.8], [
    ["J1 pin", "Signal", "J1 pin", "Signal"],
    ["1", "MCLR", "4", "DAT / SDA (RB7)"],
    ["2", "+5V (from tuner)", "5", "CLK / SCL (RB6)"],
    ["3", "GND", "", ""],
])
numbered(4, "Power the tuner (12 V), then the interface board. The antenna and radio may stay connected, but don't transmit.")

heading("5.  Program the PIC (first time)")
para(["Use the ", ("b", "PIC firmware"), " tab in ATU-100 Panel (the same buttons are on the module's web page)."])
numbered(1, [("b", "Read chip ID"), ". Expect ", ("b", "0x23A0 (PIC16F1938)"), ". 0x0000 means no answer: check the tuner's 12 V, VPP and the ribbon (pin 1!)."])
numbered(2, ["Pick the .hex file and press ", ("b", "Program PIC now"), ". Leave ", ("b", "Also write EEPROM"), " unticked so the tuner keeps its settings. Tick it only for a blank, new PIC."])
numbered(3, ["Wait for ", ("b", "ok"), " (a minute or two): erase, write, verify, config words, then the PIC restarts. The LED stays on meanwhile."])
numbered(4, ["Optional: press ", ("b", "Store for auto-update"), " with the same file, so later uploads update the PIC by themselves (only with no RF)."])

heading("6.  Check it works")
bullet(["The tuner's display shows ", ("m", "WiFi HotBox2G"), " and the module's IP address for a few seconds."])
bullet(["ATU-100 Panel: ", ("b", "tuner"), " turns green; the Tuner tab shows SWR, power, L and C. PIC firmware tab: “Up to date: yes”."])
bullet("STATUS LED: one short blink a second.")
bullet(["Key the radio at low power and press ", ("b", "TUNE"), ": the tuner tunes and the panel shows the result."])

heading("STATUS LED and trouble")
table([2.2, 4.8], [
    ["STATUS LED (D4)", "Meaning"],
    ["1 blink a second", "Wi-Fi joined, tuner talking: all good"],
    ["2 blinks every 2 s", "Wi-Fi joined, tuner not talking"],
    ["Fast, even blinking", "No Wi-Fi yet (connecting, or setup network ATU-100)"],
    ["Steady on", "Programming the PIC"],
    ["Off", "No power to the module, or its firmware isn't running"],
])
table([2.6, 4.4], [
    ["Problem", "Try"],
    ["Chip ID 0x0000", "Tuner powered? VPP 8.5 V at C7? Ribbon pin 1 to pin 1?"],
    ["Programmed OK, tuner not talking", "The display type in EEPROM must be an I2C display (1–5). Type 0 (LED) can't use the link."],
    ["Module not found", "Same network as the PC? Type its IP into the panel; the tuner's display shows it at boot."],
    ["Module restarts when Wi-Fi starts", "Supply too weak: check about 4.6 V at J3 pin 19 under load."],
], trailing=False)

# footer
fp = sec.footer.paragraphs[0]
fp.alignment = WD_ALIGN_PARAGRAPH.CENTER
r = fp.add_run("ATU100-ESP32 desk guide · December 2026")
r.font.size, r.font.color.rgb = Pt(8), RGBColor(0x80, 0x80, 0x80)

doc.core_properties.title = "ATU-100 ESP32 Interface - first power-up"
doc.save(sys.argv[1])
