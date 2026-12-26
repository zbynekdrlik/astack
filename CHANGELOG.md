# Changes

Each release says here whether the sound of a part changed and what an application has to do.

## 0.6.0

The sound of `Gate` changes (#13); the settings and all other parts stay as they are. It measures and moves as Ableton Live's gate does, as smixer measured beside Live 12: the error of the gain falls from 0.3 to 4.9 dB to 0.01 to 0.11 dB, for tones, pulses, bursts and speech.

- It goes by a smoothed power, which rises in 3 ms and falls in 11 ms, and no longer by the peak of each frame. A lasting tone is read some 1.5 dB under its peak, short pulses do not open it, and it closes some milliseconds later.
- The gain moves in the gain itself, no longer in decibels: a gate with a deep floor is heard sooner when it opens.
- A broken frame is left out.

What to do: nothing in the code. Listen to each gate: it opens at a higher peak than before, by 1.5 dB for a tone and by more for sound with sharp peaks, as speech has, so a threshold tuned by ear on the old one may have to go down. One taken over from Live is right as it stands.

## 0.5.0

The sound of `Compressor` changes when it has a look-ahead; without one it is bit for bit the same (#11). No other part changes.

- `Compressor` lets go at once, as Ableton Live's does. Until now it kept what a peak asked for until the peak was heard. smixer measured both on the same sound beside Live: claps far over the threshold differ from Live's by -46 dB instead of -21 dB, the noise of a hall by -47 dB instead of -39 dB.
- So a compressor with an infinite ratio is no wall that nothing passes: a short peak comes out over the threshold, with a look-ahead of 10 ms and a release of 100 ms by a tenth of its reduction (1 dB of 10), and by more when it is too short for the attack. Where nothing may come over a level, put a `Limiter` behind it.

What to do: nothing in the code. Listen to compressors with a look-ahead; short peaks come out louder.

## 0.4.0

The processing of smixer's `sx-dsp` comes here (#2). No part that was here sounds different.

- `astack-dynamics`: compressor, gate and safety limiter
- `astack-loudness`: momentary and short-term loudness (BS.1770), and that of the voice alone
- `astack-delay`: the delay line that goes by media time
- `astack-eq`: `settings`, bands set by Hz, dB and Q, and `Equaliser`, which takes them and is an `Insert`
- `astack-core`: the trait `Insert`, `Choice` and `is_due` for what changes at one moment of the stream, `SettingError`

Nothing to do for who takes the parts of 0.3.0 already.

Coming from `sx-dsp` of smixer v0.11.0, the sound is bit for bit the same, but for an equaliser while it changes: `sx-dsp` has the filter of `iem-dsp` v3.3.12. A band that moves no longer clicks (0.3.0), and one may take another shape while it plays; after the change both are the same again.

| `sx_dsp::` | now |
|---|---|
| `Insert`, `Choice`, `is_due`, `SettingError`, `ramp`, `meter`, `sanitize` | `astack_core::` the same |
| `Compressor`, `Gate`, `Limiter` and their settings | `astack_dynamics::` the same |
| `Equaliser`, `EqualiserSettings`, `BandSettings`, `Shape` | `astack_eq::settings::` the same |
| `LoudnessWindow` | `astack_loudness::` the same |
| `Delay` | `astack_delay::` the same |
| `pan` | `astack_pan::constant_power::gains` |
| `Device`, `DeviceSettings` | stays with the application |

`set` of a device gives a `Result` now: settings out of range change nothing.

What `sx-dsp` did wrong and is mended here:

- One infinite sample silenced a compressor for good, and any broken one let peaks next to it through a wall.
- One broken sample left a `LoudnessWindow` without a loudness for good.
- `CompressorSettings::reduction_db` panicked at a knee under 0.
- A `Delay` at a rate under 1000 gave no numbers, and a `Limiter` with a negative ceiling could panic.

An equaliser still keeps a broken sample until `restart`: send the sound through `astack_core::sanitize` first.

## 0.3.0

The sound of `astack-eq` changes while a band moves; at rest it is bit for bit the same.

- A band that moves far in one go, a low shelf above all, no longer clicks (#6). Its filter is still designed every 16 samples, now for where the band is going, and all of it glides there.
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
