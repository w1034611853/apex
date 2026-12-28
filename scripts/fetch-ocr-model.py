#!/usr/bin/env python3
"""Fetch and pack the pinned PP-OCRv5 Mobile recognizer for apex-vision."""
import argparse
import hashlib
from pathlib import Path
import struct
import subprocess

MODEL_URL = "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_mobile.onnx"
MODEL_NAME = "ch_PP-OCRv5_rec_mobile.onnx"
MODEL_SIZE = 16_631_306
MODEL_SHA256 = "5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5"
PACKED_NAME = "ppocr_v5_mobile_rec.packed.bin"
PACKED_SIZE = 4_509_351
PACKED_SHA256 = "b5698e2431268370853846e15815cc2dcd4093bc7b846a155a684ddf23bec324"
ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = ROOT / "packs/ocr"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify(data, size, expected, label):
    if len(data) != size or digest(data) != expected:
        raise SystemExit(f"{label}: unexpected size or SHA-256")


def download(path):
    data = subprocess.check_output([
        "curl", "--fail", "--silent", "--show-error", "--location",
        "--retry", "3", "--max-time", "180", "--max-filesize", str(MODEL_SIZE),
        "--write-out", "%{http_code}", MODEL_URL,
    ])
    if not data.endswith(b"200"):
        raise SystemExit(f"{MODEL_URL}: expected HTTP 200")
    data = data[:-3]
    verify(data, MODEL_SIZE, MODEL_SHA256, MODEL_URL)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return data


def pack(source, output):
    try:
        import numpy as np
        import onnx
        from onnx import numpy_helper
    except ImportError as error:
        raise SystemExit(
            "Packing requires the verified Python dependencies: "
            "python -m pip install numpy==2.5.5 onnx==1.24.0"
        ) from error

    model = onnx.load(str(source))
    packed = bytearray()
    count = 0
    for index, tensor in enumerate(model.graph.initializer):
        array = numpy_helper.to_array(tensor)
        if array.dtype != np.float32 or array.ndim not in (2, 4) or array.size < 1024:
            continue
        axes = (1, 2, 3) if array.ndim == 4 else (0,)
        scale = np.maximum(np.abs(array).max(axis=axes, keepdims=True) / 127, 1e-12)
        quantized = np.rint(array / scale).astype("i1")
        packed += struct.pack("<III", index, scale.size, quantized.size)
        packed += scale.astype("<f4").tobytes() + quantized.tobytes()
        count += 1
        tensor.CopyFrom(numpy_helper.from_array(quantized * scale, tensor.name))

    for tensor in model.graph.initializer:
        array = numpy_helper.to_array(tensor)
        if array.dtype == np.float32 and array.ndim in (2, 4) and array.size >= 1024:
            tensor.ClearField("raw_data")
    protobuf = model.SerializeToString(deterministic=True)
    data = struct.pack("<II", len(protobuf), count) + protobuf + packed
    verify(data, PACKED_SIZE, PACKED_SHA256, "packed PP-OCRv5 model")
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_suffix(output.suffix + ".tmp")
    temporary.write_bytes(data)
    temporary.replace(output)
    print(f"{PACKED_NAME}: {len(data)} bytes, {count} packed tensors, SHA-256 verified")


def check_embedded(exe):
    binary = exe.read_bytes()
    build = exe.parent / "build"
    outputs = [*build.glob("apex-vision/*/out"), *build.glob("apex-vision-*/out")]
    found = False
    for out in outputs:
        path = out / PACKED_NAME
        if not path.is_file():
            continue
        data = path.read_bytes()
        if not data:
            continue
        found = True
        verify(data, PACKED_SIZE, PACKED_SHA256, str(path))
        if data in binary:
            print(f"{PACKED_NAME}: {len(data)} bytes embedded in {exe.name} from {path}")
            return
    if not found:
        raise SystemExit(f"{build}: no usable {PACKED_NAME} from apex-vision to compare with {exe.name}")
    raise SystemExit(f"{exe}: missing embedded PP-OCRv5 model")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--check-embedded", type=Path, metavar="EXE")
    args = parser.parse_args()
    if args.check_embedded:
        return check_embedded(args.check_embedded)

    source = args.output / MODEL_NAME
    packed = args.output / PACKED_NAME
    if packed.is_file():
        data = packed.read_bytes()
        verify(data, PACKED_SIZE, PACKED_SHA256, str(packed))
        print(f"{PACKED_NAME}: cached {len(data)} bytes, SHA-256 verified")
        return
    if source.is_file():
        verify(source.read_bytes(), MODEL_SIZE, MODEL_SHA256, str(source))
    else:
        download(source)
        print(f"{MODEL_NAME}: {MODEL_SIZE} bytes, SHA-256 verified")
    pack(source, packed)


if __name__ == "__main__":
    main()
