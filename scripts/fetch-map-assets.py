#!/usr/bin/env python3
"""Fetch pinned, north-up Apex Wiki PNGs. --check downloads in memory."""
import argparse
import hashlib
from pathlib import Path
import struct
import subprocess

MAPS = {
    "e_district": ("https://apexlegends.wiki.gg/images/E-District.png?3986c7", 2048,
        "a0fa1cd563b296dc72ff26d2b0aef8731a5ea13e233b60c4403ceaa9244fe153"),
    "storm_point": ("https://apexlegends.wiki.gg/images/Storm_Point_MU2.png?bb9dfe", 2048,
        "433801d3dddac75f21ec04aea277e39695b0f5f784a84df58544f49a3fe53ce7"),
    "worlds_edge": ("https://apexlegends.wiki.gg/images/World%27s_Edge_MU5.png?40d26a", 4096,
        "0edaa0d0278a656ce32d0c90ef9adb766dd74a1c33b22d3efe8ddd05d415fbe3"),
}


def check_embedded(exe: Path):
    """Compare the executable with the JPEGs produced by apex-pipeline's build.rs."""
    binary = exe.read_bytes()
    build = exe.parent / "build"
    # Cargo 1.101 puts the hash in a subdirectory. Older versions append
    # it to the crate name. Cached profiles can contain both layouts.
    outputs = [*build.glob("apex-pipeline/*/out"), *build.glob("apex-pipeline-*/out")]
    for name in MAPS:
        found_jpeg = False
        for out in outputs:
            path = out / f"{name}.jpg"
            if not path.is_file():
                continue
            data = path.read_bytes()
            if not (data.startswith(b"\xff\xd8") and data.endswith(b"\xff\xd9")):
                continue
            found_jpeg = True
            if data in binary:
                print(f"{name}: {len(data)} JPEG bytes in {exe.name} from {path}")
                break
        else:
            if not found_jpeg:
                raise SystemExit(f"{build}: no usable {name}.jpg from apex-pipeline to compare with {exe.name}")
            raise SystemExit(f"{exe}: missing embedded map {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--output", type=Path, default=Path(__file__).resolve().parents[1]
                        / "packs/s2026-ranked/maps")
    parser.add_argument("--check-embedded", type=Path, metavar="EXE")
    args = parser.parse_args()
    if args.check_embedded:
        return check_embedded(args.check_embedded)
    for name, (url, side, digest) in MAPS.items():
        data = subprocess.check_output([
            "curl", "--fail", "--silent", "--show-error", "--max-time", "60",
            "--max-filesize", "33554432", "--write-out", "%{http_code}", url,
        ])
        if not data.endswith(b"200") or not data.startswith(b"\x89PNG\r\n\x1a\n"):
            raise SystemExit(f"{url}: expected HTTP 200 PNG")
        data = data[:-3]
        if (struct.unpack(">II", data[16:24]) != (side, side)
                or hashlib.sha256(data).hexdigest() != digest):
            raise SystemExit(f"{url}: unexpected dimensions or SHA-256")
        if not args.check:
            args.output.mkdir(parents=True, exist_ok=True)
            (args.output / f"{name}.png").write_bytes(data)
        print(f"{name}: {side}x{side} SHA-256 verified")


if __name__ == "__main__":
    main()
