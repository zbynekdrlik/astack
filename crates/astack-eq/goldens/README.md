# Golden files

Measured on REAPER 7.65 (offline renders) for iemmixer, taken over from its `goldens/s1b`. They are frozen: nothing generates them anew and nobody edits them. A test that misses them has found a changed sound; the limit is not loosened.

`eq-<rate>.f64` holds impulse responses of ReaEQ, `f64` little-endian. `index.json` maps file and case to the offset (in numbers, not bytes), the length and the settings.

`settings.json` is of another origin: the curves in dB that smixer's `sx-dsp` of the tag v0.11.0 gave on 26.12.2026 for single bands set by Hz, dB and Q, when those settings came here.

## Formulas

- Bell, low cut: RBJ biquads with alpha = sin(w0) * sinh(ln2/2 * bw * k), k = w0/sin(w0) for w0 <= pi/2, else pi/2.
- Shelves: RBJ with A = sqrt(gain) and the slope S = min(1/bw^2, 1.2).
- The gain of a low cut has no effect. f0 is at most 0.49 of the rate, the width at least 0.01 octaves, and gain 0 is a notch.
