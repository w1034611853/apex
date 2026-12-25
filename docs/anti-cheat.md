# Apex Replay anti-cheat policy

Adapted from [replayed](../THIRD_PARTY_NOTICES.md). Record video through
Windows Graphics Capture and audio through WASAPI loopback or microphone.
GPU textures may pass directly to the Media Foundation encoder. Derive Apex
telemetry from visible frames and saved recordings. Keep review data local.

Never inject code or overlays into games, hook APIs, inspect or modify another
process's memory, synthesize input, monitor keystrokes, install drivers or
write game files. Keep any future indicator in an independent desktop window.
No game watcher or upstream game feed is included.

## Verification

Run `bash scripts/check-forbidden-apis.sh` from the repository root. It scans
Rust and helper scripts, restricts window operations and checks sensitive
Windows feature groups against manifest owners. Review changes to exceptions
alongside their call sites. The upstream process enumeration assertion applied
only to its omitted events crate.

Before distributing Windows binaries, run
`python3 scripts/check-pe-imports.py --allow scripts/pe-imports-allowlist.txt path/to/app.exe`
on each shipping PE image. Inspect normal and delay imports with `--list`.
The inherited allowlist is empty. Revalidate each exception
against the actual Apex build and remove unused allowances before release.
Investigate dependency changes before accepting new imports.

Source scans can miss indirect calls. PE imports and string scans cannot
prove runtime behavior or guarantee anti-cheat acceptance. Review dynamic
loading and dependencies manually and verify recording on Windows.
