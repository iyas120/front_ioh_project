#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIST="${ROOT_DIR}/web_dist"

echo "=== [1/3] Build Dioxus 0.7 Web WASM + Tailwind CSS (release) ==="
(cd "${ROOT_DIR}/crates/mobile" && dx build --platform web --release)

PUBLIC_DIR="${ROOT_DIR}/target/dx/mobile/release/web/public"
if [[ ! -f "${PUBLIC_DIR}/index.html" ]]; then
    echo "ERROR: Expected Dioxus Web bundle at ${PUBLIC_DIR}/index.html" >&2
    exit 1
fi

echo "=== [2/3] Sync Web bundle -> ${WEB_DIST} ==="
rm -rf "${WEB_DIST}"
mkdir -p "${WEB_DIST}"
cp -r "${PUBLIC_DIR}/." "${WEB_DIST}/"

echo "=== [3/3] Build Rust Frontend Server (release) ==="
(cd "${ROOT_DIR}" && cargo build --release -p server)

echo ""
echo "Build produksi selesai!"
echo "  Binary : ${ROOT_DIR}/target/release/server"
echo "  Web UI : ${WEB_DIST}"
echo "  Run    : cd ${ROOT_DIR} && ./target/release/server"
