//! USB drive state: whether the Mac has `/mnt/us` exported (DESIGN §7.9,
//! USB drive mode). Read-only. Folio never writes to the USB gadget.

use std::fs;
use std::path::Path;

use crate::device_facts::USB_STATE_PATH;
use crate::{require, HalError, Usb};

/// The USB gadget state, as the kernel reports it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum UsbState {
    /// No cable, or the host has not enumerated the device.
    Disconnected,
    /// Cable in, but the host has not configured the gadget yet.
    Connected,
    /// The host configured the gadget: it can mount the drive.
    Configured,
    /// The state could not be read, or the text was not one of the above.
    /// Folio keeps the state it had before the read.
    #[default]
    Unknown,
}

impl UsbState {
    /// Parses the text of the sysfs state node. Whitespace and case are ignored.
    pub fn parse(text: &str) -> UsbState {
        match text.trim().to_ascii_uppercase().as_str() {
            "DISCONNECTED" => UsbState::Disconnected,
            "CONNECTED" => UsbState::Connected,
            "CONFIGURED" => UsbState::Configured,
            _ => UsbState::Unknown,
        }
    }

    /// True when the Mac has the drive. Only `Configured` counts: a cable that
    /// is in but not configured does not block writes.
    pub fn host_has_drive(self) -> bool {
        self == UsbState::Configured
    }
}

/// Reads and parses the state node at `path`. A missing or unreadable file is
/// `Unknown`, so it never blocks the device on its own.
pub fn read_state(path: &Path) -> UsbState {
    match fs::read_to_string(path) {
        Ok(text) => UsbState::parse(&text),
        Err(_) => UsbState::Unknown,
    }
}

/// The Kindle's USB state, from the sysfs node in `USB_STATE_PATH`.
#[derive(Debug, Default, Clone, Copy)]
pub struct KindleUsb;

impl Usb for KindleUsb {
    fn state(&mut self) -> Result<UsbState, HalError> {
        let path = require(USB_STATE_PATH, "USB_STATE_PATH")?;
        Ok(read_state(Path::new(path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_the_three_gadget_states() {
        assert_eq!(UsbState::parse("CONFIGURED\n"), UsbState::Configured);
        assert_eq!(UsbState::parse("CONNECTED"), UsbState::Connected);
        assert_eq!(UsbState::parse("DISCONNECTED\n"), UsbState::Disconnected);
    }

    #[test]
    fn parse_ignores_case_and_surrounding_space() {
        assert_eq!(UsbState::parse("  configured \n"), UsbState::Configured);
    }

    #[test]
    fn parse_treats_anything_else_as_unknown() {
        assert_eq!(UsbState::parse(""), UsbState::Unknown);
        assert_eq!(UsbState::parse("garbage"), UsbState::Unknown);
        assert_eq!(UsbState::parse("CONFIGURED CONNECTED"), UsbState::Unknown);
    }

    #[test]
    fn only_configured_means_the_host_has_the_drive() {
        assert!(UsbState::Configured.host_has_drive());
        assert!(!UsbState::Connected.host_has_drive());
        assert!(!UsbState::Disconnected.host_has_drive());
        assert!(!UsbState::Unknown.host_has_drive());
    }

    #[test]
    fn read_state_reads_a_sysfs_style_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state");
        std::fs::write(&path, "CONFIGURED\n").unwrap();
        assert_eq!(read_state(&path), UsbState::Configured);
        std::fs::write(&path, "DISCONNECTED\n").unwrap();
        assert_eq!(read_state(&path), UsbState::Disconnected);
        std::fs::write(&path, "???").unwrap();
        assert_eq!(read_state(&path), UsbState::Unknown);
    }

    #[test]
    fn read_state_of_a_missing_file_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_state(&dir.path().join("nope")), UsbState::Unknown);
    }

    #[test]
    fn kindle_usb_stays_unverified_until_the_path_is_filled_in() {
        let mut usb = KindleUsb;
        match usb.state() {
            Err(HalError::Unverified(name)) => assert_eq!(name, "USB_STATE_PATH"),
            other => panic!("expected Unverified, got {other:?}"),
        }
    }
}
