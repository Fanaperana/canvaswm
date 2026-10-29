#!/usr/bin/env bash
# ssh into the guest as `canvas` (port 2222, generated key, no host-key prompts).
#   scripts/vm/ssh.sh            # interactive shell
#   scripts/vm/ssh.sh 'cmd ...'  # run a command
set -euo pipefail
. "$(dirname "$0")/common.sh"
mapfile -t OPTS < <(ssh_opts)
exec ssh "${OPTS[@]}" canvas@127.0.0.1 "$@"
