`sound.s16` is 16-bit sound at 16 kHz: `assets/hello_en.wav` of FireRedVAD (Apache License 2.0, `../../model/LICENSE`), then silence, then chords made by `make.py`, then both together.

`bands.f32` are its bands by `kaldi_native_fbank`, as FireRedVAD computes them, without its normalisation. `said.f32` is what `fireredvad_aed.onnx` says of them, run by ONNX Runtime: speech, singing, music for each step but the last 160, for which something after them is missing. All little-endian. `make.py` writes the three.
