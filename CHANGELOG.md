# Changes

Each release says here whether the sound of a part changed and what an application has to do.

## 0.3.0

The sound of `astack-eq` changes while a band moves; at rest it is bit for bit the same.

- A band that moves far in one go, a low shelf above all, no longer clicks (#6). Its filter is still designed every 16 samples, now for where the band is going, and its output glides there.
- `astack-pan`: `StereoGain` works for either law, as `constant_power::StereoGain` and `reaper::StereoGain`; `mono_downmix` belongs to none. The names in `reaper` stay.
- `astack-core`: `Ramp::left` and `Ramp::ahead`.

Nothing to do for an application.

## 0.2.0

The sound of `astack-eq` changes at its edges, nowhere else (#4). Settings that move in blocks of whole 16 samples, keep the kinds of their bands and stay above -30 dB sound bit for bit as before.

- A steep shelf deeper than about -30 dB no longer overshoots by more than 1.25 dB, and below -43 dB it no longer rings for ever.
- Another kind of band, and a bell that goes to gain 0 or leaves it, fades from the old filter to the new one over 20 ms. It clicked or muted the sound before. Where the two filters turn the phase of a tone against each other, the tone gets quieter in the middle of the fade: in 40 of 10,416 changes that were tried by more than 6 dB, for some milliseconds.
- A notch (a bell at gain 0) that moves stays a notch on its way.
- Settings that come more often than every 16 samples are heard at once, not only when they stop.

Not mended yet: a low shelf that moves by some 24 dB in one go clicks (#6), as before.

Nothing to do for an application.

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
