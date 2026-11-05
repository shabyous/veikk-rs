//! Wire protocol for VEIKK tablets that use the 13-byte vendor report format.
//!
//! Verified against a live VEIKK A15 Pro (VID `0x2feb`, PID `0x0006`) on
//! 2026-11-05. See `docs/superpowers/specs/` for the full analysis.

/// Report ID used by the vendor HID interface (interface 2).
pub const REPORT_ID: u8 = 0x09;
/// Total input report length, including the report ID.
pub const REPORT_LEN: usize = 13;

/// Decoded device report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Pen(PenReport),
    Aux(AuxReport),
    Dial(DialReport),
    Touch(TouchReport),
    Ack(AckReport),
    Unknown,
}

/// Pen report (`report[1] == 0x41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenReport {
    pub status: u8,
    pub x: u32,
    pub y: u32,
    pub pressure: u16,
    pub tilt_x: i8,
    pub tilt_y: i8,
}

impl PenReport {
    /// The pen is in radio range and above the surface.
    pub fn in_range(&self) -> bool {
        self.status != 0xC0 && (self.status & 0xA0) == 0xA0
    }

    /// The tip is touching the surface.
    pub fn tip(&self) -> bool {
        self.status & 0x01 != 0
    }

    /// First pen side button.
    pub fn button1(&self) -> bool {
        self.status & 0x02 != 0
    }

    /// Second pen side button.
    pub fn button2(&self) -> bool {
        self.status & 0x04 != 0
    }
}

/// Auxiliary buttons / dial report (`report[1] == 0x42`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuxReport {
    /// `report[3]`: true for a press report, false for a release report.
    pub pressed: bool,
    /// 32-bit little-endian button mask (`report[4..8]`).
    pub mask: u32,
}

impl AuxReport {
    /// 1-based key numbers present in the mask.
    pub fn keys(&self) -> impl Iterator<Item = u8> + '_ {
        (0..32u8)
            .filter(move |bit| self.mask & (1u32 << bit) != 0)
            .map(|bit| bit + 1)
    }
}

/// Dial report (`report[1] == 0x42`, `report[2] == 3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialReport {
    pub active: bool,
    pub clockwise: bool,
    pub counter_clockwise: bool,
}

/// Touchpad report (`report[1] == 0x43`). Not used by A15 Pro / HK860.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchReport {
    pub status: u8,
    pub buttons: u8,
}

/// Command acknowledgement (`report[1]` in `0x81..=0x83`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AckReport {
    pub command: u8,
    pub argument: u8,
}

/// Parse a 13-byte report.
///
/// Returns `None` when the buffer is too short or does not start with the
/// vendor report ID.
pub fn parse(report: &[u8]) -> Option<Report> {
    if report.len() < REPORT_LEN || report[0] != REPORT_ID {
        return None;
    }

    let report = match report[1] {
        0x41 => Report::Pen(PenReport {
            status: report[2],
            x: u32::from(report[3]) | (u32::from(report[4]) << 8) | (u32::from(report[5]) << 16),
            y: u32::from(report[6]) | (u32::from(report[7]) << 8) | (u32::from(report[8]) << 16),
            pressure: u16::from(report[9]) | (u16::from(report[10]) << 8),
            tilt_x: report[11] as i8,
            tilt_y: report[12] as i8,
        }),
        0x42 => match report[2] {
            1 => Report::Aux(AuxReport {
                pressed: report[3] != 0,
                mask: u32::from_le_bytes([report[4], report[5], report[6], report[7]]),
            }),
            3 => Report::Dial(DialReport {
                active: report[3] != 0,
                clockwise: report[4] & 0x02 != 0,
                counter_clockwise: report[4] & 0x01 != 0,
            }),
            _ => Report::Unknown,
        },
        0x43 => Report::Touch(TouchReport {
            status: report[2],
            buttons: report[3],
        }),
        0x81..=0x83 => Report::Ack(AckReport {
            command: report[1] & 0x3f,
            argument: report[2],
        }),
        _ => Report::Unknown,
    };

    Some(report)
}

/// Decode a raw 13-byte report from its hexadecimal representation.
///
/// Convenience helper used by the probe/monitor commands and tests.
pub fn parse_hex(hex: &str) -> Option<Report> {
    let bytes: Vec<u8> = hex
        .split_whitespace()
        .map(|part| u8::from_str_radix(part, 16))
        .collect::<Result<_, _>>()
        .ok()?;
    parse(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pen(hex: &str) -> PenReport {
        match parse_hex(hex).unwrap() {
            Report::Pen(p) => p,
            other => panic!("expected pen, got {other:?}"),
        }
    }

    #[test]
    fn hover_report() {
        let p = pen("09 41 a0 22 04 00 8e 04 00 00 00 00 00");
        assert_eq!(p.x, 0x0422);
        assert_eq!(p.y, 0x048e);
        assert_eq!(p.pressure, 0);
        assert!(p.in_range());
        assert!(!p.tip());
        assert!(!p.button1());
        assert!(!p.button2());
        assert_eq!((p.tilt_x, p.tilt_y), (0, 0));
    }

    #[test]
    fn tip_report() {
        let p = pen("09 41 a1 84 51 00 46 40 00 20 09 10 00");
        assert_eq!(p.x, 0x5184);
        assert_eq!(p.y, 0x4046);
        assert_eq!(p.pressure, 0x0920);
        assert!(p.in_range());
        assert!(p.tip());
        assert!(!p.button1());
        assert!(!p.button2());
        assert_eq!(p.tilt_x, 16);
        assert_eq!(p.tilt_y, 0);
    }

    #[test]
    fn pen_button_reports() {
        let b1 = pen("09 41 a2 2b 53 00 a7 3b 00 00 00 0f 00");
        assert!(b1.in_range());
        assert!(b1.button1());
        assert!(!b1.button2());

        let b2 = pen("09 41 a4 7d 55 00 3a 3c 00 00 00 12 00");
        assert!(b2.in_range());
        assert!(!b2.button1());
        assert!(b2.button2());
    }

    #[test]
    fn out_of_range_report() {
        let p = pen("09 41 c0 68 01 00 43 06 00 00 00 00 00");
        assert!(!p.in_range());
        assert!(!p.tip());
    }

    #[test]
    fn negative_tilt_is_signed() {
        let p = pen("09 41 a0 e6 46 00 b4 3b 00 00 00 17 ff");
        assert_eq!(p.tilt_x, 0x17);
        assert_eq!(p.tilt_y, -1);
    }

    #[test]
    fn aux_key_press_and_release() {
        let press = parse_hex("09 42 01 01 01 00 00 00 00 00 00 00 00").unwrap();
        match press {
            Report::Aux(a) => {
                assert!(a.pressed);
                assert_eq!(a.mask, 0x0000_0001);
                assert_eq!(a.keys().collect::<Vec<_>>(), vec![1]);
            }
            other => panic!("expected aux, got {other:?}"),
        }

        let release = parse_hex("09 42 01 00 01 00 00 00 00 00 00 00 00").unwrap();
        match release {
            Report::Aux(a) => {
                assert!(!a.pressed);
                assert_eq!(a.mask, 0x0000_0001);
            }
            other => panic!("expected aux, got {other:?}"),
        }
    }

    #[test]
    fn aux_key_nine_uses_second_mask_byte() {
        match parse_hex("09 42 01 01 00 01 00 00 00 00 00 00 00").unwrap() {
            Report::Aux(a) => {
                assert_eq!(a.mask, 0x0000_0100);
                assert_eq!(a.keys().collect::<Vec<_>>(), vec![9]);
            }
            other => panic!("expected aux, got {other:?}"),
        }
    }

    #[test]
    fn dial_reports() {
        match parse_hex("09 42 03 01 02 00 00 00 00 00 00 02 07").unwrap() {
            Report::Dial(d) => {
                assert!(d.active);
                assert!(d.clockwise);
                assert!(!d.counter_clockwise);
            }
            other => panic!("expected dial, got {other:?}"),
        }

        match parse_hex("09 42 03 01 01 00 00 00 00 00 00 02 07").unwrap() {
            Report::Dial(d) => {
                assert!(d.active);
                assert!(!d.clockwise);
                assert!(d.counter_clockwise);
            }
            other => panic!("expected dial, got {other:?}"),
        }
    }

    #[test]
    fn acks_and_touch_are_ignored_by_input_pipeline() {
        assert_eq!(
            parse_hex("09 81 04 00 00 00 00 00 00 00 00 00 00"),
            Some(Report::Ack(AckReport {
                command: 1,
                argument: 4
            }))
        );
        assert!(matches!(
            parse_hex("09 43 01 00 00 00 00 00 00 00 00 00 00"),
            Some(Report::Touch(_))
        ));
    }

    #[test]
    fn rejects_short_or_wrong_reports() {
        assert_eq!(parse(&[0x09, 0x41]), None);
        assert_eq!(parse(&[0x08; REPORT_LEN]), None);
    }
}
