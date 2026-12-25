# Changes

Each release says here whether the sound of a part changed and what an application has to do.

## 0.1.0

The first parts, taken over from iemmixer's `iem-dsp`. The sound is the same: on the same input astack gives bit for bit what `iem-dsp` of v3.3.12 and v3.3.17 gives.

- `astack-core`: ramps, peak meters, the guard against broken samples
- `astack-eq`: the equaliser that sounds as ReaEQ, and its response curve
- `astack-pan`: `constant_power`, the law for anything new, which smixer has as Ableton Live's; `reaper`, the law of iemmixer, and its mono downmix. Both put a sound in the same place. `reaper::to_constant_power` gives the factor by which a stored volume moves to the first law without a change that is heard

Only settings that are no number are treated otherwise: a volume that is not finite no longer reaches the sound of `StereoGain`, and `response_db` leaves out what the equaliser does not take.

Known faults of the equaliser, as in `iem-dsp`, are in #4: keep a shelf above -40 dB, do not move a bell at gain 0, change settings at most every 16 samples, and expect a click when a band changes its kind.

Coming from `iem-dsp`, only the paths change:

| `iem_dsp::` | now |
|---|---|
| `ramp`, `meter`, `sanitize` | `astack_core::` the same |
| `eq` | `astack_eq` |
| `pan` | `astack_pan::reaper` |
