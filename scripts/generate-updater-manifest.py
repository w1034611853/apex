#!/usr/bin/env python3
"""Generate a Tauri v2 latest.json manifest for a signed Windows NSIS release."""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
from urllib.parse import quote


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--nsis-dir", type=Path, help="Tauri NSIS bundle directory")
    source.add_argument("--exe", type=Path, help="Signed NSIS setup executable")
    parser.add_argument("--sig", type=Path, help="Updater signature; required with --exe")
    parser.add_argument("--tag", required=True, help="GitHub release tag, such as v0.2.0")
    parser.add_argument("--repo", default="w1034611853/apex", help="GitHub owner/repository")
    notes = parser.add_mutually_exclusive_group()
    notes.add_argument("--notes", default="", help="Release notes for the updater dialog")
    notes.add_argument("--notes-file", type=Path, help="UTF-8 release notes file")
    parser.add_argument("--output", type=Path, default=Path("latest.json"))
    args = parser.parse_args(argv)
    if args.nsis_dir is not None and args.sig is not None:
        parser.error("--sig can only be used with --exe")
    if args.exe is not None and args.sig is None:
        parser.error("--exe requires --sig")
    if not args.tag.strip() or args.tag.strip() == "v":
        parser.error("--tag must include a version")
    if not args.repo.strip("/") or "/" not in args.repo.strip("/"):
        parser.error("--repo must use owner/repository format")
    return parser, args


def signed_executable(args, parser):
    if args.exe is not None:
        return args.exe, args.sig
    installers = sorted(args.nsis_dir.glob("*-setup.exe"))
    if len(installers) != 1:
        parser.error(f"{args.nsis_dir}: expected exactly one *-setup.exe, found {len(installers)}")
    executable = installers[0]
    return executable, Path(str(executable) + ".sig")


def main(argv=None):
    parser, args = parse_args(argv)
    executable, signature_path = signed_executable(args, parser)
    if not executable.is_file():
        parser.error(f"{executable}: NSIS executable not found")
    if not signature_path.is_file():
        parser.error(f"{signature_path}: updater signature not found")
    signature = signature_path.read_text(encoding="utf-8").strip()
    if not signature:
        raise SystemExit(f"{signature_path}: updater signature is empty")
    notes = args.notes_file.read_text(encoding="utf-8") if args.notes_file else args.notes
    tag = args.tag.strip()
    repo = args.repo.strip("/")
    asset_name = executable.name.replace(" ", ".")
    manifest = {
        "version": tag[1:] if tag.startswith("v") else tag,
        "notes": notes,
        "pub_date": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "platforms": {
            "windows-x86_64": {
                "signature": signature,
                "url": f"https://github.com/{repo}/releases/download/{tag}/{quote(asset_name)}",
            }
        },
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {args.output} for {manifest['version']} ({executable.name})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
