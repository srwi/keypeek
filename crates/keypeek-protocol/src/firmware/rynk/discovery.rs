//! Device discovery scanner for RMK keyboards that speak Rynk over USB HID.

use std::collections::HashSet;

use crate::device_discovery::{DeviceDriverScanner, DiscoveredDevice, DiscoveryContext};
use crate::protocols::ConnectionSpec;

/// Vendor usage page of RMK's Rynk interface.
pub const RYNK_USAGE_PAGE: u16 = 0xff14;

pub struct RynkScanner;

impl DeviceDriverScanner for RynkScanner {
    fn scan(&self, ctx: &mut DiscoveryContext) -> Vec<DiscoveredDevice> {
        let mut seen = HashSet::new();
        let devices: Vec<_> = ctx
            .hid_devices()
            .iter()
            .filter(|dev| {
                dev.usage_page == RYNK_USAGE_PAGE && seen.insert((dev.vendor_id, dev.product_id))
            })
            .map(|dev| DiscoveredDevice {
                base_name: dev
                    .product
                    .clone()
                    .unwrap_or_else(|| format!("{:04X}:{:04X}", dev.vendor_id, dev.product_id)),
                vid: dev.vendor_id,
                pid: dev.product_id,
                driver_id: "rynk",
                protocol_label: "RMK",
                requires_layout_file: false,
                spec: ConnectionSpec::Rynk {
                    vid: dev.vendor_id,
                    pid: dev.product_id,
                },
            })
            .collect();

        for dev in &devices {
            ctx.claim(dev.vid, dev.pid);
        }
        devices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_discovery::HidDeviceInfo;

    #[test]
    fn finds_only_the_rynk_interface_and_claims_it() {
        let interface = |usage_page| HidDeviceInfo {
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page,
            product: Some("Board".to_string()),
            serial_number: None,
        };
        let mut ctx = DiscoveryContext::new(vec![
            interface(0x0001),
            interface(RYNK_USAGE_PAGE),
            interface(RYNK_USAGE_PAGE),
        ]);

        let devices = RynkScanner.scan(&mut ctx);

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].display_name(), "Board (RMK, 1234:5678)");
        assert!(ctx.is_claimed(0x1234, 0x5678));
    }
}
