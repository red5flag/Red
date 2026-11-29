#!/usr/bin/env python3
"""Generate prompt_embeddings.json for clip-probe via ONNX Runtime.

The tract text encoder can't resolve the model's symbolic sequence_length
dim, so prompt embeddings are computed once here (CPU, batched) and cached
for the pure-Rust classify/embed path.

Usage: /tmp/clipvenv/bin/python embed_prompts.py
Run from crates/clip-probe/ (expects ./models/ and ./prompts.json).
"""

import json
import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer

HERE = Path(__file__).parent
MODELS = HERE / "models"
TEXT_MAX_LEN = 77
PAD_ID = 0  # must stay < EOS(49407): model pools at argmax(input_ids)
# = position of the max token id. Padding with EOS makes every pad position
# a max → argmax lands on a pad token → content-independent embeddings.
BOS_EOS = (49406, 49407)


def main() -> None:
    prompts = json.loads((HERE / "prompts.json").read_text())
    tk = Tokenizer.from_file(str(MODELS / "tokenizer.json"))
    sess = ort.InferenceSession(
        str(MODELS / "text_model.onnx"), providers=["CPUExecutionProvider"]
    )
    input_name = sess.get_inputs()[0].name

    # Tokenize all prompts, pad/truncate to TEXT_MAX_LEN with PAD_ID.
    batch = np.full((len(prompts), TEXT_MAX_LEN), PAD_ID, dtype=np.int64)
    for i, p in enumerate(prompts):
        ids = tk.encode(p["text"], add_special_tokens=True).ids
        ids = ids[:TEXT_MAX_LEN]
        batch[i, : len(ids)] = ids
        if len(ids) < TEXT_MAX_LEN:
            batch[i, len(ids)] = PAD_ID

    embs = sess.run(None, {input_name: batch})[0].astype(np.float32)

    # L2-normalize rows (matches Rust l2_normalize).
    norms = np.linalg.norm(embs, axis=1, keepdims=True)
    norms[norms == 0] = 1.0
    embs = embs / norms

    out = {
        "dim": int(embs.shape[1]),
        "prompts": [
            {"label": p["label"], "text": p["text"], "embedding": e.tolist()}
            for p, e in zip(prompts, embs)
        ],
    }
    (HERE / "prompt_embeddings.json").write_text(json.dumps(out))
    print(f"wrote prompt_embeddings.json: {len(prompts)} prompts, dim={embs.shape[1]}")


if __name__ == "__main__":
    sys.exit(main())
