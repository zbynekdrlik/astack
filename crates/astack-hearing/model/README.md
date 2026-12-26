# The network

`fireredvad_aed.bin` holds the weights of FireRedVAD's audio event detection model, by Xiaohongshu (Kaituo Xu, Wenpeng Li, Kai Huang, Kun Liu), https://github.com/FireRedTeam/FireRedVAD, commit c30ec49e8cc69642b0ee65362eba11b9d11c6e54, under the Apache License 2.0 in `LICENSE`. Its sources say: Copyright 2026 Xiaohongshu. (Author: Kaituo Xu, Wenpeng Li, Kai Huang, Kun Liu)

Whoever ships an application with this part ships both files of this folder with it, `LICENSE` and this one.

Changed: only the form. `convert.py` wrote the numbers of `fireredvad_aed.onnx` and `cmvn.ark`, not altered, one after the other as 32-bit floats, in the order in which `src/network.rs` reads them.
