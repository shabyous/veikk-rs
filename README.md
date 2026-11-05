# veikk-rs

Wayland-native, open-source userspace driver for **VEIKK A15 Pro** and
**VEIKK HK860** graphics tablets, written in Rust.

The proprietary `veikk-tablet-bin` driver is a Qt5 application that depends on
X11/Xrandr/Xi. `veikk-rs` talks to the tablet's vendor HID interface directly
through `/dev/hidraw` and emits standard Linux input events through
`/dev/uinput`. It does not use X11, XWayland, libusb, or any GUI toolkit, so it
works the same on GNOME Wayland, KDE Plasma Wayland, Sway, Hyprland, and X11.

## Status

The 13-byte report protocol was reverse-engineered from the shipped vendor
binary and **verified against a live A15 Pro (VID `0x2feb`, PID `0x0006`)**:

- pen position, pressure, tilt, tip and both side buttons
- pressure calibration: raw maximum 8182, mapped to the 0..8191 range
- tilt calibration: raw range ±80, zero offset at a vertical pen
- 12 physical keys (1 bit per key, press/release)
- dial with two directions
- initialization report and command acknowledgements
- full active area: 50800 × 31750 units (254 × 158.75 mm)

HK860 (PID `0x0020`) shares the protocol and is supported through the device
registry; its dimensions are still marked unverified until measured on
hardware.

Live capture evidence and the end-to-end uinput test are recorded in
[`docs/verification.md`](docs/verification.md).

## Supported devices

| Device | VID | PID | Keys | Dial | Status |
|--------|-----|-----|------|------|--------|
| VEIKK A15 Pro | `0x2feb` | `0x0006` | 12 | yes | verified |
| VEIKK HK860 | `0x2feb` | `0x0020` | 10 | yes | supported, dimensions unverified |

New PIDs that use the same protocol can be added to
[`config/registry.toml`](config/registry.toml) without changing Rust code.

## Install

### Requirements

- Linux with `/dev/uinput`
- Rust 1.75 or newer (for building)
- `systemd` and `udev` recommended

### Build

```sh
cargo build --release --locked
sudo install -Dm755 target/release/veikkd /usr/bin/veikkd
sudo install -Dm755 target/release/veikkctl /usr/bin/veikkctl
```

### udev

The tablet's vendor interface and the virtual devices must be accessible to the
desktop user:

```sh
sudo install -Dm644 packaging/udev/99-veikk-rs.rules /etc/udev/rules.d/99-veikk-rs.rules
sudo udevadm control --reload-rules
sudo udevadm trigger
```

On systems without `systemd-logind`, replace `TAG+="uaccess"` with
`MODE="0660", GROUP="input"` and add your user to the `input` group.

### systemd user service

```sh
mkdir -p ~/.config/systemd/user
cp packaging/systemd/veikk-rs.service ~/.config/systemd/user/
# If you installed to ~/.local/bin, edit ExecStart first.
systemctl --user daemon-reload
systemctl --user enable --now veikk-rs.service
```

## Usage

```sh
veikkctl list        # show connected tablets and their hidraw nodes
veikkctl monitor     # print raw and decoded reports (Ctrl-C to stop)
veikkctl init        # write a fully expanded config
veikkctl edit        # edit the config in $VISUAL / $EDITOR
veikkctl check       # validate the config
veikkctl show        # print the effective config file
veikkctl path        # print the config path
veikkctl calibrate   # guided pressure + tilt measurement (stop veikkd first)
veikkctl display list          # list MangoWC monitors
veikkctl display set HDMI-A-1  # pin the tablet to one monitor
veikkctl display focus         # follow the focused monitor
veikkctl display status        # show the active rule
veikkctl display clear         # remove the rule
```

Run the daemon manually:

```sh
veikkd --verbose
veikkd --dump-reports   # protocol debugging without uinput
```

`SIGHUP` reloads the configuration. Changing pen rotation requires a restart
because the uinput axis ranges are fixed at device creation.

## Configuration

Default path: `$XDG_CONFIG_HOME/veikk-rs/config.toml`
(`~/.config/veikk-rs/config.toml`).

`veikkctl init` writes a complete file. A minimal example:

```toml
[device]
max_pressure = 8191       # pressure calibration maximum
min_pressure = 0          # pressure dead zone
tilt_range = 80           # raw tilt magnitude mapped to the virtual axis

[pen]
curve = "linear"          # linear | soft | hard
area = [0.0, 0.0, 1.0, 1.0]
rotation = 0              # 0 | 90 | 180 | 270

[pen.tilt]
enabled = true
offset_x = 0              # raw value at a vertical pen
offset_y = 0
scale_x = 1.0
scale_y = 1.0

[pen.buttons]
# button1 defaults to the standard BTN_STYLUS event; button2 defaults to the
# vendor-style Pen/Eraser toggle. Set { type = "stylus" } for a standard
# BTN_STYLUS2 event, or { type = "none" } to disable a button.
# button1 = { type = "mouse", button = "RIGHT" }
button2 = { type = "toggle_tool" }

[[key]]
index = 1
action = { type = "keys", keys = ["F5"] }

[[key]]
index = 5
action = { type = "hold", keys = ["LEFTCTRL"] }

[[key]]
index = 11
action = { type = "none" }

[[dial.groups]]
cw  = { type = "keys", keys = ["LEFTCTRL", "EQUAL"] }
ccw = { type = "keys", keys = ["LEFTCTRL", "MINUS"] }
```

Action types:

| Type | Meaning |
|------|---------|
| `keys` | tap a key combination |
| `hold` | hold keys while the pad key is held |
| `mouse` | press a mouse button (`LEFT`, `RIGHT`, `MIDDLE`, `SIDE`, `EXTRA`) |
| `wheel` | emit `REL_WHEEL` steps |
| `none` | disable the default mapping |
| `stylus` | emit the standard `BTN_STYLUS` / `BTN_STYLUS2` event |
| `eraser` | switch the pen to eraser mode (`BTN_TOOL_RUBBER`) |
| `pen_tool` | switch the pen back to pen mode |
| `toggle_tool` | toggle between pen and eraser mode |

Key names are evdev-style: `A`–`Z`, `0`–`9`, `F1`–`F12`, `LEFTCTRL`, `LEFTSHIFT`,
`LEFTALT`, `SPACE`, `DELETE`, `LEFTBRACE`, `RIGHTBRACE`, `MINUS`, `EQUAL`, and
so on. `CTRL`, `SHIFT`, `ALT` and `SUPER` are accepted as aliases.

### Multi-monitor mapping

On MangoWC the tablet-to-monitor mapping is a compositor feature; `veikkctl`
writes the appropriate `device_rule` into
`~/.config/mango/cfg/input.conf` and reloads MangoWC:

```sh
veikkctl display list
veikkctl display set HDMI-A-1
veikkctl display set eDP-1
veikkctl display focus
veikkctl display clear
```

For GNOME, KDE, Sway and Hyprland use the compositor's own tablet settings
(`veikkctl display list` prints the relevant menu/option names). `[pen] area`
can be used as a driver-level crop if your compositor has no tablet mapping.

### Calibration

`veikkctl calibrate` measures the pen on the connected tablet and writes the
result into the config:

1. press the tip as hard as possible (pressure maximum),
2. hold the pen vertically (tilt zero offset),
3. tilt fully left, right, toward the top edge, and toward the bottom edge
   (tilt range).

Stop `veikkd` before running it; both processes would otherwise compete for
reports. The measured A15 Pro values are already the built-in defaults
(pressure 0..8191, tilt ±80, zero offset), so calibration is only needed if
your unit differs or you want to compensate for a pen held at an angle.

Keys are merged by index over the built-in vendor defaults (A15 Pro and HK860
profiles), so a config only needs the entries you want to change.

## How it works

```
/dev/hidrawN (interface 2) ──► 13-byte reports ──► parser ──► /dev/uinput
        ▲                                                       │
        └──────────── 09 01 04 init (write)                     ├─ veikk-rs Tablet
                                                                └─ veikk-rs Pad
```

- Discovery: `/sys/class/hidraw/*/device/uevent`, match `HID_ID` vendor
  `0x2feb` and `HID_PHYS` ending in `/input2`.
- Init: write `09 01 04`; the tablet acknowledges with `09 81 04`.
- Pen report (`0x41`): 24-bit X/Y, 16-bit pressure, signed tilt, status bits.
- Aux report (`0x42` subtype `1`): 32-bit key mask, `report[3]` press/release.
- Dial report (`0x42` subtype `3`): `report[4]` bit 1 = clockwise, bit 0 =
  counter-clockwise.
- Output: one absolute tablet device (`INPUT_PROP_DIRECT`) and one keyboard/
  wheel pad device.

The full reverse-engineering notes are in
[`docs/superpowers/specs/2026-11-05-veikk-a15-pro-rust-driver-design.md`](docs/superpowers/specs/2026-11-05-veikk-a15-pro-rust-driver-design.md).

## Building release binaries

`.github/workflows/release.yml` builds `x86_64-unknown-linux-gnu` and
`x86_64-unknown-linux-musl` binaries on every `v*` tag and attaches tarballs to
the GitHub release. `.github/workflows/ci.yml` runs formatting, Clippy, tests,
and a release build on every push and pull request.

```sh
git tag v0.1.0
git push origin v0.1.0
```

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for third-party attribution.
