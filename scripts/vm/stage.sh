#!/usr/bin/env bash
# Copy the compositor binary (+ guest launcher) into the VM share dir.
#   scripts/vm/stage.sh [--release] [--build]
#     --build  run `cargo build` first (CARGO_TARGET_DIR defaults to ~/canvaswm-target)
set -euo pipefail
. "$(dirname "$0")/common.sh"

PROFILE=debug
BUILD=0
for a in "$@"; do
    case "$a" in
        --release) PROFILE=release ;;
        --build) BUILD=1 ;;
        -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
        *) die "unknown arg: $a" ;;
    esac
done

TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/canvaswm-target}"
if [ "$BUILD" = 1 ]; then
    flag=(); [ "$PROFILE" = release ] && flag=(--release)
    (cd "$SCRIPT_DIR/../.." && CARGO_TARGET_DIR="$TARGET_DIR" cargo build "${flag[@]}")
fi

BIN="$TARGET_DIR/$PROFILE/canvaswm"
[ -x "$BIN" ] || die "$BIN not found (build with: CARGO_TARGET_DIR=$TARGET_DIR cargo build${PROFILE/debug/})"
mkdir -p "$SHARE_DIR"
# copy to temp name then rename so a running guest never sees a half-written file
cp "$BIN" "$SHARE_DIR/.canvaswm.tmp" && mv -f "$SHARE_DIR/.canvaswm.tmp" "$SHARE_DIR/canvaswm"
install -m 755 "$SCRIPT_DIR/run-in-guest.sh" "$SHARE_DIR/run-in-guest.sh"
install -m 644 "$SCRIPT_DIR/demo-config.toml" "$SHARE_DIR/config.toml"
echo ">> staged $BIN ($(du -h "$BIN" | cut -f1)) -> $SHARE_DIR/canvaswm"
