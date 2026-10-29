#!/usr/bin/env bash
# Send keys to the VM via HMP `sendkey`.
#   scripts/vm/sendkey.sh ctrl-alt-f2 ret        # each arg is one chord (QEMU key names)
#   scripts/vm/sendkey.sh --type 'echo hi'       # type a string (then add `ret` yourself)
# Key names: a..z 0..9 ret spc tab esc backspace up down left right f1..f12
#            shift ctrl alt meta_l minus equal comma dot slash ...  (HMP: sendkey <tab>)
set -euo pipefail
. "$(dirname "$0")/common.sh"
[ $# -ge 1 ] || die "usage: $0 <keys...> | --type <string>"

char_key() {
    local c="$1"
    case "$c" in
        [a-z0-9]) echo "$c" ;;
        [A-Z]) echo "shift-$(echo "$c" | tr 'A-Z' 'a-z')" ;;
        ' ') echo spc ;;  '-') echo minus ;;  '_') echo shift-minus ;;
        '=') echo equal ;; '+') echo shift-equal ;; '.') echo dot ;;
        ',') echo comma ;; '/') echo slash ;; '?') echo shift-slash ;;
        ';') echo semicolon ;; ':') echo shift-semicolon ;;
        "'") echo apostrophe ;; '"') echo shift-apostrophe ;;
        '\') echo backslash ;; '|') echo shift-backslash ;;
        '[') echo bracket_left ;; ']') echo bracket_right ;;
        '{') echo shift-bracket_left ;; '}') echo shift-bracket_right ;;
        '!') echo shift-1 ;; '@') echo shift-2 ;; '#') echo shift-3 ;; '$') echo shift-4 ;;
        '%') echo shift-5 ;; '^') echo shift-6 ;; '&') echo shift-7 ;; '*') echo shift-8 ;;
        '(') echo shift-9 ;; ')') echo shift-0 ;; '~') echo shift-grave_accent ;;
        '`') echo grave_accent ;; '<') echo shift-comma ;; '>') echo shift-dot ;;
        *) die "don't know how to type '$c'" ;;
    esac
}

if [ "$1" = --type ]; then
    shift
    s="$*"
    for ((i = 0; i < ${#s}; i++)); do
        hmp "sendkey $(char_key "${s:i:1}")" >/dev/null
    done
else
    for k in "$@"; do
        out="$(hmp "sendkey $k")"
        [ -n "$(echo "$out" | tr -d '[:space:]')" ] && echo "$out" >&2
        sleep 0.05
    done
fi
