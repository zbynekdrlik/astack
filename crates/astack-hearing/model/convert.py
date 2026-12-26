"""Writes the weights of fireredvad_aed.onnx and cmvn.ark as src/network.rs reads them.

    python convert.py <folder with both files> fireredvad_aed.bin

Needs numpy, onnx and kaldiio.
"""

import sys

import kaldiio
import numpy as np
import onnx
from onnx import numpy_helper

folder, out = sys.argv[1:]
stats = kaldiio.load_mat(f"{folder}/cmvn.ark")
count = stats[0, -1]
mean = stats[0, :-1] / count
spread = 1 / np.sqrt(np.maximum(stats[1, :-1] / count - mean**2, 1e-20))

graph = onnx.load(f"{folder}/fireredvad_aed.onnx").graph
named = {t.name: numpy_helper.to_array(t) for t in graph.initializer}
# The exporter gave the matrices numbers for names; they are in the order of use.
matrices = [named[n.input[1]] for n in graph.node if n.op_type == "MatMul"]
part = lambda name: named[f"model.dfsmn.{name}"]
filters = lambda name: [part(f"{name}.lookback_filter.weight"), part(f"{name}.lookahead_filter.weight")]

order = [mean, spread]
order += [matrices[0], part("fc1.0.bias"), matrices[1], part("fc2.0.bias"), *filters("fsmn1")]
for i in range(7):
    order += [matrices[2 + 2 * i], part(f"fsmns.{i}.fc1.0.bias"), matrices[3 + 2 * i], *filters(f"fsmns.{i}.fsmn")]
order += [matrices[16], part("dnns.0.bias"), matrices[17], named["model.out.bias"]]
with open(out, "wb") as file:
    for numbers in order:
        file.write(numbers.astype("<f4").tobytes())
