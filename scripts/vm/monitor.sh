#!/usr/bin/env bash
# Run one HMP monitor command, e.g.:
#   scripts/vm/monitor.sh 'info status'
#   scripts/vm/monitor.sh 'mouse_move 100 100'   (absolute with virtio-tablet)
#   scripts/vm/monitor.sh 'mouse_button 1'       (1=left down, 0=release)
set -euo pipefail
. "$(dirname "$0")/common.sh"
[ $# -ge 1 ] || die "usage: $0 '<hmp command>'"
hmp "$*"
