#!/usr/bin/env bash
# Shut the VM down: ACPI powerdown, then hard quit after a timeout.
#   scripts/vm/stop.sh [--force]
set -euo pipefail
. "$(dirname "$0")/common.sh"
vm_running || { echo "VM not running"; rm -f "$PID_FILE"; exit 0; }
pid="$(cat "$PID_FILE")"
if [ "${1:-}" != --force ]; then
    # try a clean shutdown over ssh first, then ACPI
    "$SCRIPT_DIR/ssh.sh" 'sudo systemctl poweroff' >/dev/null 2>&1 || hmp system_powerdown >/dev/null
    for _ in $(seq 60); do kill -0 "$pid" 2>/dev/null || { echo "VM stopped"; exit 0; }; sleep 0.5; done
    warn "clean shutdown timed out, forcing"
fi
hmp quit >/dev/null || kill "$pid" 2>/dev/null || true
sleep 1
kill -0 "$pid" 2>/dev/null && kill -9 "$pid"
rm -f "$PID_FILE"
echo "VM stopped (forced)"
