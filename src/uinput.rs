//! `uinput` virtual devices and event emission.

use crate::config::{Curve, PenConfig};
use crate::protocol::PenReport;
use crate::registry::DeviceSpec;
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode,
    PropType, RelativeAxisCode, UinputAbsSetup,
};
use std::io;
use std::thread;
use std::time::Duration;

/// Resolution of the tablet in units/mm. The measured A15 Pro range is
/// 50800 x 31750 over 254 x 158.75 mm, i.e. exactly 200 units/mm.
const UNITS_PER_MM: i32 = 200;

/// Both virtual devices belonging to one physical tablet.
pub struct UinputOutput {
    tablet: VirtualDevice,
    pad: VirtualDevice,
    raw_max_x: i32,
    raw_max_y: i32,
    out_max_x: i32,
    out_max_y: i32,
    tilt_range: i32,
    min_pressure: i32,
    max_pressure: i32,
}

impl UinputOutput {
    pub fn new(
        spec: &DeviceSpec,
        pen: &PenConfig,
        tilt_range: u8,
        min_pressure: u16,
        max_pressure: u16,
    ) -> io::Result<Self> {
        let rotate = matches!(pen.rotation, 90 | 270);
        let (out_max_x, out_max_y) = if rotate {
            (spec.max_y as i32, spec.max_x as i32)
        } else {
            (spec.max_x as i32, spec.max_y as i32)
        };

        let mut pen_keys = AttributeSet::<KeyCode>::new();
        pen_keys.insert(KeyCode::BTN_TOOL_PEN);
        pen_keys.insert(KeyCode::BTN_TOOL_RUBBER);
        pen_keys.insert(KeyCode::BTN_TOUCH);
        pen_keys.insert(KeyCode::BTN_STYLUS);
        pen_keys.insert(KeyCode::BTN_STYLUS2);

        let mut props = AttributeSet::<PropType>::new();
        props.insert(PropType::DIRECT);

        let tablet_name = format!("{} Tablet (veikk-rs)", spec.name);
        let pad_name = format!("{} Pad (veikk-rs)", spec.name);

        let tablet = VirtualDevice::builder()?
            .name(&tablet_name)
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x2feb, spec.pid, 1))
            .with_keys(&pen_keys)?
            .with_properties(&props)?
            .with_absolute_axis(&UinputAbsSetup::new(
                AbsoluteAxisCode::ABS_X,
                AbsInfo::new(0, 0, out_max_x, 0, 0, UNITS_PER_MM),
            ))?
            .with_absolute_axis(&UinputAbsSetup::new(
                AbsoluteAxisCode::ABS_Y,
                AbsInfo::new(0, 0, out_max_y, 0, 0, UNITS_PER_MM),
            ))?
            .with_absolute_axis(&UinputAbsSetup::new(
                AbsoluteAxisCode::ABS_PRESSURE,
                AbsInfo::new(0, 0, i32::from(max_pressure), 0, 0, 0),
            ))?
            .with_absolute_axis(&UinputAbsSetup::new(
                AbsoluteAxisCode::ABS_TILT_X,
                AbsInfo::new(0, -(tilt_range as i32), tilt_range as i32, 0, 0, 0),
            ))?
            .with_absolute_axis(&UinputAbsSetup::new(
                AbsoluteAxisCode::ABS_TILT_Y,
                AbsInfo::new(0, -(tilt_range as i32), tilt_range as i32, 0, 0, 0),
            ))?
            .build()?;

        // A full keyboard range keeps the pad device valid when the user
        // remaps keys at runtime (SIGHUP) without recreating uinput devices.
        let mut pad_keys = AttributeSet::<KeyCode>::new();
        for code in 1u16..=255 {
            pad_keys.insert(KeyCode::new(code));
        }
        for button in [
            KeyCode::BTN_LEFT,
            KeyCode::BTN_RIGHT,
            KeyCode::BTN_MIDDLE,
            KeyCode::BTN_SIDE,
            KeyCode::BTN_EXTRA,
        ] {
            pad_keys.insert(button);
        }

        let mut rel = AttributeSet::<RelativeAxisCode>::new();
        rel.insert(RelativeAxisCode::REL_WHEEL);
        rel.insert(RelativeAxisCode::REL_HWHEEL);

        let pad = VirtualDevice::builder()?
            .name(&pad_name)
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x2feb, spec.pid, 1))
            .with_keys(&pad_keys)?
            .with_relative_axes(&rel)?
            .build()?;

        Ok(Self {
            tablet,
            pad,
            raw_max_x: spec.max_x as i32,
            raw_max_y: spec.max_y as i32,
            out_max_x,
            out_max_y,
            tilt_range: i32::from(tilt_range),
            min_pressure: i32::from(min_pressure),
            max_pressure: i32::from(max_pressure),
        })
    }

    pub fn emit_pen(
        &mut self,
        report: &PenReport,
        pen: &PenConfig,
        eraser: bool,
    ) -> io::Result<()> {
        let mut events = Vec::with_capacity(10);

        if !report.in_range() {
            events.push(key_event(KeyCode::BTN_TOOL_PEN, false));
            events.push(key_event(KeyCode::BTN_TOOL_RUBBER, false));
            events.push(key_event(KeyCode::BTN_TOUCH, false));
            events.push(abs_event(AbsoluteAxisCode::ABS_PRESSURE, 0));
            return self.tablet.emit(&events);
        }

        let (x, y) = self.transform(report.x, report.y, pen);
        events.push(abs_event(AbsoluteAxisCode::ABS_X, x));
        events.push(abs_event(AbsoluteAxisCode::ABS_Y, y));
        events.push(abs_event(
            AbsoluteAxisCode::ABS_PRESSURE,
            self.pressure(report.pressure, pen.curve),
        ));
        events.push(abs_event(
            AbsoluteAxisCode::ABS_TILT_X,
            self.tilt(
                report.tilt_x,
                pen.tilt.offset_x,
                pen.tilt.scale_x,
                pen.tilt.enabled,
            ),
        ));
        events.push(abs_event(
            AbsoluteAxisCode::ABS_TILT_Y,
            self.tilt(
                report.tilt_y,
                pen.tilt.offset_y,
                pen.tilt.scale_y,
                pen.tilt.enabled,
            ),
        ));
        events.push(key_event(KeyCode::BTN_TOOL_PEN, !eraser));
        events.push(key_event(KeyCode::BTN_TOOL_RUBBER, eraser));
        events.push(key_event(KeyCode::BTN_TOUCH, report.tip()));
        self.tablet.emit(&events)
    }

    /// Emit a standard stylus button event on the tablet device.
    pub fn emit_tablet_button(&mut self, button: KeyCode, pressed: bool) -> io::Result<()> {
        self.tablet.emit(&[key_event(button, pressed)])
    }

    pub fn tap_keys(&mut self, keys: &[KeyCode]) -> io::Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        let press: Vec<InputEvent> = keys.iter().map(|k| key_event(*k, true)).collect();
        self.pad.emit(&press)?;
        // Give applications a chance to observe the modifier state before the
        // main key arrives. This mirrors what a physical keyboard produces.
        thread::sleep(Duration::from_millis(6));
        let release: Vec<InputEvent> = keys.iter().rev().map(|k| key_event(*k, false)).collect();
        self.pad.emit(&release)
    }

    pub fn hold_keys(&mut self, keys: &[KeyCode], pressed: bool) -> io::Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        let events: Vec<InputEvent> = if pressed {
            keys.iter().map(|k| key_event(*k, true)).collect()
        } else {
            keys.iter().rev().map(|k| key_event(*k, false)).collect()
        };
        self.pad.emit(&events)
    }

    pub fn emit_button(&mut self, button: KeyCode, pressed: bool) -> io::Result<()> {
        self.pad.emit(&[key_event(button, pressed)])
    }

    pub fn emit_wheel(&mut self, code: RelativeAxisCode, value: i32) -> io::Result<()> {
        self.pad
            .emit(&[InputEvent::new(EventType::RELATIVE.0, code.0, value)])
    }

    fn transform(&self, x: u32, y: u32, pen: &PenConfig) -> (i32, i32) {
        transform_point(
            pen,
            x,
            y,
            self.raw_max_x,
            self.raw_max_y,
            self.out_max_x,
            self.out_max_y,
        )
    }

    fn tilt(&self, raw: i8, offset: i8, scale: f32, enabled: bool) -> i32 {
        tilt_value(raw, offset, scale, self.tilt_range, enabled)
    }

    fn pressure(&self, raw: u16, curve: Curve) -> i32 {
        pressure_value(raw, self.min_pressure, self.max_pressure, curve)
    }
}

fn tilt_value(raw: i8, offset: i8, scale: f32, range: i32, enabled: bool) -> i32 {
    if !enabled {
        return 0;
    }
    let value = (f32::from(raw) - f32::from(offset)) * scale;
    (value.round() as i32).clamp(-range, range)
}

fn pressure_value(raw: u16, min: i32, max: i32, curve: Curve) -> i32 {
    if max <= min {
        return 0;
    }
    let raw = f32::from(raw);
    let min = min as f32;
    let max = max as f32;
    let normalized = ((raw - min) / (max - min)).clamp(0.0, 1.0);
    (normalized.powf(curve.gamma()) * max).round() as i32
}

fn transform_point(
    pen: &PenConfig,
    x: u32,
    y: u32,
    raw_max_x: i32,
    raw_max_y: i32,
    out_max_x: i32,
    out_max_y: i32,
) -> (i32, i32) {
    let [left, top, right, bottom] = pen.area;
    let nx = ((x as f32 / raw_max_x as f32) - left) / (right - left);
    let ny = ((y as f32 / raw_max_y as f32) - top) / (bottom - top);

    let (nx, ny) = match pen.rotation {
        90 => (ny, 1.0 - nx),
        180 => (1.0 - nx, 1.0 - ny),
        270 => (1.0 - ny, nx),
        _ => (nx, ny),
    };

    let nx = nx.clamp(0.0, 1.0);
    let ny = ny.clamp(0.0, 1.0);
    (
        (nx * out_max_x as f32).round() as i32,
        (ny * out_max_y as f32).round() as i32,
    )
}

fn key_event(key: KeyCode, pressed: bool) -> InputEvent {
    InputEvent::new(EventType::KEY.0, key.0, i32::from(pressed))
}

fn abs_event(axis: AbsoluteAxisCode, value: i32) -> InputEvent {
    InputEvent::new(EventType::ABSOLUTE.0, axis.0, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Curve, PenConfig};

    #[test]
    fn identity_mapping() {
        let pen = PenConfig::default();
        assert_eq!(
            transform_point(&pen, 0, 0, 50800, 31750, 50800, 31750),
            (0, 0)
        );
        assert_eq!(
            transform_point(&pen, 50800, 31750, 50800, 31750, 50800, 31750),
            (50800, 31750)
        );
        assert_eq!(
            transform_point(&pen, 25400, 15875, 50800, 31750, 50800, 31750),
            (25400, 15875)
        );
    }

    #[test]
    fn area_crop_maps_into_full_range() {
        let pen = PenConfig {
            area: [0.5, 0.5, 1.0, 1.0],
            ..PenConfig::default()
        };
        assert_eq!(
            transform_point(&pen, 25400, 15875, 50800, 31750, 50800, 31750),
            (0, 0)
        );
        assert_eq!(
            transform_point(&pen, 50800, 31750, 50800, 31750, 50800, 31750),
            (50800, 31750)
        );
    }

    #[test]
    fn rotation_90_swaps_output_ranges() {
        let pen = PenConfig {
            rotation: 90,
            ..PenConfig::default()
        };
        // Output ranges are swapped for 90/270 degree rotation.
        assert_eq!(
            transform_point(&pen, 0, 0, 50800, 31750, 31750, 50800),
            (0, 50800)
        );
        assert_eq!(
            transform_point(&pen, 50800, 31750, 50800, 31750, 31750, 50800),
            (31750, 0)
        );
    }

    #[test]
    fn pressure_curve_endpoints_are_stable() {
        assert_eq!(Curve::Linear.gamma(), 1.0);
        assert!(Curve::Soft.gamma() < 1.0);
        assert!(Curve::Hard.gamma() > 1.0);
        assert_eq!(pressure_value(0, 0, 8191, Curve::Linear), 0);
        assert_eq!(pressure_value(8191, 0, 8191, Curve::Linear), 8191);
        assert_eq!(pressure_value(4096, 0, 8191, Curve::Linear), 4096);
        assert_eq!(pressure_value(100, 200, 8191, Curve::Linear), 0);
        assert_eq!(pressure_value(9000, 0, 8191, Curve::Linear), 8191);
    }

    #[test]
    fn tilt_calibration_offsets_scales_and_clamps() {
        assert_eq!(tilt_value(0, 0, 1.0, 80, true), 0);
        assert_eq!(tilt_value(80, 0, 1.0, 80, true), 80);
        assert_eq!(tilt_value(-80, 0, 1.0, 80, true), -80);
        assert_eq!(tilt_value(90, 0, 1.0, 80, true), 80);
        assert_eq!(tilt_value(10, 5, 1.0, 80, true), 5);
        assert_eq!(tilt_value(10, 0, 2.0, 80, true), 20);
        assert_eq!(tilt_value(10, 0, 1.0, 80, false), 0);
    }
}
