#!/bin/bash
# Runs INSIDE the guest (from ~/.bash_profile on tty1, or manually).
# Starts the staged compositor once; logs to /tmp/canvaswm.log and (live) to
# /mnt/canvaswm/canvaswm-guest.log; drops back to the shell when it exits.
#
# Optional, in the share dir:
#   env            sourced before launch (e.g. RUST_LOG=debug, extra vars)
#   canvaswm.args  extra command-line args (one line, word-split)
SHARE=/mnt/canvaswm
LOG=/tmp/canvaswm.log
SHARE_LOG="$SHARE/canvaswm-guest.log"

export RUST_LOG="${RUST_LOG:-info,smithay=warn}"
export RUST_BACKTRACE="${RUST_BACKTRACE:-1}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
[ -f "$SHARE/env" ] && set -a && . "$SHARE/env" && set +a
ARGS=()
[ -f "$SHARE/canvaswm.args" ] && read -r -a ARGS < "$SHARE/canvaswm.args"
# Demo config (staged by stage.sh) autostarts its own windows.
if [ -f "$SHARE/config.toml" ]; then
    export CANVASWM_CONFIG="$SHARE/config.toml"
    ARGS+=(--no-spawn)
fi

{
    echo "=== canvaswm start $(date -Is) on $(tty) ==="
    echo "kernel: $(uname -r)  XDG_SESSION_ID=${XDG_SESSION_ID:-} XDG_SEAT=${XDG_SEAT:-} XDG_VTNR=${XDG_VTNR:-}"
    echo "RUST_LOG=$RUST_LOG args: ${ARGS[*]}"
} > "$LOG"
cp "$LOG" "$SHARE_LOG" 2>/dev/null

"$SHARE/canvaswm" "${ARGS[@]}" 2>&1 | tee -a "$LOG" >> "$SHARE_LOG"
rc=${PIPESTATUS[0]}

echo "=== canvaswm exited with status $rc at $(date -Is) ===" >> "$LOG"
cp "$LOG" "$SHARE_LOG" 2>/dev/null
sync
echo "canvaswm exited with status $rc (log: $LOG, also $SHARE_LOG)"
exit 0
