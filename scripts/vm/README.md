# CanvasWM test VM (QEMU, DRM/KMS backend)

These scripts run CanvasWM on a real DRM/KMS + libinput + libseat (logind) stack inside an
Ubuntu 22.04 (jammy) QEMU guest. The guest matches the WSL Ubuntu 22.04 build
environment, so the dynamically linked binary built in WSL runs unchanged.
All scripts are bash and run **inside WSL**. Images live in `~/canvaswm-vm/`, not in the repo.

## One-time setup

    sudo apt install qemu-system-x86 qemu-system-gui qemu-utils cloud-image-utils socat netpbm
    scripts/vm/setup.sh                 # download image, overlay disk, provision via cloud-init (~2 min)
    scripts/vm/setup.sh --reprovision   # start over with a fresh disk

What setup leaves you with:

- A guest user `canvas` (password `canvas`, passwordless sudo, in groups video/input/render).
- Autologin on tty1, which creates a logind session on seat0.
- The host dir `~/canvaswm-vm/share/` mounted at `/mnt/canvaswm` (9p, read-write).

Cloud-init is disabled once provisioning finishes. Boots after that take about 6 seconds.

## Dev loop

    CARGO_TARGET_DIR=~/canvaswm-target cargo build
    scripts/vm/stage.sh [--release] [--build]   # copy binary + run-in-guest.sh into the share
    scripts/vm/run.sh --bg                      # boot; tty1 autologin starts canvaswm
    cat ~/canvaswm-vm/share/canvaswm-guest.log  # compositor log (written live)
    scripts/vm/screenshot.sh /tmp/shot.png
    scripts/vm/stop.sh                          # clean poweroff (--force to kill)

On tty1, `~/.bash_profile` runs `/mnt/canvaswm/run-in-guest.sh` once, as long as
`/mnt/canvaswm/canvaswm` exists and `~/no-autostart` does not. When the
compositor exits you get a shell back; it is not restarted. To run it again, use
`/mnt/canvaswm/run-in-guest.sh` on tty1. To skip autostart, run `scripts/vm/ssh.sh touch no-autostart`.

Two optional files in the share dir are read at launch:

- `env` is sourced first, for example `RUST_LOG=debug`.
- `canvaswm.args` holds extra arguments on one line.

## run.sh modes

| flag | GPU device | display | guest GL | `screendump` |
|---|---|---|---|---|
| (default) | `virtio-vga-gl` (virgl) | SDL window, `gl=on` | virgl (host GPU via WSLg) | placeholder only, so screenshot.sh captures the window instead |
| `--nogl` | `virtio-vga` | SDL window | llvmpipe / kms_swrast | works |
| `--headless` | `virtio-vga` | none | llvmpipe | works |

- `--gtk` switches to the GTK UI. Two catches: GTK pushes its window size to the guest as the preferred mode (it starts at 640x480), and on WSLg's native Wayland GTK+`gl=on` shows a black window. For that reason `--gtk` in GL mode sets `GDK_BACKEND=x11`. SDL is the default because it has neither problem.
- `--bg` runs QEMU in the background. Its pid goes to `~/canvaswm-vm/qemu.pid` and its stderr to `~/canvaswm-vm/qemu.log`.
- Anything after `--` is passed to QEMU as extra arguments.
- The resolution defaults to 1280x800. Override it with `CANVASWM_VM_XRES` and `CANVASWM_VM_YRES`.

These are available in every mode:

- **HMP monitor** on `~/canvaswm-vm/monitor.sock`, for example `scripts/vm/monitor.sh 'info status'`.
- **Serial console log** in `~/canvaswm-vm/serial.log`.
- **ssh**: `scripts/vm/ssh.sh [cmd]` connects to port 2222 on 127.0.0.1.

### Screenshots in GL mode
QEMU 6.2 can't `screendump` a virgl scanout; you get "Display output is not active". In GL
mode, `screenshot.sh` therefore runs `capture-window.ps1` through `powershell.exe`. That script raises the
QEMU window on the Windows desktop, grabs it, and crops it to the guest framebuffer. The window
must be on-screen; anything covering it ends up in the image. Use `--nogl` or `--headless`
when you need exact, unattended screenshots.

## Input helpers

    scripts/vm/sendkey.sh ctrl-alt-f2 ret        # one HMP sendkey per arg
    scripts/vm/sendkey.sh --type 'foot'          # type text
    scripts/vm/monitor.sh 'mouse_move 640 400'   # virtio-tablet = absolute pointer
    scripts/vm/monitor.sh 'mouse_button 1'; scripts/vm/monitor.sh 'mouse_button 0'

The input devices are `virtio-keyboard-pci` and `virtio-tablet-pci`. libinput shows them as
"QEMU Virtio Keyboard" and "QEMU Virtio Tablet". The q35 machine also has the PS/2 keyboard and mouse.

## Handy guest tools
`kmscube` (KMS/GBM/EGL smoke test; run it with stdin as a pipe, not /dev/null), `modetest`,
`libinput debug-events`, `weston`, `foot`, `xterm`, `strace`, `gdb`.
