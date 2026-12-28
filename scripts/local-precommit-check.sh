#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

llvm_mingw_bin="/Volumes/WD_1TBSSD/.dev-env/llvm-mingw/bin"
if [ -d "$llvm_mingw_bin" ]; then
  export PATH="$llvm_mingw_bin:$PATH"
fi

echo "==> Embedded map and OCR assets"
python3 scripts/fetch-map-assets.py
python3 scripts/fetch-ocr-model.py

echo "==> Rust workspace tests"
cargo test --workspace

echo "==> Tauri tests"
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml

echo "==> Frontend tests and build"
(
  cd apps/desktop
  npm ci
  npm test
  npm run build
)

echo "==> Forbidden API source check"
bash scripts/check-forbidden-apis.sh

echo "==> Rust workspace Windows cross-check"
cargo check --workspace --tests --target x86_64-pc-windows-gnu

echo "==> Tauri Windows cross-check"
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml --tests --target x86_64-pc-windows-gnu

echo "==> All local pre-commit checks passed"
