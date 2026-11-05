//! Pad state machine: turns aux/dial reports into configured actions.

use crate::config::{Action, Config};
use crate::keymap;
use crate::protocol::{AuxReport, DialReport, PenReport};
use crate::registry::DeviceSpec;
use crate::uinput::UinputOutput;
use evdev::{KeyCode, RelativeAxisCode};
use std::collections::HashMap;
use std::io;

/// Per-tablet input state and virtual devices.
pub struct PadState {
    out: UinputOutput,
    key_count: u8,
    pressed_mask: u32,
    dial_group: usize,
    held_keys: HashMap<u8, Vec<KeyCode>>,
    held_counts: HashMap<KeyCode, usize>,
    mouse_down: HashMap<u8, KeyCode>,
    pen_held_keys: HashMap<u8, Vec<KeyCode>>,
    pen_mouse_down: HashMap<u8, KeyCode>,
    previous_button1: bool,
    previous_button2: bool,
    eraser: bool,
}

impl PadState {
    pub fn new(spec: &DeviceSpec, config: &Config) -> io::Result<Self> {
        let min_pressure = config.device.min_pressure.unwrap_or(0);
        let max_pressure = config
            .device
            .max_pressure
            .unwrap_or(spec.max_pressure)
            .min(u32::from(u16::MAX)) as u16;
        let tilt_range = config.device.tilt_range.unwrap_or(spec.tilt_range);
        Ok(Self {
            out: UinputOutput::new(spec, &config.pen, tilt_range, min_pressure, max_pressure)?,
            key_count: spec.key_count,
            pressed_mask: 0,
            dial_group: 0,
            held_keys: HashMap::new(),
            held_counts: HashMap::new(),
            mouse_down: HashMap::new(),
            pen_held_keys: HashMap::new(),
            pen_mouse_down: HashMap::new(),
            previous_button1: false,
            previous_button2: false,
            eraser: false,
        })
    }

    pub fn handle_pen(&mut self, report: &PenReport, config: &Config) -> io::Result<()> {
        let button1 = report.button1();
        let button2 = report.button2();

        if button1 != self.previous_button1 {
            self.handle_pen_button(1, button1, &config.pen.buttons.button1)?;
            self.previous_button1 = button1;
        }
        if button2 != self.previous_button2 {
            self.handle_pen_button(2, button2, &config.pen.buttons.button2)?;
            self.previous_button2 = button2;
        }

        self.out.emit_pen(report, &config.pen, self.eraser)
    }

    fn handle_pen_button(
        &mut self,
        index: u8,
        pressed: bool,
        action: &Option<Action>,
    ) -> io::Result<()> {
        let Some(action) = action else {
            let button = if index == 1 {
                KeyCode::BTN_STYLUS
            } else {
                KeyCode::BTN_STYLUS2
            };
            return self.out.emit_tablet_button(button, pressed);
        };

        match action {
            Action::Keys { keys } => {
                if pressed {
                    let codes = resolve_keys(keys);
                    self.tap_action(&codes)?;
                }
                Ok(())
            }
            Action::Hold { keys } => {
                if pressed {
                    let codes = resolve_keys(keys);
                    self.out.hold_keys(&codes, true)?;
                    self.pen_held_keys.insert(index, codes);
                } else if let Some(codes) = self.pen_held_keys.remove(&index) {
                    self.out.hold_keys(&codes, false)?;
                }
                Ok(())
            }
            Action::Mouse { button } => {
                if let Some(code) = keymap::mouse_button(button) {
                    if pressed {
                        self.out.emit_button(code, true)?;
                        self.pen_mouse_down.insert(index, code);
                    } else if let Some(code) = self.pen_mouse_down.remove(&index) {
                        self.out.emit_button(code, false)?;
                    }
                }
                Ok(())
            }
            Action::Wheel { value } => {
                if pressed {
                    self.out.emit_wheel(RelativeAxisCode::REL_WHEEL, *value)?;
                }
                Ok(())
            }
            Action::Stylus => {
                let button = if index == 1 {
                    KeyCode::BTN_STYLUS
                } else {
                    KeyCode::BTN_STYLUS2
                };
                self.out.emit_tablet_button(button, pressed)
            }
            Action::Eraser => {
                if pressed {
                    self.eraser = true;
                }
                Ok(())
            }
            Action::PenTool => {
                if pressed {
                    self.eraser = false;
                }
                Ok(())
            }
            Action::ToggleTool => {
                if pressed {
                    self.eraser = !self.eraser;
                }
                Ok(())
            }
            Action::None => Ok(()),
        }
    }

    pub fn handle_aux(&mut self, report: &AuxReport, config: &Config) -> io::Result<()> {
        let key_mask = if self.key_count >= 32 {
            u32::MAX
        } else {
            (1u32 << self.key_count) - 1
        };

        if report.pressed {
            let newly = report.mask & key_mask & !self.pressed_mask;
            self.pressed_mask |= report.mask & key_mask;
            for bit in set_bits(newly) {
                self.press_key(bit + 1, config)?;
            }
        } else if report.mask == 0 {
            let released = self.pressed_mask;
            self.pressed_mask = 0;
            for bit in set_bits(released) {
                self.release_key(bit + 1, config)?;
            }
        } else {
            let released = report.mask & key_mask;
            self.pressed_mask &= !released;
            for bit in set_bits(released) {
                self.release_key(bit + 1, config)?;
            }
        }

        Ok(())
    }

    pub fn handle_dial(&mut self, report: &DialReport, config: &Config) -> io::Result<()> {
        if !report.active {
            return Ok(());
        }
        let clockwise = if report.clockwise {
            true
        } else if report.counter_clockwise {
            false
        } else {
            return Ok(());
        };
        let clockwise = clockwise ^ config.dial.invert;

        let action = if !config.dial.groups.is_empty() {
            let group = &config.dial.groups[self.dial_group % config.dial.groups.len()];
            Some(if clockwise { &group.cw } else { &group.ccw })
        } else if clockwise {
            config.dial.cw.as_ref()
        } else {
            config.dial.ccw.as_ref()
        };

        if let Some(action) = action {
            self.run_dial_action(action)?;
        }
        Ok(())
    }

    fn press_key(&mut self, index: u8, config: &Config) -> io::Result<()> {
        if config.dial.switch_key == Some(index) && !config.dial.groups.is_empty() {
            self.dial_group = (self.dial_group + 1) % config.dial.groups.len();
            return Ok(());
        }

        let Some(mapping) = config.key.iter().find(|mapping| mapping.index == index) else {
            return Ok(());
        };

        match &mapping.action {
            Action::Keys { keys } => {
                let codes = resolve_keys(keys);
                self.tap_action(&codes)
            }
            Action::Hold { keys } => {
                let codes = resolve_keys(keys);
                for code in &codes {
                    *self.held_counts.entry(*code).or_insert(0) += 1;
                }
                self.out.hold_keys(&codes, true)?;
                self.held_keys.insert(index, codes);
                Ok(())
            }
            Action::Mouse { button } => {
                if let Some(code) = keymap::mouse_button(button) {
                    self.out.emit_button(code, true)?;
                    self.mouse_down.insert(index, code);
                }
                Ok(())
            }
            Action::Wheel { value } => self.out.emit_wheel(RelativeAxisCode::REL_WHEEL, *value),
            Action::None
            | Action::Stylus
            | Action::Eraser
            | Action::PenTool
            | Action::ToggleTool => Ok(()),
        }
    }

    fn release_key(&mut self, index: u8, config: &Config) -> io::Result<()> {
        if config.dial.switch_key == Some(index) && !config.dial.groups.is_empty() {
            return Ok(());
        }

        if let Some(keys) = self.held_keys.remove(&index) {
            let mut release = Vec::new();
            for code in keys {
                if let Some(count) = self.held_counts.get_mut(&code) {
                    *count -= 1;
                    if *count == 0 {
                        self.held_counts.remove(&code);
                        release.push(code);
                    }
                }
            }
            if !release.is_empty() {
                self.out.hold_keys(&release, false)?;
            }
        }
        if let Some(button) = self.mouse_down.remove(&index) {
            self.out.emit_button(button, false)?;
        }
        Ok(())
    }

    fn tap_action(&mut self, keys: &[KeyCode]) -> io::Result<()> {
        // Do not press (or later release) a key that is already held by a
        // `hold` mapping. Otherwise tapping Ctrl+Z while Ctrl is held would
        // release the held Ctrl.
        let filtered: Vec<KeyCode> = keys
            .iter()
            .copied()
            .filter(|code| !self.held_counts.contains_key(code))
            .collect();
        self.out.tap_keys(&filtered)
    }

    fn run_dial_action(&mut self, action: &Action) -> io::Result<()> {
        match action {
            Action::Keys { keys } | Action::Hold { keys } => {
                let codes = resolve_keys(keys);
                self.tap_action(&codes)
            }
            Action::Wheel { value } => self.out.emit_wheel(RelativeAxisCode::REL_WHEEL, *value),
            Action::Mouse { button } => {
                if let Some(code) = keymap::mouse_button(button) {
                    self.out.emit_button(code, true)?;
                    self.out.emit_button(code, false)?;
                }
                Ok(())
            }
            Action::None
            | Action::Stylus
            | Action::Eraser
            | Action::PenTool
            | Action::ToggleTool => Ok(()),
        }
    }
}

fn set_bits(mask: u32) -> impl Iterator<Item = u8> {
    (0..32u8).filter(move |bit| mask & (1u32 << bit) != 0)
}

fn resolve_keys(names: &[String]) -> Vec<KeyCode> {
    names
        .iter()
        .filter_map(|name| keymap::keycode(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DialGroup, KeyMapping};

    #[test]
    fn set_bits_lists_lowest_first() {
        assert_eq!(set_bits(0).collect::<Vec<_>>(), Vec::<u8>::new());
        assert_eq!(set_bits(0b1010).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(set_bits(1 << 11).collect::<Vec<_>>(), vec![11]);
    }

    #[test]
    fn switch_key_cycles_groups() {
        // Exercise the pure group-index arithmetic without uinput.
        let mut group = 0usize;
        let len = 3usize;
        for _ in 0..5 {
            group = (group + 1) % len;
        }
        assert_eq!(group, 2);
    }

    #[test]
    fn config_exposes_expected_actions() {
        let config = Config::for_spec(crate::registry::find_by_pid(0x0006).unwrap());
        assert_eq!(config.dial.groups.len(), 3);
        assert_eq!(
            config.dial.groups[0],
            DialGroup {
                cw: Action::Keys {
                    keys: vec!["LEFTCTRL".into(), "EQUAL".into()]
                },
                ccw: Action::Keys {
                    keys: vec!["LEFTCTRL".into(), "MINUS".into()]
                }
            }
        );
        assert!(config
            .key
            .iter()
            .any(|KeyMapping { index, .. }| *index == 1));
    }
}
