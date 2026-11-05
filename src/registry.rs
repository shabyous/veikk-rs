//! Built-in device registry, compiled from `config/registry.toml`.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceSpec {
    pub pid: u16,
    pub name: String,
    pub profile: String,
    pub max_x: u32,
    pub max_y: u32,
    pub max_pressure: u32,
    /// Maximum absolute raw tilt value reported by the hardware.
    pub tilt_range: u8,
    pub key_count: u8,
    pub dial: bool,
}

#[derive(Debug, Deserialize)]
struct RegistryFile {
    device: Vec<DeviceSpec>,
}

fn registry() -> &'static [DeviceSpec] {
    static REGISTRY: OnceLock<Vec<DeviceSpec>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let parsed: RegistryFile = toml::from_str(include_str!("../config/registry.toml"))
            .expect("embedded device registry must be valid TOML");
        parsed.device
    })
}

/// All known devices.
pub fn all() -> &'static [DeviceSpec] {
    registry()
}

/// Look up a device by USB product ID.
pub fn find_by_pid(pid: u16) -> Option<&'static DeviceSpec> {
    all().iter().find(|spec| spec.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_contains_verified_devices() {
        let a15 = find_by_pid(0x0006).expect("A15 Pro must be registered");
        assert_eq!(a15.max_x, 50800);
        assert_eq!(a15.max_y, 31750);
        assert_eq!(a15.tilt_range, 80);
        assert_eq!(a15.key_count, 12);
        assert!(a15.dial);

        let hk860 = find_by_pid(0x0020).expect("HK860 must be registered");
        assert_eq!(hk860.key_count, 10);
        assert!(hk860.dial);
    }
}
