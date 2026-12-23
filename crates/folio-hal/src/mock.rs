//! In-memory stand-ins for the hardware traits. For app tests and for running
//! on a Mac. Always compiled (not `cfg(test)`), so other crates can use them.

use std::collections::VecDeque;
use std::net::Ipv4Addr;

use crate::suspend::RealSuspend;
use crate::usb::UsbState;
use crate::{Display, Gesture, HalError, Input, Power, RefreshMode, Usb, Wifi};

/// A display that keeps the last frame in memory.
#[derive(Debug, Clone)]
pub struct MockDisplay {
    width: u32,
    height: u32,
    frame: Vec<u8>,
    presents: u32,
    waits: u32,
    last_mode: Option<RefreshMode>,
}

impl MockDisplay {
    /// A white `width` x `height` display.
    pub fn new(width: u32, height: u32) -> Self {
        MockDisplay {
            width,
            height,
            frame: vec![255; width as usize * height as usize],
            presents: 0,
            waits: 0,
            last_mode: None,
        }
    }

    /// The last frame shown (`w * h` gray bytes).
    pub fn last_frame(&self) -> &[u8] {
        &self.frame
    }

    /// How many frames were presented successfully.
    pub fn present_count(&self) -> u32 {
        self.presents
    }

    /// The mode used for the last frame.
    pub fn last_mode(&self) -> Option<RefreshMode> {
        self.last_mode
    }

    /// How many times `wait_idle` was called.
    pub fn wait_idle_count(&self) -> u32 {
        self.waits
    }
}

impl Display for MockDisplay {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
        let expected = self.width as usize * self.height as usize;
        if gray.len() != expected {
            return Err(HalError::Format(format!(
                "frame has {} bytes, expected {expected}",
                gray.len()
            )));
        }
        self.frame.clear();
        self.frame.extend_from_slice(gray);
        self.presents += 1;
        self.last_mode = Some(mode);
        Ok(())
    }

    fn wait_idle(&mut self) -> Result<(), HalError> {
        self.waits += 1;
        Ok(())
    }
}

/// An input source fed from a queue. It never blocks: when the queue is empty
/// it returns `Ok(None)` at once, whatever the timeout.
#[derive(Debug, Default, Clone)]
pub struct MockInput {
    queue: VecDeque<Gesture>,
    /// What `touching` reports. Tests set it to simulate a finger down.
    pub touching: bool,
}

impl MockInput {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a gesture to be returned by `next_event`.
    pub fn push(&mut self, g: Gesture) {
        self.queue.push_back(g);
    }

    /// Gestures still queued.
    pub fn pending(&self) -> usize {
        self.queue.len()
    }
}

impl Input for MockInput {
    fn next_event(&mut self, _timeout_ms: Option<u32>) -> Result<Option<Gesture>, HalError> {
        Ok(self.queue.pop_front())
    }

    fn touching(&self) -> bool {
        self.touching
    }
}

/// Records power requests. Every call succeeds unless `fail` is set.
#[derive(Debug, Default, Clone)]
pub struct MockPower {
    /// How many times `suspend` was called. The runtime must keep this at 0.
    pub suspend_count: u32,
    /// The last value passed to `block_screensaver`.
    pub screensaver_blocked: bool,
    /// Every `block_screensaver` call, in order.
    pub screensaver_calls: Vec<bool>,
    /// How many times `wake_up` was called.
    pub wake_count: u32,
    /// When set, every call returns `Unverified`, like an unfilled device fact.
    pub fail: bool,
    /// How many times `screensaver_blocked` was called.
    pub readback_count: u32,
    /// When set, the read-back says "not blocked" even after a successful set,
    /// like a firmware that ignores the value.
    pub readback_lies: bool,
    /// Battery percent `battery_percent` returns. `None` is like an unverified
    /// device fact: the read fails with `Unverified`.
    pub battery: Option<u8>,
    /// How many times `battery_percent` was called.
    pub battery_reads: u32,
    /// What `charging` returns. `None` is like an unverified device fact: the
    /// read fails with `Unverified`.
    pub charging: Option<bool>,
}

impl MockPower {
    fn unverified(name: &'static str) -> Result<(), HalError> {
        Err(HalError::Unverified(name))
    }
}

impl Power for MockPower {
    fn suspend(&mut self) -> Result<(), HalError> {
        self.suspend_count += 1;
        if self.fail {
            return Self::unverified("POWERD_SUSPEND_EVENT");
        }
        Ok(())
    }

    fn block_screensaver(&mut self, on: bool) -> Result<(), HalError> {
        self.screensaver_calls.push(on);
        self.screensaver_blocked = on;
        if self.fail {
            return Self::unverified("POWERD_PREVENT_SCREENSAVER_VALUES");
        }
        Ok(())
    }

    fn screensaver_blocked(&mut self) -> Result<bool, HalError> {
        self.readback_count += 1;
        if self.fail {
            return Err(HalError::Unverified("POWERD_PREVENT_SCREENSAVER_VALUES"));
        }
        Ok(self.screensaver_blocked && !self.readback_lies)
    }

    fn battery_percent(&mut self) -> Result<u8, HalError> {
        self.battery_reads += 1;
        if self.fail {
            return Err(HalError::Unverified("POWERD_BATT_LEVEL_PROP"));
        }
        self.battery
            .ok_or(HalError::Unverified("POWERD_BATT_LEVEL_PROP"))
    }

    fn wake_up(&mut self) -> Result<(), HalError> {
        self.wake_count += 1;
        if self.fail {
            return Self::unverified("POWERD_WAKE_PROP");
        }
        Ok(())
    }

    fn charging(&mut self) -> Result<bool, HalError> {
        if self.fail {
            return Err(HalError::Unverified("POWERD_IS_CHARGING_PROP"));
        }
        self.charging
            .ok_or(HalError::Unverified("POWERD_IS_CHARGING_PROP"))
    }
}

/// The guarded real-suspend control, stood in for app tests. Every read
/// succeeds unless `read_fail` is set (then `Unverified`, like an
/// unfilled device fact). `wake_with_power` scripts the resume:
/// `suspend_mem` succeeding means the device resumed, and with it set
/// external power is then present, as after a charger wake; without it
/// the resume is unexpected. `events` records each call in order, so a
/// test can check the guard and write sequence.
#[derive(Debug, Default, Clone)]
pub struct MockSuspend {
    /// `mem` is listed in `/sys/power/state`.
    pub mem_available: bool,
    /// The PMIC wakeup gate reads `enabled`.
    pub pmic_enabled: bool,
    /// External (charger) power is present.
    pub external_power_present: bool,
    /// When set, every read fails with `Unverified`.
    pub read_fail: bool,
    /// When set, only `external_power` fails.
    pub external_read_fail: bool,
    /// When set, only `pmic_wakeup_enabled` fails.
    pub pmic_read_fail: bool,
    /// When set, only `mem_available` fails.
    pub mem_read_fail: bool,
    /// When set, `suspend_mem` fails (the write returns an error).
    pub write_fail: bool,
    /// A failed write also leaves external power present (the charger
    /// arrived during the attempt and the write raced it).
    pub power_on_write_fail: bool,
    /// A successful suspend resumes with external power present.
    pub wake_with_power: bool,
    /// External power reads as present from this 1-based
    /// `external_power` call on, without `wake_with_power`: the charger
    /// settling after a wake interrupt (`bd7181x_ac/online` lagging the
    /// PMIC interrupt by a second in the device log).
    pub power_from_read: Option<u32>,
    /// How many times `external_power` was called.
    pub external_reads: u32,
    /// The PMIC interrupt total `pmic_interrupt_count` returns.
    pub pmic_irq: u64,
    /// When set, the interrupt count rises by one from the second read
    /// on: a charger interrupt landing mid-attempt.
    pub irq_flip_after_first_read: bool,
    /// When set, `pmic_interrupt_count` fails from the second read on.
    pub irq_fail_after_first_read: bool,
    /// When set, every `pmic_interrupt_count` fails.
    pub irq_read_fail: bool,
    /// How many times `pmic_interrupt_count` was called.
    pub irq_reads: u32,
    /// How many times the `mem` write was attempted.
    pub suspend_count: u32,
    /// Every call, in order: `external_power`, `pmic_wakeup_enabled`,
    /// `mem_available`, `suspend_mem`.
    pub events: Vec<String>,
}

impl MockSuspend {
    /// All guards pass and no charger is connected: a suspend would
    /// resume unexpectedly (no power) unless `wake_with_power` is set.
    pub fn guards_pass() -> Self {
        MockSuspend {
            mem_available: true,
            pmic_enabled: true,
            external_power_present: false,
            read_fail: false,
            external_read_fail: false,
            pmic_read_fail: false,
            mem_read_fail: false,
            write_fail: false,
            power_on_write_fail: false,
            wake_with_power: false,
            power_from_read: None,
            external_reads: 0,
            pmic_irq: 100,
            irq_flip_after_first_read: false,
            irq_fail_after_first_read: false,
            irq_read_fail: false,
            irq_reads: 0,
            suspend_count: 0,
            events: Vec::new(),
        }
    }

    fn read<T>(&mut self, event: &str, fail: bool, value: T) -> Result<T, HalError> {
        self.events.push(event.to_string());
        if self.read_fail || fail {
            return Err(HalError::Unverified("mock suspend read"));
        }
        Ok(value)
    }
}

impl RealSuspend for MockSuspend {
    fn mem_available(&mut self) -> Result<bool, HalError> {
        let v = self.mem_available;
        let f = self.mem_read_fail;
        self.read("mem_available", f, v)
    }

    fn pmic_wakeup_enabled(&mut self) -> Result<bool, HalError> {
        let v = self.pmic_enabled;
        let f = self.pmic_read_fail;
        self.read("pmic_wakeup_enabled", f, v)
    }

    fn external_power(&mut self) -> Result<bool, HalError> {
        self.external_reads += 1;
        let settled = self
            .power_from_read
            .is_some_and(|n| self.external_reads >= n);
        let v = self.external_power_present || settled;
        let f = self.external_read_fail;
        self.read("external_power", f, v)
    }

    fn pmic_interrupt_count(&mut self) -> Result<u64, HalError> {
        self.events.push("pmic_interrupt_count".to_string());
        self.irq_reads += 1;
        if self.read_fail
            || self.irq_read_fail
            || (self.irq_fail_after_first_read && self.irq_reads > 1)
        {
            return Err(HalError::Unverified("mock pmic interrupt count"));
        }
        let bumped = if self.irq_flip_after_first_read && self.irq_reads > 1 {
            self.pmic_irq + 1
        } else {
            self.pmic_irq
        };
        Ok(bumped)
    }

    fn suspend_mem(&mut self) -> Result<(), HalError> {
        self.events.push("suspend_mem".to_string());
        self.suspend_count += 1;
        if self.write_fail {
            if self.power_on_write_fail {
                self.external_power_present = true;
            }
            return Err(HalError::Io(std::io::Error::other(
                "mock suspend write failed",
            )));
        }
        if self.wake_with_power {
            self.external_power_present = true;
        }
        Ok(())
    }
}

/// A USB state that tests set by hand. `fail` makes `state` return the same
/// `Unverified` error as an unfilled device fact.
#[derive(Debug, Default, Clone)]
pub struct MockUsb {
    /// The state `state` returns. Tests set it to plug and unplug the Mac.
    pub state: UsbState,
    /// When set, `state` returns `Unverified` instead.
    pub fail: bool,
}

impl Usb for MockUsb {
    fn state(&mut self) -> Result<UsbState, HalError> {
        if self.fail {
            return Err(HalError::Unverified("USB_STATE_PATH"));
        }
        Ok(self.state)
    }
}

/// Records Wi-Fi requests. `address` is what `ipv4` returns.
#[derive(Debug, Default, Clone)]
pub struct MockWifi {
    pub enabled: bool,
    pub address: Option<Ipv4Addr>,
    /// How many times Wi-Fi was asked on / off.
    pub on_calls: u32,
    pub off_calls: u32,
    /// When set, asking for on fails (turning off still works).
    pub fail_on: bool,
}

impl Wifi for MockWifi {
    fn set_enabled(&mut self, on: bool) -> Result<(), HalError> {
        if on {
            self.on_calls += 1;
            if self.fail_on {
                return Err(HalError::Io(std::io::Error::other("mock wifi on failed")));
            }
        } else {
            self.off_calls += 1;
        }
        self.enabled = on;
        Ok(())
    }

    fn ipv4(&self, _iface: &str) -> Option<Ipv4Addr> {
        self.address
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_records_last_frame_and_count() {
        let mut d = MockDisplay::new(4, 2);
        assert_eq!(d.size(), (4, 2));
        assert_eq!(d.last_frame(), &[255u8; 8]);
        d.present(&[0, 1, 2, 3, 4, 5, 6, 7], RefreshMode::Gc16Full)
            .unwrap();
        assert_eq!(d.last_frame(), &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(d.present_count(), 1);
        assert_eq!(d.last_mode(), Some(RefreshMode::Gc16Full));
        assert_eq!(d.wait_idle_count(), 0);
        d.wait_idle().unwrap();
        assert_eq!(d.wait_idle_count(), 1);
    }

    #[test]
    fn display_rejects_wrong_size_and_keeps_old_frame() {
        let mut d = MockDisplay::new(2, 2);
        assert!(matches!(
            d.present(&[0; 3], RefreshMode::Gc16Full),
            Err(HalError::Format(_))
        ));
        assert_eq!(d.present_count(), 0);
        assert_eq!(d.last_frame(), &[255u8; 4]);
    }

    #[test]
    fn input_returns_queued_gestures_in_order() {
        let mut i = MockInput::new();
        i.push(Gesture::Tap { x: 1, y: 2 });
        i.push(Gesture::LongPress { x: 3, y: 4 });
        assert_eq!(i.pending(), 2);
        assert_eq!(
            i.next_event(None).unwrap(),
            Some(Gesture::Tap { x: 1, y: 2 })
        );
        assert_eq!(
            i.next_event(Some(10)).unwrap(),
            Some(Gesture::LongPress { x: 3, y: 4 })
        );
        assert_eq!(i.next_event(Some(10)).unwrap(), None);
    }

    #[test]
    fn power_mock_reports_the_battery_it_is_given() {
        let mut p = MockPower::default();
        assert!(matches!(
            p.battery_percent(),
            Err(HalError::Unverified("POWERD_BATT_LEVEL_PROP"))
        ));
        p.battery = Some(42);
        assert_eq!(p.battery_percent().unwrap(), 42);
        assert_eq!(p.battery_reads, 2);
        p.fail = true;
        assert!(matches!(p.battery_percent(), Err(HalError::Unverified(_))));
    }

    #[test]
    fn power_mock_reports_charging_when_it_is_set() {
        let mut p = MockPower::default();
        assert!(matches!(
            p.charging(),
            Err(HalError::Unverified("POWERD_IS_CHARGING_PROP"))
        ));
        p.charging = Some(true);
        assert!(p.charging().unwrap());
        p.charging = Some(false);
        assert!(!p.charging().unwrap());
        p.fail = true;
        assert!(matches!(p.charging(), Err(HalError::Unverified(_))));
    }

    #[test]
    fn usb_mock_reports_the_state_it_is_given() {
        let mut u = MockUsb::default();
        assert_eq!(u.state().unwrap(), UsbState::Unknown);
        u.state = UsbState::Configured;
        assert_eq!(u.state().unwrap(), UsbState::Configured);
        u.fail = true;
        assert!(matches!(u.state(), Err(HalError::Unverified(_))));
    }

    #[test]
    fn suspend_mock_scripts_guards_and_the_resume_power_state() {
        let mut s = MockSuspend::guards_pass();
        assert!(s.mem_available().unwrap());
        assert!(s.pmic_wakeup_enabled().unwrap());
        assert!(!s.external_power().unwrap());
        s.suspend_mem().unwrap();
        assert_eq!(s.suspend_count, 1);
        assert!(!s.external_power().unwrap(), "unexpected resume: no power");
        // A charger wake flips external power on as the write resumes.
        s.wake_with_power = true;
        s.suspend_mem().unwrap();
        assert!(s.external_power().unwrap());
        assert_eq!(
            s.events,
            vec![
                "mem_available",
                "pmic_wakeup_enabled",
                "external_power",
                "suspend_mem",
                "external_power",
                "suspend_mem",
                "external_power",
            ]
        );
        s.read_fail = true;
        assert!(matches!(s.external_power(), Err(HalError::Unverified(_))));
        s.read_fail = false;
        s.write_fail = true;
        assert!(matches!(s.suspend_mem(), Err(HalError::Io(_))));
        assert_eq!(s.suspend_count, 3, "failed writes still count as attempts");
    }

    #[test]
    fn power_and_wifi_record_calls() {
        let mut p = MockPower::default();
        p.suspend().unwrap();
        p.block_screensaver(true).unwrap();
        assert_eq!(p.suspend_count, 1);
        assert!(p.screensaver_blocked);

        let mut w = MockWifi {
            address: Some(Ipv4Addr::new(192, 168, 1, 20)),
            ..MockWifi::default()
        };
        w.set_enabled(true).unwrap();
        assert!(w.enabled);
        assert_eq!(w.ipv4("wlan0"), Some(Ipv4Addr::new(192, 168, 1, 20)));
    }
}
