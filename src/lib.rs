//! Wayland-native userspace driver for VEIKK graphics tablets.
//!
//! The crate is split into testable, hardware-independent modules:
//!
//! - [`protocol`] decodes the 13-byte vendor reports.
//! - [`config`] loads and merges the TOML configuration.
//! - [`registry`] holds the built-in device table.
//! - [`keymap`] resolves key names and vendor default mappings.
//! - [`uinput`] creates the virtual tablet/pad devices.
//! - [`action`] is the pad key/dial state machine.
//! - [`device`] discovers hidraw nodes and runs the worker loop.

pub mod action;
pub mod config;
pub mod device;
pub mod display;
pub mod keymap;
pub mod protocol;
pub mod registry;
pub mod uinput;
