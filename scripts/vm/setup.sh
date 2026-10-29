#!/usr/bin/env bash
# Idempotently create and provision the CanvasWM test VM (Ubuntu 22.04 guest).
#   scripts/vm/setup.sh               # create + provision if needed
#   scripts/vm/setup.sh --reprovision # throw away disk.qcow2 and provision again
set -euo pipefail
. "$(dirname "$0")/common.sh"

REPROVISION=0
for a in "$@"; do
    case "$a" in
        --reprovision) REPROVISION=1 ;;
        -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
        *) die "unknown arg: $a" ;;
    esac
done

for t in qemu-system-x86_64 qemu-img cloud-localds socat ssh-keygen; do
    command -v "$t" >/dev/null || die "missing $t (apt install qemu-system-x86 qemu-utils cloud-image-utils socat openssh-client)"
done

mkdir -p "$VM_DIR" "$SHARE_DIR"
vm_running && die "VM is running (pid $(cat "$PID_FILE")); stop it first (scripts/vm/stop.sh)"

# 1. Base image
if [ ! -s "$BASE_IMG" ]; then
    echo ">> downloading $IMG_URL"
    curl -fL --retry 3 -o "$BASE_IMG.part" "$IMG_URL"
    mv "$BASE_IMG.part" "$BASE_IMG"
fi

# 2. SSH key
if [ ! -f "$SSH_KEY" ]; then
    echo ">> generating ssh key $SSH_KEY"
    ssh-keygen -q -t ed25519 -N '' -C canvaswm-vm -f "$SSH_KEY"
fi

# 3. Overlay disk
if [ "$REPROVISION" = 1 ]; then
    rm -f "$DISK_IMG" "$PROVISIONED_MARK"
fi
if [ ! -f "$DISK_IMG" ]; then
    echo ">> creating overlay $DISK_IMG"
    qemu-img create -q -f qcow2 -F qcow2 -b "$BASE_IMG" "$DISK_IMG" 20G
    rm -f "$PROVISIONED_MARK"
fi

# 4. Guest-side helper in the share dir
install -m 755 "$SCRIPT_DIR/run-in-guest.sh" "$SHARE_DIR/run-in-guest.sh"

# 5. First boot with cloud-init
if [ -f "$PROVISIONED_MARK" ]; then
    echo ">> already provisioned ($PROVISIONED_MARK). Use --reprovision to redo."
    exit 0
fi

PUBKEY="$(cat "$SSH_KEY.pub")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
sed "s|@SSH_PUBKEY@|$PUBKEY|" "$SCRIPT_DIR/user-data.in" > "$tmp/user-data"
printf 'instance-id: canvaswm-vm-%s\nlocal-hostname: canvaswm-vm\n' "$(date +%s)" > "$tmp/meta-data"
cloud-localds "$SEED_ISO" "$tmp/user-data" "$tmp/meta-data"

echo ">> provisioning boot (headless; follow with: tail -f $SERIAL_LOG)"
: > "$SERIAL_LOG"
rm -f "$MONITOR_SOCK"
mapfile -t ARGS < <(common_qemu_args)
timeout 45m qemu-system-x86_64 "${ARGS[@]}" \
    -device virtio-vga \
    -display none \
    -drive "file=$SEED_ISO,if=virtio,format=raw,readonly=on" \
    || die "provisioning QEMU exited with error / timed out; see $SERIAL_LOG"

if grep -q CANVASWM_PROVISION_DONE "$SERIAL_LOG"; then
    touch "$PROVISIONED_MARK"
    echo ">> provisioning finished OK"
    grep -E 'Cloud-init v.* finished|WARNING|Failed' "$SERIAL_LOG" | tail -n 20 || true
else
    die "provisioning did not reach the end marker; see $SERIAL_LOG"
fi
