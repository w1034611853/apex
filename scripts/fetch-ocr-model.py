#!/usr/bin/env python3
"""Fetch and pack the pinned PP-OCRv5 Mobile detector and recognizer for apex-vision."""
import argparse
import hashlib
from pathlib import Path
import struct
import subprocess

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = ROOT / "packs/ocr"
MODELS = (
    {
        "url": "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_mobile.onnx",
        "model_name": "ch_PP-OCRv5_rec_mobile.onnx",
        "model_size": 16_631_306,
        "model_sha256": "5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5",
        "packed_name": "ppocr_v5_mobile_rec.packed.bin",
        "packed_size": 4_509_351,
        "packed_sha256": "b5698e2431268370853846e15815cc2dcd4093bc7b846a155a684ddf23bec324",
    },
    {
        "url": "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx",
        "model_name": "ch_PP-OCRv5_det_mobile.onnx",
        "model_size": 4_819_576,
        "model_sha256": "4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae",
        "packed_name": "ppocr_v5_mobile_det.packed.bin",
        "packed_size": 1_372_481,
        "packed_sha256": "dc918b8f54a66fc375965cefa95cb106ec8d6759b4a89c2eaf2242adfec79a9f",
    },
)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify(data, size, expected, label):
    if len(data) != size or digest(data) != expected:
        raise SystemExit(f"{label}: unexpected size or SHA-256")


def download(spec, path):
    data = subprocess.check_output([
        "curl", "--fail", "--silent", "--show-error", "--location",
        "--retry", "3", "--max-time", "180", "--max-filesize", str(spec["model_size"]),
        "--write-out", "%{http_code}", spec["url"],
    ])
    if not data.endswith(b"200"):
        raise SystemExit(f"{spec['url']}: expected HTTP 200")
    data = data[:-3]
    verify(data, spec["model_size"], spec["model_sha256"], spec["url"])
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return data


def pack(spec, source, output):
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
    verify(data, spec["packed_size"], spec["packed_sha256"], f"packed {spec['packed_name']}")
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_suffix(output.suffix + ".tmp")
    temporary.write_bytes(data)
    temporary.replace(output)
    print(f"{spec['packed_name']}: {len(data)} bytes, {count} packed tensors, SHA-256 verified")


def check_embedded(exe):
    binary = exe.read_bytes()
    build = exe.parent / "build"
    outputs = [*build.glob("apex-vision/*/out"), *build.glob("apex-vision-*/out")]
    for spec in MODELS:
        found = False
        for out in outputs:
            path = out / spec["packed_name"]
            if not path.is_file():
                continue
            data = path.read_bytes()
            if not data:
                continue
            found = True
            verify(data, spec["packed_size"], spec["packed_sha256"], str(path))
            if data in binary:
                print(f"{spec['packed_name']}: {len(data)} bytes embedded in {exe.name} from {path}")
                break
        else:
            if not found:
                raise SystemExit(f"{build}: no usable {spec['packed_name']} from apex-vision to compare with {exe.name}")
            raise SystemExit(f"{exe}: missing embedded {spec['packed_name']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--check-embedded", type=Path, metavar="EXE")
    args = parser.parse_args()
    if args.check_embedded:
        return check_embedded(args.check_embedded)

    for spec in MODELS:
        source = args.output / spec["model_name"]
        packed = args.output / spec["packed_name"]
        if packed.is_file():
            data = packed.read_bytes()
            verify(data, spec["packed_size"], spec["packed_sha256"], str(packed))
            print(f"{spec['packed_name']}: cached {len(data)} bytes, SHA-256 verified")
            continue
        if source.is_file():
            verify(source.read_bytes(), spec["model_size"], spec["model_sha256"], str(source))
        else:
            download(spec, source)
            print(f"{spec['model_name']}: {spec['model_size']} bytes, SHA-256 verified")
        pack(spec, source, packed)


if __name__ == "__main__":
    main()
