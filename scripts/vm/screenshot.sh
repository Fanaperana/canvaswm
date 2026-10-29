#!/usr/bin/env bash
# Grab the VM's screen and save it as PNG.
#   scripts/vm/screenshot.sh out.png
# --nogl/--headless: HMP `screendump` (exact guest framebuffer).
# GL mode (virgl): QEMU 6.2's screendump can't read virgl scanouts (it returns a
# "Display output is not active" placeholder), so we capture the QEMU window
# on the Windows desktop instead via powershell.exe (window is raised first).
set -euo pipefail
. "$(dirname "$0")/common.sh"
[ $# -eq 1 ] || die "usage: $0 <out.png>"
OUT="$1"
case "$OUT" in /*) ;; *) OUT="$PWD/$OUT" ;; esac
MODE="$(cat "$VM_DIR/mode" 2>/dev/null || echo unknown)"

PPM="$VM_DIR/screendump.$$.ppm"
rm -f "$PPM"
reply="$(hmp "screendump $PPM")"
for _ in $(seq 50); do
    [ -s "$PPM" ] && pnmfile "$PPM" >/dev/null 2>&1 && break
    sleep 0.1
done
[ -s "$PPM" ] || die "screendump produced no file. monitor said: $reply"
sleep 0.1
read -r W H < <(pnmfile "$PPM" | sed -E 's/.*, ([0-9]+) by ([0-9]+).*/\1 \2/')

if [[ "$MODE" == gl-* ]]; then
    rm -f "$PPM"
    command -v powershell.exe >/dev/null || die "GL mode needs powershell.exe (WSL interop) for window capture"
    WIN_OUT="$(wslpath -w "$OUT")"
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(wslpath -w "$SCRIPT_DIR/capture-window.ps1")" \
        -Out "$WIN_OUT" -Width "$W" -Height "$H" | tr -d '\r'
    exit "${PIPESTATUS[0]}"
fi

pnmtopng "$PPM" > "$OUT" 2>/dev/null || die "pnmtopng failed"
rm -f "$PPM"
echo "$OUT (${W}x${H})"
