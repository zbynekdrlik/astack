"""Writes sound.s16, bands.f32 and said.f32, see README.md.

    python make.py <checkout of FireRedVAD>

Needs numpy, soundfile, kaldi_native_fbank, kaldiio and onnxruntime.
"""

import sys

import kaldi_native_fbank as knf
import kaldiio
import numpy as np
import onnxruntime
import soundfile

red = sys.argv[1]
models = f"{red}/pretrained_models/onnx_models"
speech, rate = soundfile.read(f"{red}/assets/hello_en.wav", dtype="int16")
assert rate == 16000 and speech.ndim == 1
speech = speech.astype(float)

t = np.arange(48000) / 16000
music = np.zeros(len(t))
for beat, root in enumerate([220.0, 174.6, 261.6, 196.0, 220.0, 164.8]):
    since = t - beat / 2
    decay = np.where(since >= 0, np.exp(-5 * np.maximum(since, 0)), 0)
    for ratio in (1, 1.25, 1.5, 2):
        for overtone in range(1, 9):
            music += 1500 / overtone * decay * np.sin(2 * np.pi * root * ratio * overtone * since)
both = music.copy()
both[: len(speech)] += speech[: len(both)]
sound = np.concatenate([speech, np.zeros(8000), music, both])
sound = np.clip(np.round(sound), -32768, 32767).astype("<i2")
sound.tofile("sound.s16")

options = knf.FbankOptions()
options.frame_opts.samp_freq = 16000
options.frame_opts.dither = 0
options.mel_opts.num_bins = 80
fbank = knf.OnlineFbank(options)
fbank.accept_waveform(16000, sound.astype(np.float32))
fbank.input_finished()
bands = np.array([fbank.get_frame(i) for i in range(fbank.num_frames_ready)], "<f4")
bands.tofile("bands.f32")

stats = kaldiio.load_mat(f"{models}/cmvn.ark")
count = stats[0, -1]
mean = stats[0, :-1] / count
spread = 1 / np.sqrt(np.maximum(stats[1, :-1] / count - mean**2, 1e-20))
network = onnxruntime.InferenceSession(f"{models}/fireredvad_aed.onnx")
seen = ((bands - mean) * spread).astype(np.float32)
said = network.run(None, {network.get_inputs()[0].name: seen[None]})[0][0]
said[:-160].astype("<f4").tofile("said.f32")
print(len(sound) / 16000, "s", bands.shape, np.round([said[a : a + 100].mean(0) for a in range(0, len(said) - 160, 100)], 2))
