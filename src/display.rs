//! MangoWC output mapping helper.
//!
//! On Wayland the compositor owns the tablet-to-output mapping. MangoWC
//! exposes a `device_rule` for this; the driver cannot do it portably. This
//! module writes a small, clearly marked rule block into MangoWC's
//! `cfg/input.conf` and reloads the compositor.

use crate::registry;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const START_MARKER: &str = "# >>> veikk-rs tablet output (managed by veikkctl) >>>";
const END_MARKER: &str = "# <<< veikk-rs tablet output <<<";

#[derive(Debug, Deserialize)]
struct MonitorList {
    monitors: Vec<Monitor>,
}

/// One MangoWC monitor.
#[derive(Debug, Clone, Deserialize)]
pub struct Monitor {
    pub name: String,
    pub active: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl Monitor {
    pub fn description(&self) -> String {
        format!(
            "{:<12} {}x{} at ({}, {}) scale {}{}",
            self.name,
            self.width,
            self.height,
            self.x,
            self.y,
            self.scale,
            if self.active { " [active]" } else { "" }
        )
    }
}

/// Whether MangoWC's IPC tool is reachable.
pub fn is_available() -> bool {
    Command::new("mmsg")
        .args(["get", "version"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// List monitors through MangoWC's IPC.
pub fn monitors() -> Result<Vec<Monitor>> {
    let output = Command::new("mmsg")
        .args(["get", "all-monitors"])
        .output()
        .context("running `mmsg get all-monitors` (is MangoWC running?)")?;
    if !output.status.success() {
        bail!(
            "`mmsg get all-monitors` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let parsed: MonitorList =
        serde_json::from_slice(&output.stdout).context("parsing `mmsg get all-monitors` output")?;
    Ok(parsed.monitors)
}

/// Path of the MangoWC input configuration file.
pub fn config_path() -> Result<PathBuf> {
    let base = dirs::config_dir().context("cannot determine XDG config directory")?;
    Ok(base.join("mango").join("cfg").join("input.conf"))
}

/// Names of the virtual tablet devices that MangoWC should match.
pub fn tablet_names() -> Vec<String> {
    let mut names: Vec<String> = crate::device::scan()
        .into_iter()
        .map(|detected| format!("{} Tablet (veikk-rs)", detected.spec.name))
        .collect();

    if names.is_empty() {
        names = registry::all()
            .iter()
            .map(|spec| format!("{} Tablet (veikk-rs)", spec.name))
            .collect();
    }

    names.sort();
    names.dedup();
    names
}

/// Pin every supported tablet to `monitor`, or make it follow the focused one.
pub fn set_output(monitor: Option<&str>, follow_focus: bool) -> Result<()> {
    let option = if follow_focus {
        "map_focus_monitor:1".to_string()
    } else {
        let name = monitor.context("a monitor name is required")?;
        if !monitors()?.iter().any(|m| m.name == name) {
            bail!("unknown monitor {name:?}; run `veikkctl display list`");
        }
        format!("monitor:{name}")
    };

    let names = tablet_names();
    if names.is_empty() {
        bail!("no supported tablet found");
    }

    let mut block = vec![START_MARKER.to_string()];
    for name in &names {
        block.push(format!("device_rule=name:{name},{option}"));
    }
    block.push(END_MARKER.to_string());

    let path = config_path()?;
    let existing = if path.exists() {
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?
    } else {
        String::from("# MangoWC input configuration\n")
    };
    let mut lines = remove_block(existing.lines().map(str::to_string).collect());
    lines.extend(block);
    let mut content = lines.join("\n");
    content.push('\n');

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(&path, content).with_context(|| format!("writing {}", path.display()))?;
    reload()?;

    if follow_focus {
        println!("Tablet will follow the focused monitor.");
    } else if let Some(monitor) = monitor {
        println!("Tablet pinned to {monitor}.");
    }
    println!("Updated {}.", path.display());
    Ok(())
}

/// Remove the managed block and reload MangoWC.
pub fn clear_output() -> Result<()> {
    let path = config_path()?;
    if !path.exists() {
        println!("No MangoWC input configuration at {}.", path.display());
        return Ok(());
    }
    let existing =
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let lines = remove_block(existing.lines().map(str::to_string).collect());
    let mut content = lines.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }
    fs::write(&path, content).with_context(|| format!("writing {}", path.display()))?;
    reload()?;
    println!("Removed the veikk-rs output rule from {}.", path.display());
    Ok(())
}

/// Current managed rule lines, if any.
pub fn current_block() -> Result<Option<Vec<String>>> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let existing =
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut block = Vec::new();
    let mut inside = false;
    for line in existing.lines() {
        if line.trim() == START_MARKER {
            inside = true;
            continue;
        }
        if line.trim() == END_MARKER {
            inside = false;
            continue;
        }
        if inside {
            block.push(line.to_string());
        }
    }
    Ok((!block.is_empty()).then_some(block))
}

fn remove_block(lines: Vec<String>) -> Vec<String> {
    let mut result = Vec::new();
    let mut inside = false;
    for line in lines {
        if line.trim() == START_MARKER {
            inside = true;
            continue;
        }
        if line.trim() == END_MARKER {
            inside = false;
            continue;
        }
        if !inside {
            result.push(line);
        }
    }
    while result.last().is_some_and(|line| line.trim().is_empty()) {
        result.pop();
    }
    result
}

fn reload() -> Result<()> {
    let output = Command::new("mmsg")
        .args(["dispatch", "reload_config"])
        .output()
        .context("running `mmsg dispatch reload_config`")?;
    if !output.status.success() {
        bail!(
            "`mmsg dispatch reload_config` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Instructions for compositors without a MangoWC-style helper.
pub fn print_generic_help() {
    println!("MangoWC IPC (`mmsg`) is not available.");
    println!("Tablet-to-monitor mapping is a compositor setting; use:");
    println!("  GNOME:     Settings -> Wacom Tablet / Tablet -> Map to Monitor");
    println!("  KDE:       System Settings -> Input Devices -> Graphic Tablet -> Map to display");
    println!("  Sway:      input <device> map_to_output <output>");
    println!("  Hyprland:  device {{ name = <device>; output = <output> }}");
    println!();
    println!("Alternatively, crop the tablet with `[pen] area` in the veikk-rs config.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_the_managed_block() {
        let lines = vec![
            "xkb_rules_layout = us".to_string(),
            START_MARKER.to_string(),
            "device_rule=name:A,monitor:HDMI-A-1".to_string(),
            END_MARKER.to_string(),
            "accel_profile = 1".to_string(),
        ];
        let result = remove_block(lines);
        assert_eq!(result, vec!["xkb_rules_layout = us", "accel_profile = 1"]);
    }

    #[test]
    fn removes_a_block_at_the_end() {
        let lines = vec![
            "accel_profile = 1".to_string(),
            START_MARKER.to_string(),
            "device_rule=name:A,monitor:HDMI-A-1".to_string(),
            END_MARKER.to_string(),
        ];
        assert_eq!(remove_block(lines), vec!["accel_profile = 1"]);
    }
}
