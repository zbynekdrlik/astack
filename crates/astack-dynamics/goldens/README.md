# Golden files

Computed by smixer's `sx-dsp` of the tag v0.11.0 on 26.12.2026, when its devices came here. They are frozen: nothing generates them anew and nobody edits them. A test that misses them has found a changed sound; the limit is not loosened.

`dynamics.json`: each case has the settings a device begins with and those it is given at the frame `change_at` (`then`), and the left side of what it gives, one frame in `every`. `tests/it/golden.rs` makes the noise that goes in and the key.

`look-ahead.json`: the two cases of `dynamics.json` whose compressor has a look-ahead, as they sound since 0.5.0 (#11). Computed on 26.12.2026 by the released `astack-dynamics` v0.4.0: the gain of its compressor without a look-ahead, laid on the sound as much later as the look-ahead makes it. What `dynamics.json` has for these two is the sound until 0.4.0, which kept what a peak asked for until the peak was heard; the test leaves them out.

`gate.json`: the four gates of `dynamics.json`, as they sound since 0.6.0 (#13). Computed on 26.12.2026 by a second implementation in Python, written from the rule in #13 and not from the crate. What `dynamics.json` has for the gate is the sound until 0.5.0, which went by the peak of each frame and moved in decibels; the test leaves it out.

`live.json`: one frame in `every` out of renders of Ableton Live 12 of 1.1.2027 at 96 kHz (#35): its Glue Compressor as it opens (threshold -20 dB, 4:1, 1 ms, 0.6 s), and its Multiband Dynamics with the preset OTT. The tones that went in are made by the test. Over all that was rendered, and in stretches of 20 ms, `Glue` is at most 0.05 dB from Live there, and 0.13 dB with the automatic release, 30 ms and the soft clip; `Multiband` at most 0.06 dB, and 0.09 dB with no compression at all, where Live rounds its lowest filters. A tenth of a dB is what the test allows.

`sum.json`: `Glue` and `Multiband` with other settings, which change on the way. Computed on 1.1.2027 by a second implementation in Python with the same measured numbers, which looks for the charge of `Glue` by halving and not in steps as the crate; the noise that goes in is that of `dynamics.json`.

`sum-limiter.json`: `SumLimiter` as it begins and with settings that change on the way. Computed on 2.1.2027 by a second implementation in Python, written from the rule in #54 and not from the crate; the noise that goes in is that of `dynamics.json`. The numbers of the rule were measured on a render of Live 12 at 96 kHz that is not public. Over all of it the device leaves 66 dB less than the sound, and is at most 0.01 dB from it in stretches of 20 ms.
