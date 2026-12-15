# Tuning memory: design notes

Goal: when the radio changes frequency, the tuner is already close to a
match before RF arrives, so the amplifier (GPA100) sees a good load from the
first keying. Status: idea and design; nothing implemented yet.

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
   - two points: straight line in R and X;
   - three or more: least squares. A physical model fits well: near
     resonance an antenna behaves like a series RLC, so
     X(f) ≈ a·f - b/f (linear in a and b), and R(f) changes slowly
     (constant or a straight line). Weight recent and low-SWR points more.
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

## Safety rules

- Never switch relays with high power on them: presets only while PTT is
  off; searching only at tune power, with the amplifier in standby or
  bypassed.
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

- Can the GPA100 be put in standby over Bluetooth during a tune, or only
  its band changed?
- How fast does the PIC report SWR after a SET (the relay settle time is
  15 ms; the status frame goes out once per main-loop pass)?
- Should presets be computed on the ESP32 or the PC? The ESP32 is
  preferred: it works with any client, and the memory moves with the tuner.
