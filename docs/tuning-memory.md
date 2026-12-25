# Tuning memory: design notes

Goal: when the radio changes frequency, the tuner is already close to a
match before RF arrives, so the amplifier (GPA100) sees a good load from the
first keying. Status: in the firmware. The maths is `esp32/src/tune_memory.rs`,
checked in simulation (`tools/tune_sim`, results below); saving and recalling
is `esp32/src/memory.rs`, with tests (`cargo test --release` in
`tools/tune_sim`). README "Band memory" says how to use it. Not built yet:
finishing the tune with a local search, marking old points stale, and the
start-up calibration.

## The idea (WR9R)

- Every successful autotune at a known frequency is remembered: the L/C
  relay pattern becomes the starting point for that band and frequency.
- A forced autotune (different antenna, changed conditions) updates the
  memory.
- The ESP32 keeps a table per band, 160 m to 6 m, one cell per 3 kHz.
- An empty cell starts from the nearest learned neighbour, and the autotune
  finishes the job.
- As points are learned, a curve forms; with three or more known points a
  regression can fill the whole band.

## Size

A 3 kHz grid over the band edges used by gpa100_server:

| Band | Cells | | Band | Cells |
|---|---|---|---|---|
| 160 m | 67 | | 17 m | 34 |
| 80 m | 167 | | 15 m | 151 |
| 60 m | 67 | | 12 m | 34 |
| 40 m | 101 | | 10 m | 567 |
| 30 m | 17 | | 6 m | 1334 |
| 20 m | 117 | | **total** | **2656** |

At 4-6 bytes a cell that is 11-16 KB per antenna, easy for the ESP32's
flash. Only learned cells need storing, though: everything else can be
worked out when asked for (below), so storage can be a short list of
learned points per band, with the 3 kHz grid as the key.

Per learned point: frequency cell, ind bits, cap bits, C side, final SWR,
power at the tune, when (a counter), and which antenna profile.

## Interpolate the antenna, not the relays

Relay codes are binary-weighted, so averaging two codes is meaningless
(0111111 and 1000000 are neighbours in value but share no relay). Even L
and C in µH and pF don't vary simply with frequency.

What does vary smoothly is **the antenna's impedance**. A matched L network
pins it down exactly: given L, C, which side C is on, and the frequency,
the load that this network matches to 50 Ω is (ω = 2πf)

- C on the output side: Z_ant = 1 / ( 1/(50 - jωL) - jωC )
- C on the input side: Z_ant = 1 / (1/50 - jωC) - jωL

(checked numerically: putting Z_ant back through the network gives
50 + 0j). So each learned tune becomes a point Z_ant(f) = R + jX.

To preset a new frequency:

1. Estimate Z_ant(f) from the learned points of that band:
   - one point: use it as is (nearest neighbour);
   - two or more: straight line in R and X between the learned points
     either side (the nearest two beyond the ends). A fitted antenna model
     (series RLC, X ≈ a·f - b/f) was tried and dropped: see the results.
2. Pick the relay setting that best matches that impedance: try all
   128 × 128 × 2 = 32,768 combinations and keep the one with the lowest
   predicted SWR. That is a few milliseconds on the ESP32, and it gives
   the predicted SWR too, which says how much to trust the preset.
3. Send it with the existing **SET** command while the transmitter is off.

The real tuner has strays (relay capacitance, wiring inductance, the
detector), so the computed Z_ant is an "effective" impedance. That is fine:
the same model is used in both directions, so most of the error cancels.
Stray values could later be fitted from the data.

## Finishing the tune

After a preset, the SWR at the first low-power carrier tells how good it was:

- At or below the threshold (say 1.3): done; that confirms the cell.
- Above it: finish with a short local search around the preset (step
  neighbouring L and C values, keep what lowers SWR), or fall back to the
  PIC's full autotune. The local search can be driven by the ESP32 with
  SET and the SWR in the status frames, at tune power only.

Either way the result is learned.

## Antennas and forgetting

A new tune result replaces the cell, as in the idea above. If it disagrees
strongly with what the curve predicted (very different Z_ant), the antenna
or its surroundings probably changed. Then the older points of that band
are marked stale: kept, but weighted down until confirmed. Later this could
grow into named antenna profiles (one table set each), chosen by hand or
recognised from the measured impedance.

## Start-up calibration with known loads (WR9R)

Before learning antennas, tune into known loads on each band:

1. **50 Ω dummy load, every band.** The match should be all relays off at
   SWR about 1.0. This checks every band's detector reading (its SWR floor)
   and that the tuner isn't adding anything. It cannot measure the tuner's
   own strays: in simulation, a tuner with 40 nH and 15 pF of strays still
   chose all-off into 50 Ω, so the fit learned nothing (0 nH, 0 pF).
2. **A second known load, every band: 100 Ω** (two 50 Ω dummy loads in
   series, or a non-inductive 100 Ω resistor; 25 Ω = two in parallel also
   works). Now the tuner has to use real L and C, and the settings it lands
   on reveal the strays. Simulated: true 40 nH / 15 pF, fitted 46 nH /
   17 pF (`fit_strays`). On 10 m that cut the median preset SWR from 18.5
   to 3.2 with two learned points; below 20 m strays hardly matter.

The fitted strays go into the network model the memory uses for every
band.

## Simulation results

`tools/tune_sim` (`cargo run --release`, about 20 s) plays an ideal
autotune on simulated antennas, learns 1, 2, 3 or 5 frequencies per band,
and scores the preset at every 3 kHz cell (sampled on 10 m and 6 m) by the
SWR it really gives. Antennas: dipoles on 160/80/40/6 m, a 40 m dipole used
on 20 m through 18 m of coax, a 20 m dipole on 10 m through 12 m of coax.

Median preset SWR with 2 learned points per band (ideal tuner):

| Antenna | Full autotune | Copy nearest relays | Linear in R, X | Fitted model |
|---|---|---|---|---|
| 160 m inverted-L | 1.01 | 1.18 | 1.02 | 1.02 |
| 80 m dipole | 1.01 | 1.55 | 1.03 | 1.03 |
| 40 m dipole | 1.02 | 1.13 | 1.02 | 1.02 |
| 40 m dipole on 20 m, coax | 1.09 | 9.18 | 1.22 | 2.05 |
| 20 m dipole on 10 m, coax | 1.77 | 70.6 | 1.85 | 1.82 |
| 6 m dipole | 1.11 | 1.19 | 1.11 | 1.11 |

What it shows:

- **Interpolating impedance is the method.** A straight line in R and X
  between the learned points either side is as good as a full tune on
  resonant antennas from two points, and the best on the coax cases.
  Copying the nearest relay pattern is fine close to a learned point and
  useless on mismatched, coax-fed antennas.
- **The fitted antenna model** (X = a·f - b/f) adds nothing on simple
  dipoles and fails when coax transforms the impedance; it is not worth
  having. Interpolating the reflection coefficient in polar form (the
  `LinearGamma` method) was also tried: no better on average.
- **Hard antennas need more points.** On the 10 m coax case even a full
  autotune only reaches SWR 1.77; presets there take 10-15 search steps to
  finish, against about 1 elsewhere.
- **Finishing the tune is short.** After an impedance preset the local
  search usually needs one measurement (already good) and rarely more
  than 10, against a full autotune.
- **Strays matter only on the high bands**, and the 100 Ω calibration
  above deals with them.

## What the firmware does

- The same 3 kHz cell: the saved relays, exactly as they were.
- Between two saved points: a straight line in R and X, re-solved.
- Beyond the last point: the line too, but only as far out as the two nearest
  points are apart. Further than that, the nearest point's impedance.
- Only a band known (a button): the newest setting saved in that band.
- A match worse than SWR 1.5 is left out of estimates when it lies between
  better ones: the maths takes every point for a perfect match.
- Points are kept in NVS, one blob per band, at most 24. A full band drops
  the point whose neighbours are closest together. The `tunemem`
  partition stays reserved.

## Safety rules

- Never switch relays with high power on them: presets only while PTT is
  off; searching only at tune power, with the amplifier in standby or
  bypassed.
- The GPA100 speaks an IC-705-style protocol over Bluetooth; standby is
  likely to be available. When the app controls the rig fully, it simply
  doesn't key PTT until the preset is in. When the rig keys PTT itself
  (operator, digital mode software), we can't hold it off: the preset has
  to be sent as soon as the frequency changes, and a search must never
  start while RF is above tune power.
- The PIC keeps its own protections (maximum tune power, overload).
- A preset whose predicted SWR is poor is still better than a stale relay
  setting from another band; with no learned point in the band, leave the
  relays alone and let the normal tune run.

## Where the frequency comes from

- First: the PC app, from Hamlib `rigctld` (as gpa100_server does), sending
  the frequency to the ESP32, which owns the tables so the memory stays
  with the tuner.
- Later, maybe: a frequency counter on the interface board (the ESP32's
  pulse counter after a divider fed from the RF sample), so the tuner knows
  the frequency from the first moment of carrier with no rig connection.

## Open questions

- Which GPA100 commands are available over Bluetooth (standby is
  expected; it follows the IC-705 protocol)?
- How fast does a frequency change reach the ESP32 when the rig keys PTT
  itself, against how fast the operator transmits after tuning the dial?
- How fast does the PIC report SWR after a SET (the relay settle time is
  15 ms; the status frame goes out once per main-loop pass)?
- Should presets be computed on the ESP32 or the PC? The ESP32 is
  preferred: it works with any client, and the memory moves with the tuner.
