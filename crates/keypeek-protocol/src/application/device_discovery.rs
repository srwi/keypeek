//! Keyboard device discovery.
//!
//! Scans for devices using registered [`DeviceDriverScanner`] implementations,
//! sharing transport snapshots (for example USB HID devices) across scanners.

use crate::protocols::{ConnectionSpec, DeviceError};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub base_name: String,
    /// Hardware USB `(vid, pid)` when backed by a physical USB/BLE device, or `None` for software/network targets.
    pub usb_id: Option<(u16, u16)>,
    pub driver_id: &'static str,
    pub protocol_label: &'static str,
    pub requires_layout_file: bool,
    pub spec: ConnectionSpec,
}

impl DiscoveredDevice {
    pub fn display_name(&self) -> String {
        match self.usb_id {
            Some((vid, pid)) => format!(
                "{} ({}, {:04X}:{:04X})",
                self.base_name, self.protocol_label, vid, pid
            ),
            None => format!("{} ({})", self.base_name, self.protocol_label),
        }
    }

    fn kanata_address(&self) -> Option<std::net::SocketAddr> {
        match self.spec {
            ConnectionSpec::Kanata { address, .. } => address,
            _ => None,
        }
    }

    pub(super) fn same_device(&self, other: &Self) -> bool {
        self.driver_id == other.driver_id
            && self.usb_id == other.usb_id
            && self.kanata_address() == other.kanata_address()
    }

    /// Stable INI-safe identifier for persisting per-device preferences.
    pub fn persistence_id(&self) -> String {
        if let Some(address) = self.kanata_address() {
            return crate::firmware::kanata::endpoint_id(address);
        }
        match self.usb_id {
            Some((vid, pid)) => format!("{}_{vid:04X}_{pid:04X}", self.driver_id),
            None => self.driver_id.to_string(),
        }
    }

    /// User-friendly message explaining that the keyboard is locked and how to unlock it.
    pub fn lock_message(&self) -> String {
        format!(
            "Device '{}' is locked. {}",
            self.base_name,
            DeviceError::LOCKED_GUIDANCE
        )
    }

    /// Creates a generic fallback device descriptor when device details are unknown.
    pub fn anonymous() -> Self {
        Self {
            base_name: "Keyboard".to_string(),
            usb_id: None,
            driver_id: "unknown",
            protocol_label: "unknown",
            requires_layout_file: false,
            spec: ConnectionSpec::Vial { vid: 0, pid: 0 },
        }
    }
}

/// Generic, protocol-agnostic snapshot of an attached USB HID interface.
#[derive(Clone, Debug)]
pub struct HidDeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub product: Option<String>,
    pub serial_number: Option<String>,
}

/// Context shared across device driver scanners during discovery.
#[derive(Default)]
pub struct DiscoveryContext {
    hid_devices: Vec<HidDeviceInfo>,
    claimed_vid_pids: HashSet<(u16, u16)>,
}

impl DiscoveryContext {
    pub fn new(hid_devices: Vec<HidDeviceInfo>) -> Self {
        Self {
            hid_devices,
            claimed_vid_pids: HashSet::new(),
        }
    }

    pub fn hid_devices(&self) -> &[HidDeviceInfo] {
        &self.hid_devices
    }

    pub fn is_claimed(&self, vid: u16, pid: u16) -> bool {
        self.claimed_vid_pids.contains(&(vid, pid))
    }

    pub fn claim(&mut self, vid: u16, pid: u16) {
        self.claimed_vid_pids.insert((vid, pid));
    }

    /// Finds the product name of an HID device matching the given VID/PID, if present.
    pub fn find_product(&self, vid: u16, pid: u16) -> Option<String> {
        self.hid_devices
            .iter()
            .find(|d| d.vendor_id == vid && d.product_id == pid)
            .and_then(|d| d.product.clone())
    }
}

/// Port for firmware adapters to discover compatible hardware.
pub trait DeviceDriverScanner: Send + Sync {
    fn scan(&self, ctx: &mut DiscoveryContext) -> Vec<DiscoveredDevice>;
}

/// Returns the standard list of registered device scanners from all firmware bundles.
pub fn default_scanners() -> Vec<Box<dyn DeviceDriverScanner>> {
    crate::firmware::default_scanners()
}

/// Runs discovery over the specified scanners and context.
pub fn discover_devices_with(
    ctx: &mut DiscoveryContext,
    scanners: &[Box<dyn DeviceDriverScanner>],
) -> Vec<DiscoveredDevice> {
    let mut devices = Vec::new();
    for scanner in scanners {
        devices.extend(scanner.scan(ctx));
    }

    // Sort physical hardware devices ahead of virtual/software targets, then alphabetically.
    devices.sort_by_cached_key(|d| (d.usb_id.is_none(), d.display_name()));
    devices.dedup_by(|a, b| a.usb_id == b.usb_id && a.driver_id == b.driver_id && a.spec == b.spec);

    devices
}

/// Discovers all available keyboards using provided HID interfaces and default protocol scanners.
pub fn discover_devices(hid_devices: Vec<HidDeviceInfo>) -> Vec<DiscoveredDevice> {
    let mut ctx = DiscoveryContext::new(hid_devices);
    let scanners = default_scanners();
    discover_devices_with(&mut ctx, &scanners)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_spec() -> ConnectionSpec {
        crate::test_utils::test_spec()
    }

    #[test]
    fn display_name_uses_protocol_label() {
        let board = DiscoveredDevice {
            base_name: "Board".to_string(),
            usb_id: Some((0x1234, 0xABCD)),
            driver_id: "zmk",
            protocol_label: "ZMK BLE",
            requires_layout_file: false,
            spec: dummy_spec(),
        };
        assert_eq!(board.display_name(), "Board (ZMK BLE, 1234:ABCD)");
        assert_eq!(board.persistence_id(), "zmk_1234_ABCD");
    }

    #[test]
    fn display_name_for_various_protocols() {
        let vial_board = DiscoveredDevice {
            base_name: "Board".to_string(),
            usb_id: Some((0, 0)),
            driver_id: "vial",
            protocol_label: "Vial",
            requires_layout_file: false,
            spec: dummy_spec(),
        };
        let qmk_board = DiscoveredDevice {
            base_name: "Board".to_string(),
            usb_id: Some((0x0A0B, 0x0C0D)),
            driver_id: "via",
            protocol_label: "QMK",
            requires_layout_file: true,
            spec: dummy_spec(),
        };
        assert_eq!(vial_board.display_name(), "Board (Vial, 0000:0000)");
        assert_eq!(qmk_board.display_name(), "Board (QMK, 0A0B:0C0D)");

        let software_target = DiscoveredDevice {
            base_name: "Daemon".to_string(),
            usb_id: None,
            driver_id: "tcp_daemon",
            protocol_label: "TCP",
            requires_layout_file: false,
            spec: dummy_spec(),
        };
        assert_eq!(software_target.display_name(), "Daemon (TCP)");
        assert_eq!(software_target.persistence_id(), "tcp_daemon");
    }

    #[test]
    fn zmk_transport_label_variants() {
        let serial = DiscoveredDevice {
            base_name: "Board".to_string(),
            usb_id: Some((1, 2)),
            driver_id: "zmk",
            protocol_label: "ZMK Serial",
            requires_layout_file: false,
            spec: dummy_spec(),
        };
        let ble = DiscoveredDevice {
            base_name: "Board".to_string(),
            usb_id: Some((1, 2)),
            driver_id: "zmk",
            protocol_label: "ZMK BLE",
            requires_layout_file: false,
            spec: dummy_spec(),
        };
        assert!(serial.display_name().contains("ZMK Serial"));
        assert!(ble.display_name().contains("ZMK BLE"));
    }

    struct TestScanner {
        devices: Vec<DiscoveredDevice>,
    }

    impl DeviceDriverScanner for TestScanner {
        fn scan(&self, ctx: &mut DiscoveryContext) -> Vec<DiscoveredDevice> {
            let mut result = Vec::new();
            for d in &self.devices {
                if let Some((vid, pid)) = d.usb_id {
                    if !ctx.is_claimed(vid, pid) {
                        ctx.claim(vid, pid);
                        result.push(d.clone());
                    }
                } else {
                    result.push(d.clone());
                }
            }
            result
        }
    }

    #[test]
    fn discover_devices_with_deduplicates_and_sorts() {
        let mut ctx = DiscoveryContext::default();
        let scanner1: Box<dyn DeviceDriverScanner> = Box::new(TestScanner {
            devices: vec![
                DiscoveredDevice {
                    base_name: "A Software Target".to_string(),
                    usb_id: None,
                    driver_id: "soft",
                    protocol_label: "TCP",
                    requires_layout_file: false,
                    spec: dummy_spec(),
                },
                DiscoveredDevice {
                    base_name: "B Keyboard".to_string(),
                    usb_id: Some((0x0002, 0x0002)),
                    driver_id: "via",
                    protocol_label: "QMK",
                    requires_layout_file: true,
                    spec: dummy_spec(),
                },
                DiscoveredDevice {
                    base_name: "A Keyboard".to_string(),
                    usb_id: Some((0x0001, 0x0001)),
                    driver_id: "via",
                    protocol_label: "QMK",
                    requires_layout_file: true,
                    spec: dummy_spec(),
                },
            ],
        });

        let scanner2: Box<dyn DeviceDriverScanner> = Box::new(TestScanner {
            devices: vec![
                // Already claimed VID/PID 0x0001:0x0001 by scanner1, should be skipped
                DiscoveredDevice {
                    base_name: "A Keyboard Duplicate".to_string(),
                    usb_id: Some((0x0001, 0x0001)),
                    driver_id: "vial",
                    protocol_label: "Vial",
                    requires_layout_file: false,
                    spec: dummy_spec(),
                },
                DiscoveredDevice {
                    base_name: "C Keyboard".to_string(),
                    usb_id: Some((0x0003, 0x0003)),
                    driver_id: "zmk",
                    protocol_label: "ZMK",
                    requires_layout_file: false,
                    spec: dummy_spec(),
                },
            ],
        });

        let scanners = vec![scanner1, scanner2];
        let discovered = discover_devices_with(&mut ctx, &scanners);

        assert_eq!(discovered.len(), 4);
        assert_eq!(discovered[0].base_name, "A Keyboard");
        assert_eq!(discovered[1].base_name, "B Keyboard");
        assert_eq!(discovered[2].base_name, "C Keyboard");
        // Software target sorts after physical USB keyboards despite starting with 'A'
        assert_eq!(discovered[3].base_name, "A Software Target");
    }
}
