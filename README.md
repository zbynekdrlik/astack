# astack

Shared Rust parts for sound: processing, plug-in hosting, running trained networks.

| Part | What it does |
|---|---|
| `astack-core` | The trait of what sound runs through (`Insert`), ramps, peak meters (between the samples too), the guard against broken samples |
| `astack-eq` | An equaliser that sounds as REAPER's ReaEQ, and its response curve |
| `astack-dynamics` | A compressor, a gate, a safety limiter and a true-peak limiter for the end of a programme, with look-ahead |
| `astack-leveller` | Brings speech, a soft song and a full band to one loudness, half a second ahead |
| `astack-loudness` | How loud a sound is right now (BS.1770), and the voice in it |
| `astack-spectrum` | How strong a sound is by frequency, in 57 bands, for a picture before and behind some processing |
| `astack-align` | How much later one input hears the same sound than another, found while they run |
| `astack-hearing` | Tells speech, singing and music apart while they are heard |
| `astack-rider` | Says which gain an engineer would give, who knows what is happening: a range for speech and one for music |
| `astack-delay` | A delay line that goes by media time |
| `astack-pan` | Pan by constant power; moves mixes made on REAPER's law over |

Take a part by the tag of a release; the others do not come with it:

```toml
astack-eq = { git = "https://github.com/zbynekdrlik/astack", tag = "v0.15.0" }
```

Processing works in `f64`. What runs in the sound thread allocates nothing, locks nothing, waits for nothing and cannot panic. The sound of a released part does not change without [CHANGELOG.md](CHANGELOG.md) saying so.

Licence: MIT or Apache-2.0, as you choose. The network in `crates/astack-hearing/model` is FireRedVAD's, Apache-2.0.
