//! Configuration schema, defaults, and merging.

use crate::keymap;
use crate::registry::DeviceSpec;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Return the default configuration path.
pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("veikk-rs")
        .join("config.toml")
}

/// Top-level configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub device: DeviceConfig,
    pub pen: PenConfig,
    pub key: Vec<KeyMapping>,
    pub dial: DialConfig,
}

/// Device selection and range overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceConfig {
    /// When set, only this PID is bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_x: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_y: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_pressure: Option<u32>,
    /// Pressure value that maps to zero (default 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_pressure: Option<u16>,
    /// Raw tilt magnitude mapped to the full ABS_TILT range (default per device).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tilt_range: Option<u8>,
}

/// Pen behaviour.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PenConfig {
    pub curve: Curve,
    /// Crop rectangle `[left, top, right, bottom]`, each in `0.0..=1.0`.
    pub area: [f32; 4],
    /// Rotation in degrees: 0, 90, 180 or 270.
    pub rotation: u16,
    pub tilt: TiltConfig,
    pub buttons: PenButtons,
}

impl Default for PenConfig {
    fn default() -> Self {
        Self {
            curve: Curve::Linear,
            area: [0.0, 0.0, 1.0, 1.0],
            rotation: 0,
            tilt: TiltConfig::default(),
            buttons: PenButtons::default(),
        }
    }
}

/// Pen side-button actions.
///
/// `button1` / `button2` refer to the status bits in the pen report. `None`
/// means "emit the standard BTN_STYLUS / BTN_STYLUS2 event". The built-in
/// default maps button 2 to the vendor-style Pen/Eraser toggle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PenButtons {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button1: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button2: Option<Action>,
}

impl Default for PenButtons {
    fn default() -> Self {
        Self {
            button1: None,
            button2: Some(Action::ToggleTool),
        }
    }
}

/// Tilt calibration. The raw `i8` report values are adjusted by `offset` and
/// `scale`, then clamped to `[-range, +range]` on the virtual axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TiltConfig {
    pub enabled: bool,
    pub offset_x: i8,
    pub offset_y: i8,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl Default for TiltConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            offset_x: 0,
            offset_y: 0,
            scale_x: 1.0,
            scale_y: 1.0,
        }
    }
}

/// Pressure response curve preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Curve {
    Linear,
    Soft,
    Hard,
}

impl Curve {
    pub fn gamma(self) -> f32 {
        match self {
            Curve::Linear => 1.0,
            Curve::Soft => 0.65,
            Curve::Hard => 1.55,
        }
    }
}

/// One pad key mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyMapping {
    pub index: u8,
    pub action: Action,
}

/// One dial group (clockwise / counter-clockwise actions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialGroup {
    pub cw: Action,
    pub ccw: Action,
}

/// Dial configuration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DialConfig {
    /// 1-based pad key that cycles dial groups; 0 or absent disables it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switch_key: Option<u8>,
    /// Flip clockwise / counter-clockwise.
    pub invert: bool,
    /// Actions used when `groups` is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cw: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ccw: Option<Action>,
    pub groups: Vec<DialGroup>,
}

/// Action performed by a key or dial detent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Tap a key combination (press and release).
    Keys { keys: Vec<String> },
    /// Hold keys while the pad key is held.
    Hold { keys: Vec<String> },
    /// Press a mouse button.
    Mouse { button: String },
    /// Emit relative wheel steps.
    Wheel { value: i32 },
    /// Explicitly unmapped.
    None,
    /// Emit the standard stylus button event.
    Stylus,
    /// Switch the pen to eraser mode.
    Eraser,
    /// Switch the pen back to pen mode.
    PenTool,
    /// Toggle between pen and eraser mode.
    ToggleTool,
}

impl Config {
    /// Build the built-in defaults for one device.
    pub fn for_spec(spec: &DeviceSpec) -> Self {
        Self {
            device: DeviceConfig {
                pid: Some(spec.pid),
                max_x: Some(spec.max_x),
                max_y: Some(spec.max_y),
                max_pressure: Some(spec.max_pressure),
                min_pressure: Some(0),
                tilt_range: Some(spec.tilt_range),
            },
            pen: PenConfig::default(),
            key: keymap::default_keymap(&spec.profile, spec.key_count),
            dial: keymap::default_dial(&spec.profile, spec.key_count),
        }
    }

    /// Load and merge a user config on top of the device defaults.
    pub fn load_for(spec: &DeviceSpec, path: &Path) -> Result<Self> {
        let mut config = Self::for_spec(spec);
        if path.exists() {
            let text = fs::read_to_string(path)
                .with_context(|| format!("reading config {}", path.display()))?;
            let user: Config = toml::from_str(&text)
                .with_context(|| format!("parsing config {}", path.display()))?;
            config.merge(user);
        }
        config.validate(spec)?;
        Ok(config)
    }

    /// Merge user values over the built-in defaults.
    ///
    /// Keys are merged by index. A key mapping with `action = { type = "none" }`
    /// disables the built-in action. Dial groups replace the defaults when the
    /// user provides any; otherwise `cw` / `ccw` replace group 0.
    pub fn merge(&mut self, user: Config) {
        if user.device.pid.is_some() {
            self.device.pid = user.device.pid;
        }
        if user.device.max_x.is_some() {
            self.device.max_x = user.device.max_x;
        }
        if user.device.max_y.is_some() {
            self.device.max_y = user.device.max_y;
        }
        if user.device.max_pressure.is_some() {
            self.device.max_pressure = user.device.max_pressure;
        }
        if user.device.min_pressure.is_some() {
            self.device.min_pressure = user.device.min_pressure;
        }
        if user.device.tilt_range.is_some() {
            self.device.tilt_range = user.device.tilt_range;
        }

        if user.pen != PenConfig::default() {
            self.pen = user.pen;
        }

        for mapping in user.key {
            if let Some(existing) = self.key.iter_mut().find(|k| k.index == mapping.index) {
                *existing = mapping;
            } else {
                self.key.push(mapping);
            }
        }
        self.key.sort_by_key(|m| m.index);

        if user.dial.switch_key.is_some() {
            self.dial.switch_key = user.dial.switch_key;
        }
        if user.dial.invert {
            self.dial.invert = true;
        }
        if !user.dial.groups.is_empty() {
            self.dial.groups = user.dial.groups;
        } else if user.dial.cw.is_some() || user.dial.ccw.is_some() {
            if self.dial.groups.is_empty() {
                self.dial.groups.push(DialGroup {
                    cw: Action::None,
                    ccw: Action::None,
                });
            }
            if let Some(cw) = user.dial.cw {
                self.dial.groups[0].cw = cw;
            }
            if let Some(ccw) = user.dial.ccw {
                self.dial.groups[0].ccw = ccw;
            }
        }
    }

    /// Validate values that serde cannot check.
    pub fn validate(&self, spec: &DeviceSpec) -> Result<()> {
        let [left, top, right, bottom] = self.pen.area;
        if !(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite()) {
            bail!("pen.area values must be finite");
        }
        if !(0.0..=1.0).contains(&left)
            || !(0.0..=1.0).contains(&top)
            || !(0.0..=1.0).contains(&right)
            || !(0.0..=1.0).contains(&bottom)
        {
            bail!("pen.area values must be between 0.0 and 1.0");
        }
        if left >= right || top >= bottom {
            bail!("pen.area must satisfy left < right and top < bottom");
        }
        if !matches!(self.pen.rotation, 0 | 90 | 180 | 270) {
            bail!("pen.rotation must be 0, 90, 180 or 270");
        }

        if let Some(range) = self.device.tilt_range {
            if range == 0 || range > 127 {
                bail!("device.tilt_range must be between 1 and 127");
            }
        }
        let min_pressure = self.device.min_pressure.unwrap_or(0);
        if let Some(max_pressure) = self.device.max_pressure {
            if max_pressure <= u32::from(min_pressure) {
                bail!("device.max_pressure must be greater than device.min_pressure");
            }
        }
        if !(self.pen.tilt.scale_x.is_finite() && self.pen.tilt.scale_x > 0.0) {
            bail!("pen.tilt.scale_x must be finite and greater than zero");
        }
        if !(self.pen.tilt.scale_y.is_finite() && self.pen.tilt.scale_y > 0.0) {
            bail!("pen.tilt.scale_y must be finite and greater than zero");
        }

        for mapping in &self.key {
            if mapping.index == 0 || mapping.index > spec.key_count {
                bail!(
                    "key index {} is out of range for {} (1..={})",
                    mapping.index,
                    spec.name,
                    spec.key_count
                );
            }
            check_action(&mapping.action)
                .with_context(|| format!("key {} action", mapping.index))?;
        }

        if let Some(switch) = self.dial.switch_key {
            if switch > spec.key_count {
                bail!(
                    "dial.switch_key {} is out of range for {} (1..={})",
                    switch,
                    spec.name,
                    spec.key_count
                );
            }
        }
        for (i, group) in self.dial.groups.iter().enumerate() {
            check_action(&group.cw).with_context(|| format!("dial group {i} cw action"))?;
            check_action(&group.ccw).with_context(|| format!("dial group {i} ccw action"))?;
        }
        if let Some(action) = &self.dial.cw {
            check_action(action).context("dial.cw action")?;
        }
        if let Some(action) = &self.dial.ccw {
            check_action(action).context("dial.ccw action")?;
        }

        Ok(())
    }

    /// Serialize the configuration to TOML.
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).context("serializing config")
    }
}

fn check_action(action: &Action) -> Result<()> {
    match action {
        Action::Keys { keys } | Action::Hold { keys } => {
            if keys.is_empty() {
                bail!("at least one key is required");
            }
            for key in keys {
                if keymap::keycode(key).is_none() {
                    bail!("unknown key name {key:?}");
                }
            }
        }
        Action::Mouse { button } => {
            if keymap::mouse_button(button).is_none() {
                bail!("unknown mouse button {button:?}");
            }
        }
        Action::Wheel { value } => {
            if *value == 0 {
                bail!("wheel value must not be zero");
            }
        }
        Action::None | Action::Stylus | Action::Eraser | Action::PenTool | Action::ToggleTool => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a15() -> &'static DeviceSpec {
        crate::registry::find_by_pid(0x0006).unwrap()
    }

    #[test]
    fn defaults_include_the_verified_a15_keymap() {
        let config = Config::for_spec(a15());
        assert_eq!(config.device.pid, Some(0x0006));
        assert_eq!(config.device.max_y, Some(31750));
        assert_eq!(config.device.tilt_range, Some(80));
        assert!(config.pen.tilt.enabled);
        assert_eq!(config.pen.tilt.offset_x, 0);
        assert_eq!(config.pen.buttons.button2, Some(Action::ToggleTool));
        assert_eq!(config.key.len(), 12);
        assert_eq!(config.dial.groups.len(), 3);
        assert_eq!(config.dial.switch_key, Some(0));
    }

    #[test]
    fn merge_replaces_by_index_and_supports_none() {
        let toml = r#"
            [[key]]
            index = 1
            action = { type = "keys", keys = ["F6"] }

            [[key]]
            index = 2
            action = { type = "none" }
        "#;
        let user: Config = toml::from_str(toml).unwrap();
        let mut config = Config::for_spec(a15());
        config.merge(user);
        config.validate(a15()).unwrap();

        assert_eq!(
            config.key.iter().find(|k| k.index == 1).unwrap().action,
            Action::Keys {
                keys: vec!["F6".into()]
            }
        );
        assert_eq!(
            config.key.iter().find(|k| k.index == 2).unwrap().action,
            Action::None
        );
        assert_eq!(config.key.len(), 12);
    }

    #[test]
    fn invalid_area_is_rejected() {
        let mut config = Config::for_spec(a15());
        config.pen.area = [0.5, 0.0, 0.4, 1.0];
        assert!(config.validate(a15()).is_err());
    }

    #[test]
    fn unknown_key_name_is_rejected() {
        let mut config = Config::for_spec(a15());
        config.key[0].action = Action::Keys {
            keys: vec!["NOT_A_KEY".into()],
        };
        assert!(config.validate(a15()).is_err());
    }

    #[test]
    fn roundtrip_toml() {
        let config = Config::for_spec(a15());
        let text = config.to_toml().unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.key.len(), 12);
        assert_eq!(parsed.dial.groups.len(), 3);
    }
}
