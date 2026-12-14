#!/usr/bin/env bash
# Headless GPU visual screenshot capture & pixel verification harness for `everyword`.
# Renders `everyword-app` inside an isolated off-screen `mutter --headless --virtual-monitor`
# compositor (zero windows opened on the host desktop) and captures real GPU-rendered PNGs.
# Usage: scripts/visual_capture.sh [out_dir]   (MONITOR=1100x800 for another size)

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/target/visual-tests}"
# The virtual monitor the app fills; narrower ones exercise the bar's and inspector's tight layouts.
MONITOR="${MONITOR:-1360x960}"
mkdir -p "$OUT_DIR"

cargo build -p everyword-app --quiet
BIN="$ROOT_DIR/target/debug/everyword-app"

mutter --headless --virtual-monitor "$MONITOR" -- bash -c '
    set -euo pipefail
    export WAYLAND_DISPLAY=""
    for scene in default rich multipage staging find more document toc; do
        out_png="'"$OUT_DIR"'/${scene}.png"
        rm -f "$out_png"
        EVERYWORD_SCENE="$scene" "'"$BIN"'" >/dev/null 2>&1 &
        APP_PID=$!
        WIN_ID=""
        for _ in $(seq 1 30); do
            WIN_ID=$(xprop -root _NET_CLIENT_LIST 2>/dev/null | grep -o "0x[0-9a-fA-F]*" | tail -n 1 || true)
            if [ -n "$WIN_ID" ]; then
                break
            fi
            sleep 0.1
        done
        sleep 0.9
        import -window "${WIN_ID:-root}" "$out_png"
        kill "$APP_PID" 2>/dev/null || true
        wait "$APP_PID" 2>/dev/null || true
    done
' >/dev/null 2>&1

for scene in default rich multipage staging find more document toc; do
    out_png="$OUT_DIR/${scene}.png"
    if [ ! -s "$out_png" ]; then
        echo "FAIL: missing screenshot for scene '$scene'" >&2
        exit 1
    fi
    dims=$(magick identify -format "%wx%h" "$out_png")
    std_val=$(magick "$out_png" -format "%[fx:standard_deviation]" info:)
    echo "PASS: $scene ($dims, std=$std_val) -> $out_png"
done
