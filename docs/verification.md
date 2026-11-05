# Live verification — VEIKK A15 Pro (2026-11-05)

This document records the hardware evidence behind the protocol claims in the
design and the end-to-end behaviour of the driver.

## Environment

| Item | Value |
|------|-------|
| OS / kernel | Arch Linux, `7.3.1-1-cachyos` |
| Rust | `rustc 1.99.1`, `cargo 1.99.1` |
| Vendor package | `veikk-tablet-bin 3.5.10_9-1` |
| Tablet | `2feb:0006` "A15PRO", serial `0000001`, `bcdDevice 0.00` |
| USB speed | Full Speed (12 Mbps) |

## USB layout

```
Bus 001 Device 008: ID 2feb:0006 Beijing Veikk E-Commerce Co., Ltd. A15PRO
  Interface 0: HID boot mouse,  EP 0x81 IN,  8-byte packets
  Interface 1: HID digitizer,   EP 0x82 IN, 10-byte packets
  Interface 2: HID vendor page 0xFF0A, EP 0x83 IN 16 B, EP 0x03 OUT 16 B
```

Only interface 2 carries tablet data. Interfaces 0 and 1 enumerate input
devices on Linux but produced **zero events** during the whole capture; they
are not usable.

Interface 2 report descriptor (`HIDIOCGRDESC`):

```
06 0a ff 09 01 a1 01 85 09 09 02 75 08 95 0c 15 00 26 ff 00 81 02
09 03 75 08 95 08 15 00 26 ff 00 91 02 c0
```

Report ID 9, 12-byte input payload (13 bytes total) and 8-byte output payload
(9 bytes total).

## Raw reports

All reports are 13 bytes and start with `09`.

| Event | Hex |
|-------|-----|
| hover | `09 41 a0 22 04 00 8e 04 00 00 00 00 00` |
| tip + pressure | `09 41 a1 84 51 00 46 40 00 20 09 10 00` |
| pen button 1 | `09 41 a2 2b 53 00 a7 3b 00 00 00 0f 00` |
| pen button 2 | `09 41 a4 7d 55 00 3a 3c 00 00 00 12 00` |
| out of range | `09 41 c0 68 01 00 43 06 00 00 00 00 00` |
| key 1 press | `09 42 01 01 01 00 00 00 00 00 00 00 00` |
| key 9 press | `09 42 01 01 00 01 00 00 00 00 00 00 00` |
| dial clockwise | `09 42 03 01 02 00 00 00 00 00 00 02 07` |
| dial counter-clockwise | `09 42 03 01 01 00 00 00 00 00 00 02 07` |
| init ACK | `09 81 04 00 00 00 00 00 00 00 00 00 00` |

Measured active area after tracing all four edges: **X 0..50800**,
**Y 0..31750** (254 × 158.75 mm at 200 units/mm).

A separate hard-press calibration run measured **raw pressure 0..8182** (the
configured maximum is 8191) and **tilt -80..+80** with a vertical-pen offset of
0. The virtual axes were checked with `EVIOCGABS`:

```
ABS_X:        min=0     max=50800  res=200
ABS_Y:        min=0     max=31750  res=200
ABS_PRESSURE: min=0     max=8191
ABS_TILT_X:   min=-80   max=80
ABS_TILT_Y:   min=-80   max=80
```

## Init exchange

Writing through the interface-2 hidraw node:

| Write | Response |
|-------|----------|
| `09 01 04` | `09 81 04 00 ...` |
| `09 02 02` | `09 82 02 00 ...` |

Both short (3-byte) and full (9-byte) writes were accepted; the driver uses the
short form. Pen data works even without the init write, so it is best-effort
mode setup.

## End-to-end uinput test

Command sequence:

```sh
./target/release/veikkd
python3 /tmp/evdev_capture.py 600 /tmp/uinput-events.log
```

Captured events (timestamps in seconds):

```
 29.370 VEIKK A15 Pro Tablet (veikk-rs)  ABS_X=15583
 29.370 VEIKK A15 Pro Tablet (veikk-rs)  ABS_Y=14348
 29.370 VEIKK A15 Pro Tablet (veikk-rs)  BTN_TOOL_PEN=1
 33.664 VEIKK A15 Pro Tablet (veikk-rs)  ABS_PRESSURE=276
 33.664 VEIKK A15 Pro Tablet (veikk-rs)  BTN_TOUCH=1
 36.912 VEIKK A15 Pro Tablet (veikk-rs)  BTN_TOUCH=0
 37.436 VEIKK A15 Pro Tablet (veikk-rs)  BTN_TOOL_PEN=0
 44.027 VEIKK A15 Pro Pad (veikk-rs)      KEY_F5=1
 44.033 VEIKK A15 Pro Pad (veikk-rs)      KEY_F5=0
 46.706 VEIKK A15 Pro Pad (veikk-rs)      KEY_LEFTCTRL=1
 46.706 VEIKK A15 Pro Pad (veikk-rs)      KEY_EQUAL=1
 46.712 VEIKK A15 Pro Pad (veikk-rs)      KEY_EQUAL=0
 46.712 VEIKK A15 Pro Pad (veikk-rs)      KEY_LEFTCTRL=0
 53.697 VEIKK A15 Pro Tablet (veikk-rs)  BTN_STYLUS=1
 53.869 VEIKK A15 Pro Tablet (veikk-rs)  BTN_STYLUS=0
```

Interpretation:

| Action | Result |
|--------|--------|
| pen hover | `ABS_X/Y`, `BTN_TOOL_PEN=1` |
| pen tip | `BTN_TOUCH=1`, pressure rises 276 → 3294 (normal drawing) |
| physical key 1 | `KEY_F5` press/release (vendor default) |
| dial clockwise | `Ctrl+=` (zoom in, vendor default group 0) |
| pen side button 1 | `BTN_STYLUS` |
| pen side button 2 | `BTN_TOOL_RUBBER` toggle (Pen/Eraser) |

The pen reports both side buttons as separate status bits (`0xA2` = button 1,
`0xA4` = button 2). Button 1 keeps the standard `BTN_STYLUS` event. Button 2
defaults to a Pen/Eraser toggle: the driver advertises `BTN_TOOL_RUBBER` and
switches between `BTN_TOOL_PEN` and `BTN_TOOL_RUBBER`. The second button can be
changed to a standard `BTN_STYLUS2` event with:

```toml
[pen.buttons]
button2 = { type = "stylus" }
```

The user confirmed both physical buttons work in the live session.

## Multi-monitor

MangoWC owns the tablet-to-output mapping. `veikkctl display set <monitor>`
writes a managed block into `~/.config/mango/cfg/input.conf`:

```
# >>> veikk-rs tablet output (managed by veikkctl) >>>
device_rule=name:VEIKK A15 Pro Tablet (veikk-rs),monitor:HDMI-A-1
# <<< veikk-rs tablet output <<<
```

and reloads MangoWC with `mmsg dispatch reload_config`. `veikkctl display
focus` writes `map_focus_monitor:1`; `clear` removes the block. Monitors are
listed with `veikkctl display list` (HDMI-A-1 at 0,0 and eDP-1 at 2560,0 on the
test machine).

This is compositor-specific by design: the driver emits absolute tablet
coordinates and the compositor decides which output they belong to. GNOME,
KDE, Sway and Hyprland use their own tablet mapping settings; `veikkctl display
list` prints the relevant menu/option names when MangoWC IPC is unavailable.

`udevadm info` on the virtual tablet reports `ID_INPUT_TABLET=1`,
`ID_INPUT_WIDTH_MM=254`, `ID_INPUT_HEIGHT_MM=158`; the device therefore
appears as a normal tablet to libinput.

## Known limitations

- **Pressure/tilt calibration**: the measured A15 Pro values are built in
  (pressure 8191, tilt ±80, zero offset). `veikkctl calibrate` re-measures them
  on any unit and writes the result to the config.
- **HK860**: same protocol, but its active area and tilt range have not been
  measured on hardware; the registry uses 50800 × 30480 and ±80 as unverified
  defaults.
- **Monitor mapping** is a MangoWC helper. Other compositors need their own
  tablet mapping settings; the driver-level `[pen] area` crop is a fallback.
- **TUI**: v0.3 ships CLI subcommands and `veikkctl edit` (opens `$EDITOR`),
  not an interactive full-screen TUI.
