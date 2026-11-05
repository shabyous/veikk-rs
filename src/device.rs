//! Device discovery, hidraw I/O, and the per-device worker loop.

use crate::action::PadState;
use crate::config::Config;
use crate::protocol::{self, Report, REPORT_LEN};
use crate::registry::{self, DeviceSpec};
use anyhow::{Context, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;
use tracing::{debug, error, info, warn};

/// A supported tablet found in `/sys/class/hidraw`.
#[derive(Debug, Clone)]
pub struct DetectedDevice {
    pub path: PathBuf,
    pub pid: u16,
    pub spec: &'static DeviceSpec,
}

/// Scan sysfs for supported tablets and return their interface-2 hidraw nodes.
pub fn scan() -> Vec<DetectedDevice> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/hidraw") else {
        return found;
    };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("hidraw") {
            continue;
        }
        let uevent = match fs::read_to_string(entry.path().join("device/uevent")) {
            Ok(text) => text,
            Err(_) => continue,
        };
        let Some((vendor, product)) = parse_hid_id(&uevent) else {
            continue;
        };
        if vendor != 0x2feb {
            continue;
        }
        if !is_interface_2(&uevent) {
            continue;
        }
        let Some(spec) = registry::find_by_pid(product) else {
            continue;
        };
        let path = PathBuf::from("/dev").join(&name);
        if !path.exists() {
            continue;
        }
        found.push(DetectedDevice {
            path,
            pid: product,
            spec,
        });
    }

    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn parse_hid_id(uevent: &str) -> Option<(u16, u16)> {
    let line = uevent.lines().find(|line| line.starts_with("HID_ID="))?;
    let value = line.strip_prefix("HID_ID=")?;
    let mut parts = value.split(':');
    let _bus = parts.next()?;
    let vendor = u16::from_str_radix(parts.next()?, 16).ok()?;
    let product = u16::from_str_radix(parts.next()?, 16).ok()?;
    Some((vendor, product))
}

fn is_interface_2(uevent: &str) -> bool {
    uevent
        .lines()
        .find(|line| line.starts_with("HID_PHYS="))
        .map(|line| line.trim_end().ends_with("/input2"))
        .unwrap_or(false)
}

/// Open the hidraw node and send the vendor initialization report.
pub fn open_and_init(path: &Path) -> Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;

    // 09 01 04: vendor mode setup. The device acknowledges with 09 81 04.
    if let Err(err) = file.write_all(&[0x09, 0x01, 0x04]) {
        warn!(path = %path.display(), %err, "init report failed; continuing");
    }
    Ok(file)
}

/// per-device worker: owns the hidraw file and the uinput devices.
pub fn run_worker(detected: DetectedDevice, config: Arc<RwLock<Config>>, stop: Arc<AtomicBool>) {
    info!(
        path = %detected.path.display(),
        pid = format_args!("0x{:04x}", detected.pid),
        model = %detected.spec.name,
        "tablet connected"
    );

    let mut file = match open_and_init(&detected.path) {
        Ok(file) => file,
        Err(err) => {
            error!(path = %detected.path.display(), %err, "cannot open tablet");
            return;
        }
    };

    let mut state = {
        let config = config.read().expect("config lock poisoned");
        match PadState::new(detected.spec, &config) {
            Ok(state) => state,
            Err(err) => {
                error!(%err, "cannot create uinput devices; is /dev/uinput writable?");
                return;
            }
        }
    };

    let mut buf = [0u8; 64];
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }

        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                for chunk in buf[..n].chunks_exact(REPORT_LEN) {
                    let config = config.read().expect("config lock poisoned");
                    let result = match protocol::parse(chunk) {
                        Some(Report::Pen(report)) => state.handle_pen(&report, &config),
                        Some(Report::Aux(report)) => state.handle_aux(&report, &config),
                        Some(Report::Dial(report)) => state.handle_dial(&report, &config),
                        Some(Report::Ack(ack)) => {
                            debug!(command = ack.command, argument = ack.argument, "tablet ack");
                            Ok(())
                        }
                        Some(Report::Touch(_)) | Some(Report::Unknown) | None => Ok(()),
                    };
                    if let Err(err) = result {
                        error!(%err, "failed to emit input event");
                        return;
                    }
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(err) => {
                debug!(%err, "hidraw read failed; device probably removed");
                break;
            }
        }
    }

    info!(
        path = %detected.path.display(),
        model = %detected.spec.name,
        "tablet disconnected"
    );
}

/// Print raw and decoded reports until interrupted.
pub fn monitor(mut file: File) -> Result<()> {
    let mut buf = [0u8; 64];
    loop {
        let n = file.read(&mut buf).context("reading reports")?;
        if n == 0 {
            return Ok(());
        }
        for chunk in buf[..n].chunks_exact(REPORT_LEN) {
            let hex = chunk
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            match protocol::parse(chunk) {
                Some(Report::Pen(report)) => println!(
                    "{hex}  pen x={} y={} pressure={} tilt=({},{}) status=0x{:02x} in_range={} tip={} b1={} b2={}",
                    report.x,
                    report.y,
                    report.pressure,
                    report.tilt_x,
                    report.tilt_y,
                    report.status,
                    report.in_range(),
                    report.tip(),
                    report.button1(),
                    report.button2()
                ),
                Some(Report::Aux(report)) => println!(
                    "{hex}  aux pressed={} mask=0x{:08x} keys={:?}",
                    report.pressed,
                    report.mask,
                    report.keys().collect::<Vec<_>>()
                ),
                Some(Report::Dial(report)) => println!(
                    "{hex}  dial active={} cw={} ccw={}",
                    report.active, report.clockwise, report.counter_clockwise
                ),
                Some(Report::Ack(ack)) => {
                    println!("{hex}  ack command={} argument={}", ack.command, ack.argument)
                }
                Some(Report::Touch(touch)) => {
                    println!("{hex}  touch status=0x{:02x} buttons=0x{:02x}", touch.status, touch.buttons)
                }
                Some(Report::Unknown) | None => println!("{hex}  unknown"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A15_UEVENT: &str = "DRIVER=hid-generic\n\
HID_ID=0003:00002FEB:00000006\n\
HID_NAME=VEIKK.INC A15PRO\n\
HID_PHYS=usb-0000:00:14.0-5/input2\n\
MODALIAS=hid:b0003g0001v00002FEBp00000006\n";

    #[test]
    fn parses_hid_id() {
        assert_eq!(parse_hid_id(A15_UEVENT), Some((0x2feb, 0x0006)));
    }

    #[test]
    fn accepts_only_interface_2() {
        assert!(is_interface_2(A15_UEVENT));
        assert!(!is_interface_2("HID_PHYS=usb-0000:00:14.0-5/input0\n"));
    }

    #[test]
    fn rejects_other_vendors() {
        let other = A15_UEVENT.replace("00002FEB", "00001234");
        assert_eq!(parse_hid_id(&other), Some((0x1234, 0x0006)));
    }
}
