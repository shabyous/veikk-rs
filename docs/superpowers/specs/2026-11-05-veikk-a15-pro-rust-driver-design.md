# Veikk A15 Pro (+ HK860) — Rust Wayland-native driver — Design

Date: 2026-11-05
Status: approved — v0.3.0 implemented; protocol, calibration, pen buttons and monitor mapping verified against live hardware

## Intent and why

The proprietary `veikk-tablet-bin` package (Qt5 + libusb + X11/Xrandr/Xi) is the
only first-party Linux driver for the Veikk A15 Pro graphics tablet. It is
closed-source and depends on X11/XWayland, so it degrades or breaks on
Wayland-native desktops (GNOME Wayland, KDE Wayland, Sway, Hyprland).

We are building an open-source, clean-room reimplementation in Rust that talks
to the tablet over its HID interface and emits standard `uinput` events, so it
works on every Wayland compositor with no X11 dependency. It targets the
**Veikk A15 Pro** primarily, plus the **HK860** (same protocol family, low
marginal cost).

The on-device protocol was reverse-engineered from the shipped binary,
cross-checked against OpenTabletDriver's published parsers, and then **verified
against a live A15 Pro (PID 0x0006)** on 2026-11-05. All protocol claims below
marked "verified" were observed in that capture.

## Goals

- A headless daemon (`veikkd`) that:
  - discovers the tablet through its `hidraw` node (interface 2),
  - sends the initialization output report,
  - parses 13-byte input reports into `uinput` absolute pen events
    (X, Y, pressure, tilt, 2 pen buttons, tip, proximity),
  - maps the 12 aux keys and the dial to keyboard / mouse-wheel `uinput`
    events,
  - reconnects on hotplug.
- A CLI/TUI configurator (`veikkctl`) to view and edit key/dial mappings and
  pressure/area settings, writing a TOML config the daemon reads.
- One TOML config file (`~/.config/veikk-rs/config.toml`) with a
  table-driven device registry so more Veikk PIDs can be added without code
  changes.
- A GitHub repo that builds via `cargo build`/CI and produces release binaries.

## Non-goals

- No GUI toolkit (Qt/GTK) in v1. Config editing is via `veikkctl`.
- No X11/XWayland/Xrandr/Xi anywhere in the dependency tree or runtime path.
- No libusb/rusb: live testing showed the same protocol is available through
  `/dev/hidraw`, which is simpler and avoids detaching the kernel driver.
- No kernel module.
- No multi-brand support (this is not an OpenTabletDriver clone).
- No touchpad (`0x43`) support; A15 Pro and HK860 do not use it.
- No screen/monitor auto-mapping GUI; area mapping is static config v1.

## Anti-goals (what would make this a failure even if it "works")

- Requiring root at runtime (the udev rule must grant hidraw + uinput access).
- Silently corrupting input on protocol mismatch — an incorrect aux/dial
  decoding that causes wrong keys or spurious events is worse than no mapping.
- Producing a binary that only the author can build (must be `--locked`
  reproducible; optional musl static build).
- Forking the vendor binary rather than reimplementing behavior.

## Constraints

- Target: Linux only (Wayland-native focus; X11 still works via uinput but is
  not a dependency).
- Rust, stable toolchain.
- Runtime dependencies: Linux `hidraw` + `/dev/uinput` only. No Qt, no X11,
  no libusb.
- The tablet must be present for integration testing; unit tests cover the
  parsers and mapping logic without hardware.

## Approaches

1. **Rust userspace daemon on `hidraw` + `uinput`** (chosen, verified).
   Read raw reports from `/dev/hidrawN` (interface 2) and write standard input
   events through `/dev/uinput`. The kernel's `usbhid` driver stays bound, so
   there is no detach dance, no libusb dependency, and no root requirement
   beyond permissions. This is the simplest architecture that meets the
   Wayland-native goal.
2. *Rust userland on `libusb`/`rusb`* (the vendor's architecture) — works, but
   requires detaching the kernel driver from interface 2 and adds a C library
   dependency. No benefit once `hidraw` was proven to deliver the same reports.
3. *Fork OpenTabletDriver* — rejected: C#/.NET, user explicitly wants Rust.
4. *Kernel driver (DIGImend-style)* — rejected: C, out-of-tree module burden,
   not a Rust binary.

## Decisions made (with the user)

- Devices: **A15 Pro (PID `0x0006`) + HK860 (PID `0x0020`)**.
- Interface: **headless daemon + CLI/TUI configurator** (no GUI).
- Verification: **live capture was performed**; see "Verified protocol".

## Verified protocol

Test unit: `2feb:0006` "A15PRO", 3 interfaces, `bcdDevice 0.00`, serial
`0000001`. Capture tools: `/tmp/veikk_capture.py`, `/tmp/veikk-edge.log`,
`/tmp/veikk-capture.log`.

### USB layout (verified)

| interface | class | endpoints | kernel input device | carries tablet data? |
|-----------|-------|-----------|---------------------|----------------------|
| 0 | HID boot mouse | `0x81` IN, 8 B | `input34` (inert) | no |
| 1 | HID digitizer + keyboard | `0x82` IN, 10 B | `input35`/`input36` (inert) | no |
| 2 | HID vendor `0xFF0A` | `0x83` IN 16 B, `0x03` OUT 16 B | none | **yes** |

Interface 2 report descriptor (verified by `HIDIOCGRDESC`):

```
Usage Page (Vendor 0xFF0A), Usage 0x01, Collection (Application)
  Report ID 9, Usage 0x02, Report Size 8, Report Count 12, Input (Data,Var,Abs)
  Report ID 9, Usage 0x03, Report Size 8, Report Count 8,  Output (Data,Var,Abs)
```

So input reports are **13 bytes** (`09` + 12 payload) and output reports are
**9 bytes** (`09` + 8 payload), matching OpenTabletDriver's 13/9 config.

The kernel-created input devices on interfaces 0/1 produced **zero events**
during the entire capture. All tablet traffic arrived on interface 2. This
confirms a userspace driver is required and that reading `hidraw` for
interface 2 is sufficient.

### Device discovery

Scan `/sys/class/hidraw/*/device/uevent` for:

- `HID_ID=0003:00002FEB:00000006` (A15 Pro) or `...:00000020` (HK860)
- `HID_PHYS` ending in `/input2` (interface 2)

Use the corresponding `/dev/hidrawN` node. This is stable across reboots even
though the numeric node is not.

### Initialization (verified)

Writing an output report through `hidraw` works, both as a short 3-byte write
and as a full 9-byte write. Observed request/ACK pairs:

| write | response |
|-------|----------|
| `09 01 04` | `09 81 04` + zeros |
| `09 02 02` | `09 82 02` + zeros |
| `09 03 02` (vendor may send) | `09 83 02` (expected) |

The daemon sends `09 01 04` once at startup. Reports marked `0x81/0x82/0x83`
are ACKs and are ignored by the input pipeline. The tablet produced pen data
even without any init write, so init is treated as best-effort mode setup, not
a prerequisite.

### Input report framing (verified)

- `report[0] == 0x09` (report ID).
- `report[1]` selects the payload type:

| `report[1]` | meaning | status |
|-------------|---------|--------|
| `0x41` | pen | verified |
| `0x42` | aux keys / dial | verified |
| `0x43` | touchpad | not used by these tablets |
| `0x81/0x82/0x83` | command ACKs | verified |

### Pen (`0x41`) — verified

```
X        = report[3] | report[4]<<8 | report[5]<<16   (24-bit LE)
Y        = report[6] | report[7]<<8 | report[8]<<16   (24-bit LE)
pressure = u16(report[9], report[10])
tiltX    = s8(report[11])
tiltY    = s8(report[12])
status   = report[2]
```

Measured on the live unit:

- X range **0 .. 50800**
- Y range **0 .. 31750** (this unit; OpenTabletDriver's A15 Pro config says
  30480, its A15 V2 config says 31750 — our unit reports the V2-sized panel)
- pressure observed **0 .. 8182** with a deliberate hard press; the configured
  maximum is **8191** (public spec). `device.max_pressure` / `device.min_pressure`
  are configurable and `veikkctl calibrate` can re-measure them.
- tilt observed **-80 .. +80** on both axes with a vertical-pen offset of
  **0**; the virtual ABS_TILT axes therefore use range **-80 .. +80**.
  `device.tilt_range`, `pen.tilt.offset_*` and `pen.tilt.scale_*` are
  configurable.

Status byte values observed:

| value | meaning |
|-------|---------|
| `0xA0` | in proximity, hovering (bits 7 + 5 set, no tip) |
| `0xA1` | tip contact (bit 0) |
| `0xA2` | pen button 1 (bit 1) |
| `0xA4` | pen button 2 (bit 2) |
| `0xC0` | out of range (pen lifted away) |

Rule: `report[2] & 0xA0 == 0xA0` means in-range; `0xC0` means out-of-range;
bit 0 = tip; bit 1 = `BTN_STYLUS`; bit 2 = `BTN_STYLUS2`.

### Aux keys (`0x42`, `report[2] == 1`) — verified

```
pressed = report[3] != 0
mask    = report[4] | report[5]<<8 | report[6]<<16 | report[7]<<24
key     = (lowest set bit index in mask) + 1   // 1-based
```

Live test pressed the 12 physical keys in order (top-to-bottom, left-to-right);
the observed masks were `0x00000001, 0x00000002, ... 0x00000800`, one bit at a
time, with a matching `report[3] = 0` release for each. So key numbers map
1:1 to bit positions 0..11. Key count: 12 on A15 Pro, 10 on HK860.

Release reports normally repeat the same mask with `report[3] = 0`. If a mask
of zero arrives, it releases the previously active key.

### Dial (`0x42`, `report[2] == 3`) — verified

```
active    = report[3] != 0
direction = report[4] & 0x03
  0x02 -> clockwise        (observed first when turning clockwise)
  0x01 -> counter-clockwise
```

Each active report is one detent; the matching inactive report (same
`report[4]`) ends the detent. Direction polarity is exposed as a config option
(`invert`) because it depends on the physical mounting/usage.

Bytes `report[11..12]` on dial reports contained a constant `02 07` on this
unit; they are ignored.

### Touchpad (`0x43`)

`report[2]` is nonzero and `report[3]` is a touch-button bitmask. Not present on
A15 Pro/HK860; ignored in v1.

## Device registry (table-driven)

| field | A15 Pro (measured) | HK860 (from vendor config) |
|-------|--------------------|----------------------------|
| VID | `0x2FEB` | `0x2FEB` |
| PID | `0x0006` | `0x0020` |
| max X | 50800 | 50800 (assumed; verify) |
| max Y | **31750** | 30480 (assumed; verify) |
| active area | 254 × 158.75 mm | 254 × 152.4 mm (assumed) |
| max pressure | 8191 (raw max 8182) | 8191 (assumed) |
| tilt range | ±80 | ±80 (assumed) |
| tilt offset | 0 | 0 (assumed) |
| pen buttons | 2 | 2 |
| aux keys | 12 | 10 |
| dial | 1 | 1 |

HK860 values must be measured when that device is available; until then they
are config defaults, clearly labelled as unverified.

## Software structure

```
veikk-rs/
  Cargo.toml
  src/
    bin/veikkd.rs        # daemon entrypoint
    bin/veikkctl.rs      # CLI/TUI configurator entrypoint
    lib.rs
    device/              # hidraw discovery, open, read loop, hotplug
    protocol/            # report parsers (pen, aux, dial) + unit tests
    uinput/              # uinput device factory (pen abs + pad key/rel)
    config/              # TOML schema, serde types, device registry
    action/              # key/dial action model -> uinput event emission
  config/                # example config.toml, default device table
  packaging/
    udev/99-veikk-rs.rules
    systemd/veikk-rs.service
  .github/workflows/ci.yml
  README.md
```

Two `uinput` virtual devices:

- `veikk-rs Tablet` — `EV_ABS` (`ABS_X` 0..max_x, `ABS_Y` 0..max_y,
  `ABS_PRESSURE` 0..max_pressure, `ABS_TILT_X`, `ABS_TILT_Y` -127..127),
  `EV_KEY` (`BTN_TOOL_PEN`, `BTN_TOUCH`, `BTN_STYLUS`, `BTN_STYLUS2`),
  `INPUT_PROP_DIRECT`, resolution 200 units/mm.
- `veikk-rs Pad` — `EV_KEY` for mapped keycodes and `EV_REL`
  (`REL_WHEEL`, `REL_HWHEEL`) for dial-to-wheel actions.

Default key/dial actions mirror the vendor `A15PRO.xml` / `HK860.xml` profiles
so the out-of-the-box experience matches the proprietary driver.

## Configuration model (TOML, proposed)

```toml
# Optional: when absent, built-in registry defaults are used.
[device]
pid = 0x0006              # select a registry entry
# Optional overrides; when omitted the registry values win.
# max_x = 50800
# max_y = 31750
max_pressure = 8191       # pressure calibration maximum
min_pressure = 0          # pressure dead zone
tilt_range = 80           # raw tilt magnitude mapped to the virtual axis

[pen]
curve = "linear"          # linear | soft | hard | [[x, y], ...]
area = [0.0, 0.0, 1.0, 1.0]   # left, top, right, bottom (fractional)
rotation = 0              # 0 | 90 | 180 | 270

[pen.tilt]
enabled = true
offset_x = 0              # raw value at a vertical pen
offset_y = 0
scale_x = 1.0
scale_y = 1.0

[pen.buttons]
# None => standard BTN_STYLUS / BTN_STYLUS2.
# button1 defaults to the standard event; button2 defaults to the
# vendor-style Pen/Eraser toggle. Other actions: stylus, eraser, pen_tool,
# keys, hold, mouse, wheel, none.
button2 = { type = "toggle_tool" }

[[key]]
index = 1
action = { type = "keys", keys = ["F5"] }

[[key]]
index = 5
action = { type = "hold", keys = ["LEFTCTRL"] }

[[key]]
index = 11
action = { type = "none" }   # explicitly disable a default mapping

[dial]
switch_key = 0            # 0 = disabled; HK860 default is 10
# Optional top-level dial actions. When `groups` is non-empty they become
# group 0 and the top-level actions are ignored.
# cw  = { type = "keys", keys = ["LEFTCTRL", "EQUAL"] }
# ccw = { type = "keys", keys = ["LEFTCTRL", "MINUS"] }

[[dial.groups]]
cw  = { type = "keys", keys = ["LEFTCTRL", "EQUAL"] }
ccw = { type = "keys", keys = ["LEFTCTRL", "MINUS"] }

[[dial.groups]]
cw  = { type = "keys", keys = ["BRACKETRIGHT"] }
ccw = { type = "keys", keys = ["BRACKETLEFT"] }

[[dial.groups]]
cw  = { type = "wheel", value = 1 }
ccw = { type = "wheel", value = -1 }
```

Action types: `keys` (tap a combo), `hold` (press on key-down, release on
key-up), `mouse` (button), `wheel` (relative steps), `none`.

### Config precedence and lifecycle

- Built-in registry provides per-PID defaults (ranges + keymap + dial groups).
- User config **overlays** the defaults; omitted fields keep default values.
- `action = { type = "none" }` is the only way to explicitly disable a default.
- If no config exists, `veikkd` runs on built-in defaults and logs where the
  config would live. `veikkctl init` writes a fully expanded config.
- `veikkd` reads config once at startup. `SIGHUP` re-reads it and swaps the
  action tables in place; uinput capabilities are not recreated, so changing
  the device PID selection requires a restart.
- `switch_key` cycles dial groups forward, wrapping at the end. The switch key
  does **not** also fire its own `[[key]]` action while acting as a switch.
  The active group is runtime state and resets to group 0 on restart.

### Default mappings (from vendor `A15PRO.xml` / `HK860.xml`)

A15 Pro keymap:

| key | action | key | action |
|-----|--------|-----|--------|
| 1 | `F5` | 7 | `Alt` (hold) |
| 2 | `I` | 8 | `Delete` |
| 3 | `V` | 9 | `]` |
| 4 | `Ctrl+Z` | 10 | `[` |
| 5 | `Ctrl` (hold) | 11 | `Ctrl+-` |
| 6 | `Shift` (hold) | 12 | `Ctrl+=` |

A15 Pro dial: group 0 `Ctrl+-` / `Ctrl+=` (zoom), group 1 `[` / `]`, group 2
wheel up / wheel down. `switch_key = 0` (disabled) because the vendor profile
has no switch key.

HK860 keymap:

| key | action | key | action |
|-----|--------|-----|--------|
| 1 | `Ctrl+Z` | 6 | `Ctrl+Shift+N` |
| 2 | `B` | 7 | `Ctrl+S` |
| 3 | `E` | 8 | `X` |
| 4 | `I` | 9 | `Ctrl+T` |
| 5 | `Space` | 10 | change dial group |

HK860 dial: same three groups as A15 Pro; `switch_key = 10`.

Direction convention: `cw` is applied to dial bit 1 (`report[4] == 0x02`),
`ccw` to bit 0 (`0x01`), with `[dial].invert = true` available to flip.

### Multi-device behaviour

`veikkd` binds **every supported tablet currently present**, each with its own
`veikk-rs Tablet` / `veikk-rs Pad` uinput pair. Config is global by default;
optional `[[device.override]]` sections keyed by PID can override ranges and
mappings for a second tablet. If only one tablet is present, this collapses to
the single-device case.

### Aux key rollover

Each aux report carries a 32-bit mask. The daemon keeps the previous mask per
tablet and emits a press for every newly set bit and a release for every
cleared bit, gated by `report[3]`. This handles chords and avoids stuck keys
when the mask changes from one non-zero value to another.

### Registry scope

The built-in registry is a compiled-in table of known PIDs, each with ranges
and a parser id. Adding a new PID that uses the same 13-byte protocol requires
only a new registry row in `config/registry.toml` (embedded at build time), not
new Rust code. A future parser variant would be a new `parser` id.

## Dependencies (proposed)

- `evdev` (with `uinput` feature) — uinput device creation and absinfo.
- `serde` + `toml` — config.
- `clap` — CLI parsing.
- `ratatui` + `crossterm` — optional TUI (cargo feature `tui`).
- `tracing` + `tracing-subscriber` — logging.
- `anyhow` / `thiserror` — error handling.

No `rusb`, no `libusb`, no X11 crates.

### Multi-monitor mapping

Wayland compositors own the tablet-to-output mapping; a userspace driver
cannot portably set it. For MangoWC, `veikkctl` writes a managed `device_rule`
into `~/.config/mango/cfg/input.conf` and reloads the compositor:

```sh
veikkctl display list
veikkctl display set HDMI-A-1
veikkctl display focus
veikkctl display clear
```

The rule targets the virtual tablet name `VEIKK ... Tablet (veikk-rs)`.
GNOME, KDE, Sway and Hyprland use their own tablet settings; `veikkctl display
list` prints the relevant menu/option names when MangoWC IPC is unavailable.
`[pen] area` remains available as a driver-level crop fallback.

## Deployment

- udev rule:
  - `KERNEL=="hidraw*", SUBSYSTEMS=="usb", ATTRS{idVendor}=="2feb", TAG+="uaccess"`
  - `KERNEL=="uinput", TAG+="uaccess"`
  - For systems without logind, document a group fallback (`GROUP="input"`).
- systemd user service `veikk-rs.service` running `veikkd`.
- CI: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`,
  `cargo build --release` (gnu), optional `x86_64-unknown-linux-musl` static.
- Release artifacts attached to GitHub releases.

## License

MIT for original code. Numeric specs and default keymaps reused from
OpenTabletDriver (LGPL-3.0) are documented in a `NOTICE`; if that is
unacceptable, GPL-3.0-or-later is the alternative. Decide during planning.

## Verification status

Done on live A15 Pro:

- [x] USB layout and report descriptor
- [x] hidraw discovery and read path
- [x] init report + ACK
- [x] pen X/Y/pressure/tilt/status decoding
- [x] both pen side buttons: button 1 emits `BTN_STYLUS`, button 2 toggles
      `BTN_TOOL_RUBBER` (Pen/Eraser) by default
- [x] 12 aux keys, one bit each, press/release
- [x] dial direction bits
- [x] full active-area X/Y range
- [x] end-to-end `uinput` output: pen hover/tip, `BTN_STYLUS`, `KEY_F5` for
      key 1, `Ctrl+=` for a clockwise dial detent
- [x] pressure maximum (raw 8182, configured 8191) and tilt range (±80)
- [x] virtual ABS axes: X 0..50800, Y 0..31750, pressure 0..8191,
      tilt -80..80
- [x] graceful SIGTERM shutdown and hotplug worker lifecycle
- [x] multi-monitor pinning through MangoWC `device_rule` (`veikkctl display`)

Evidence: [`docs/verification.md`](../../verification.md).

Remaining before release:

- [ ] measure HK860 ranges on hardware (if available)
- [ ] long-run hotplug/reconnect test
- [ ] interactive TUI (v0.3 ships `veikkctl edit`, which opens `$EDITOR`)

## Builder decisions (resolved during review)

These were open questions from the design review; settled here so the plan can
proceed without another round of questions.

1. **Dial groups** — top-level `[[dial]]` actions are group 0 only when
   `groups` is empty. With `groups`, group 0 is the first entry, `switch_key`
   cycles forward with wrap, the switch key does not fire its own action, and
   state resets on restart.
2. **Default mappings** — exact data exists in the extracted vendor resources
   (`/tmp/vktablet_qrc/res/conf/A15PRO.xml`, `HK860.xml`); the defaults are
   listed above. No reconstruction from the GUI is needed.
3. **Pen side buttons** — v1 emits standard `BTN_STYLUS` / `BTN_STYLUS2` and
   does **not** replicate the vendor's right-click / eraser-toggle actions.
   This is a deliberate Wayland-native choice (apps already handle stylus
   buttons); configurable pen-button actions are a future extension.
4. **Multi-tablet** — bind all supported tablets present, each with its own
   uinput pair; global config plus optional per-PID overrides.
5. **Aux rollover** — full bitmask diffing (press newly set, release newly
   cleared), so chords work and keys never stick.
6. **Config precedence** — built-in defaults, user config overlays, `none`
   disables; missing config runs on defaults; `veikkctl init` writes the full
   file.
7. **Reload** — read at startup; `SIGHUP` re-reads and swaps action tables
   without recreating uinput devices; PID changes need a restart.
8. **Registry scope** — compiled-in `registry.toml` table; new same-protocol
   PIDs need no Rust changes.

## Open items left to the builder

- Exact uinput crate API and whether to use one or two virtual devices.
- Debounce policy for aux keys and dial detents (default: dedupe identical
  consecutive states, 1 report = 1 detent; revisit after hardware testing).
- How pressure/tilt curves and area/rotation are represented beyond the
  proposed TOML schema.
- TUI scope: interactive editor vs. subcommand-only CLI for v1.
- Whether to ship an AUR PKGBUILD in addition to GitHub release binaries.
