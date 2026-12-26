# Golden files

Computed by smixer's `sx-dsp` of the tag v0.11.0 on 26.12.2026, when its devices came here. They are frozen: nothing generates them anew and nobody edits them. A test that misses them has found a changed sound; the limit is not loosened.

`dynamics.json`: each case has the settings a device begins with and those it is given at the frame `change_at` (`then`), and the left side of what it gives, one frame in `every`. `tests/it/golden.rs` makes the noise that goes in and the key.
