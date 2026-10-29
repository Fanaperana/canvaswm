#!/usr/bin/env bash
# Boot the CanvasWM test VM.
#   scripts/vm/run.sh [--nogl|--headless] [--sdl|--gtk] [--bg] [-- extra qemu args]
#     (default)   virtio-vga-gl (virgl) + SDL window with gl=on (works under WSLg)
#     --nogl      virtio-vga + SDL window (guest renders with llvmpipe)
#     --headless  virtio-vga, no window (-display none)
#     --sdl/--gtk override the UI. GTK+gl=on on native Wayland (WSLg) shows a
#                 black window, so --gtk with gl forces GDK_BACKEND=x11.
#     --bg        daemonize; pid in ~/canvaswm-vm/qemu.pid, stderr in qemu.log
set -euo pipefail
. "$(dirname "$0")/common.sh"

MODE=gl
UI=
BG=0
EXTRA=()
while [ $# -gt 0 ]; do
    case "$1" in
        --nogl) MODE=nogl ;;
        --headless) MODE=headless ;;
        --sdl) UI=sdl ;;
        --gtk) UI=gtk ;;
        --bg) BG=1 ;;
        --) shift; EXTRA=("$@"); break ;;
        -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
        *) die "unknown arg: $1" ;;
    esac
    shift
done

[ -f "$PROVISIONED_MARK" ] || die "VM not provisioned; run scripts/vm/setup.sh first"
vm_running && die "VM already running (pid $(cat "$PID_FILE"))"
mkdir -p "$SHARE_DIR"
[ -f "$SHARE_DIR/run-in-guest.sh" ] || install -m 755 "$SCRIPT_DIR/run-in-guest.sh" "$SHARE_DIR/run-in-guest.sh"
[ -x "$SHARE_DIR/canvaswm" ] || warn "no $SHARE_DIR/canvaswm staged; guest will just sit at a shell (run scripts/vm/stage.sh)"

# SDL by default: the GTK UI pushes its (initially 640x480) window size to the
# guest as the preferred mode, overriding xres/yres.
[ -n "$UI" ] || UI=sdl
if [ "$MODE" = gl ] && [ "$UI" = gtk ]; then export GDK_BACKEND=x11; fi
RES="xres=$VM_RES_X,yres=$VM_RES_Y,max_outputs=1"
case "$MODE" in
    gl)       GPU=(-device "virtio-vga-gl,$RES") DISP=(-display "$UI,gl=on") ;;
    nogl)     GPU=(-device "virtio-vga,$RES")    DISP=(-display "$UI") ;;
    headless) GPU=(-device "virtio-vga,$RES")    DISP=(-display none) ;;
esac
if [ "$MODE" != headless ] && [ -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
    warn "neither WAYLAND_DISPLAY nor DISPLAY set; the $UI window may fail to open"
fi

rm -f "$MONITOR_SOCK"
echo "$MODE-$UI" > "$VM_DIR/mode"   # read by screenshot.sh
mapfile -t ARGS < <(common_qemu_args)
CMD=(qemu-system-x86_64 "${ARGS[@]}" "${GPU[@]}" "${DISP[@]}" -pidfile "$PID_FILE" "${EXTRA[@]}")

echo ">> mode=$MODE ui=$UI  ssh: scripts/vm/ssh.sh  monitor: $MONITOR_SOCK  serial: $SERIAL_LOG"
if [ "$BG" = 1 ]; then
    setsid "${CMD[@]}" </dev/null >"$QEMU_LOG" 2>&1 &
    for _ in $(seq 50); do
        [ -S "$MONITOR_SOCK" ] && break
        kill -0 $! 2>/dev/null || { cat "$QEMU_LOG" >&2; die "QEMU exited early"; }
        sleep 0.1
    done
    echo ">> started in background (pid $!). QEMU stderr: $QEMU_LOG"
else
    exec "${CMD[@]}"
fi
