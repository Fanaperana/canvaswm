# shellcheck shell=bash
# Shared settings for the CanvasWM test VM scripts. Sourced, not executed.

VM_DIR="${CANVASWM_VM_DIR:-$HOME/canvaswm-vm}"
SHARE_DIR="$VM_DIR/share"
BASE_IMG="$VM_DIR/jammy-server-cloudimg-amd64.img"
DISK_IMG="$VM_DIR/disk.qcow2"
SEED_ISO="$VM_DIR/seed.iso"
SSH_KEY="$VM_DIR/id_ed25519"
MONITOR_SOCK="$VM_DIR/monitor.sock"
QMP_SOCK="$VM_DIR/qmp.sock"
SERIAL_LOG="$VM_DIR/serial.log"
QEMU_LOG="$VM_DIR/qemu.log"
PID_FILE="$VM_DIR/qemu.pid"
PROVISIONED_MARK="$VM_DIR/.provisioned"
SSH_PORT="${CANVASWM_VM_SSH_PORT:-2222}"
VM_RES_X="${CANVASWM_VM_XRES:-1280}"
VM_RES_Y="${CANVASWM_VM_YRES:-800}"
VM_CPUS="${CANVASWM_VM_CPUS:-4}"
VM_MEM="${CANVASWM_VM_MEM:-4G}"
IMG_URL="https://cloud-images.ubuntu.com/jammy/current/jammy-server-cloudimg-amd64.img"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

die() { echo "error: $*" >&2; exit 1; }
warn() { echo "warning: $*" >&2; }

vm_running() {
    [ -f "$PID_FILE" ] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null
}

# Print accel args. KVM strongly preferred; TCG fallback is very slow.
accel_args() {
    if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
        echo "-enable-kvm -cpu host"
    else
        warn "/dev/kvm not accessible (try: wsl -u root -- chmod 666 /dev/kvm). Falling back to TCG (slow)."
        echo "-accel tcg -cpu max"
    fi
}

# Common machine args (everything except display/gpu). Device order is kept
# identical between provisioning and normal boots so PCI slots (and thus NIC
# names) are stable.
common_qemu_args() {
    # shellcheck disable=SC2046
    printf '%s\n' \
        -name canvaswm-vm \
        -machine q35,vmport=off \
        $(accel_args) \
        -smp "$VM_CPUS" -m "$VM_MEM" \
        -drive "file=$DISK_IMG,if=virtio,format=qcow2,discard=unmap" \
        -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:${SSH_PORT}-:22" \
        -device virtio-net-pci,netdev=net0 \
        -fsdev "local,id=fs0,path=$SHARE_DIR,security_model=none" \
        -device virtio-9p-pci,fsdev=fs0,mount_tag=canvaswm \
        -device virtio-keyboard-pci \
        -device virtio-tablet-pci \
        -device virtio-rng-pci \
        -monitor "unix:$MONITOR_SOCK,server,nowait" \
        -qmp "unix:$QMP_SOCK,server,nowait" \
        -serial "file:$SERIAL_LOG"
}

# Send an HMP command to the running VM and print the reply (prompt/echo stripped).
hmp() {
    [ -S "$MONITOR_SOCK" ] || die "monitor socket $MONITOR_SOCK not found (is the VM running?)"
    printf '%s\n' "$*" | socat -t 2 - "UNIX-CONNECT:$MONITOR_SOCK" \
        | tr -d '\r' | sed -e 's/\x1b\[[0-9;]*[A-Za-z]//g' -e 's/\x1b[@-_]//g' \
        | grep -v -e '^QEMU .* monitor' -e '^(qemu)' || true
}

ssh_opts() {
    printf '%s\n' -i "$SSH_KEY" -p "$SSH_PORT" \
        -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR -o ConnectTimeout=5
}
