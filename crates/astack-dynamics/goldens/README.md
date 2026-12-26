# Golden files

Computed by smixer's `sx-dsp` of the tag v0.11.0 on 26.12.2026, when its devices came here. They are frozen: nothing generates them anew and nobody edits them. A test that misses them has found a changed sound; the limit is not loosened.

`dynamics.json`: each case has the settings a device begins with and those it is given at the frame `change_at` (`then`), and the left side of what it gives, one frame in `every`. `tests/it/golden.rs` makes the noise that goes in and the key.

`look-ahead.json`: the two cases of `dynamics.json` whose compressor has a look-ahead, as they sound since 0.5.0 (#11). Computed on 26.12.2026 by the released `astack-dynamics` v0.4.0: the gain of its compressor without a look-ahead, laid on the sound as much later as the look-ahead makes it. What `dynamics.json` has for these two is the sound until 0.4.0, which kept what a peak asked for until the peak was heard; the test leaves them out.

`gate.json`: the four gates of `dynamics.json`, as they sound since 0.6.0 (#13). Computed on 26.12.2026 by a second implementation in Python, written from the rule in #13 and not from the crate. What `dynamics.json` has for the gate is the sound until 0.5.0, which went by the peak of each frame and moved in decibels; the test leaves it out.
