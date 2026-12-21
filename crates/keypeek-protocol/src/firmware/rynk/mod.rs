//! RMK keyboards, over RMK's native Rynk protocol. Read-only.

#[cfg(any(feature = "hidapi", test))]
mod action;
#[cfg(any(feature = "hidapi", test))]
mod client;
pub mod discovery;
#[cfg(any(feature = "hidapi", test))]
mod driver;
pub mod profile;
#[cfg(any(feature = "hidapi", test))]
mod wire;

use crate::device_discovery::DeviceDriverScanner;
use crate::firmware::FirmwareBundle;
use crate::key_presenter::StandardKeyPresenter;
use crate::protocols::{ConnectionSpec, DeviceError, KeyboardProtocol};
use keypeek_core::keymap_editor::EditorProfile;
use keypeek_core::KeyPresenter;
use std::sync::Arc;

pub struct RynkBundle;

impl FirmwareBundle for RynkBundle {
    fn create_presenter(&self) -> Arc<dyn KeyPresenter> {
        Arc::new(StandardKeyPresenter)
    }

    fn create_profile(&self) -> Arc<dyn EditorProfile> {
        Arc::new(profile::RynkEditorProfile)
    }

    fn scanners(&self) -> Vec<Box<dyn DeviceDriverScanner>> {
        #[cfg(feature = "hidapi")]
        {
            vec![Box::new(discovery::RynkScanner)]
        }
        #[cfg(not(feature = "hidapi"))]
        {
            vec![]
        }
    }

    fn connect(&self, spec: &ConnectionSpec) -> Result<Box<dyn KeyboardProtocol>, DeviceError> {
        #[cfg(feature = "desktop")]
        match spec {
            ConnectionSpec::Rynk { vid, pid } => {
                let transport = crate::platform::hid::open_hid_transport(
                    *vid,
                    *pid,
                    discovery::RYNK_USAGE_PAGE,
                )?;
                let protocol = driver::RynkProtocol::connect(*vid, *pid, transport)?;
                Ok(Box::new(protocol))
            }
            _ => Err(DeviceError::Unsupported(
                "Unsupported spec for Rynk bundle".to_string(),
            )),
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = spec;
            Err(DeviceError::Unsupported(
                "Rynk is not supported in this build".to_string(),
            ))
        }
    }
}
