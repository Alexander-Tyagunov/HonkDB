#!/usr/bin/env python3
"""Makes the file of the model in crates/lobster-meaning from the public one.

    scripts/meaning-model.py FOLDER

FOLDER has `model.safetensors` and `vocab.txt` of sentence-transformers/all-MiniLM-L6-v2 on Hugging Face, at the revision below. The script
checks their sums. Each row of a matrix becomes a 32-bit scale and one number from -127 to 127 for each weight.
"""
import array
import hashlib
import json
import pathlib
import struct
import sys

REVISION = "1110a243fdf4706b3f48f1d95db1a4f5529b4d41"
SUMS = {
    "model.safetensors": "53aa51172d142c89d9012cce15ae4d6cc0ca6895895114379cacb4fab128d9db",
    "vocab.txt": "07eced375cec144d27c900241f3e339478dec958f92fddbc551f295c992038a3",
}
# A longer text loses its end, so the other positions are not in the file.
POSITIONS = 256


def main(folder):
    files = {}
    for name, expected in SUMS.items():
        files[name] = (pathlib.Path(folder) / name).read_bytes()
        if hashlib.sha256(files[name]).hexdigest() != expected:
            sys.exit(f"{name} is not the file of the revision {REVISION}")
    weights = files["model.safetensors"]
    start = 8 + struct.unpack("<Q", weights[:8])[0]
    parts = json.loads(weights[8:start])

    def read(name):
        part = parts[name]
        first, end = part["data_offsets"]
        numbers = array.array("f", weights[start + first:start + end])
        if sys.byteorder == "big":
            numbers.byteswap()
        return numbers, part["shape"]

    out = bytearray()

    def floats(numbers):
        out.extend(struct.pack(f"<{len(numbers)}f", *numbers))

    def matrix(name, rows=None):
        numbers, (all_rows, columns) = read(name)
        rows = rows or all_rows
        scales, small = [], array.array("b")
        for row in range(rows):
            line = numbers[row * columns:(row + 1) * columns]
            scale = max(map(abs, line)) / 127 or 1.0
            scales.append(scale)
            small.extend(round(weight / scale) for weight in line)
        floats(scales)
        out.extend(small.tobytes())

    def dense(name):
        matrix(f"{name}.weight")
        floats(read(f"{name}.bias")[0])

    def norm(name):
        floats(read(f"{name}.weight")[0])
        floats(read(f"{name}.bias")[0])

    matrix("embeddings.word_embeddings.weight")
    matrix("embeddings.position_embeddings.weight", POSITIONS)
    floats(read("embeddings.token_type_embeddings.weight")[0][:384])
    norm("embeddings.LayerNorm")
    for number in range(6):
        layer = f"encoder.layer.{number}"
        for part in ("query", "key", "value"):
            dense(f"{layer}.attention.self.{part}")
        dense(f"{layer}.attention.output.dense")
        dense(f"{layer}.intermediate.dense")
        dense(f"{layer}.output.dense")
        norm(f"{layer}.attention.output.LayerNorm")
        norm(f"{layer}.output.LayerNorm")
    out.extend(files["vocab.txt"])
    target = pathlib.Path(__file__).parent.parent / "crates/lobster-meaning/src/model.bin"
    target.write_bytes(out)
    print(f"wrote {target.name}, {len(out)} bytes, SHA-256 {hashlib.sha256(out).hexdigest()}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
