//! Kanata software keyboard remapper protocol adapter and firmware bundle.

#[cfg(feature = "kanata")]
mod codec;
#[cfg(feature = "kanata")]
mod config;
#[cfg(feature = "kanata")]
mod discovery;
#[cfg(feature = "kanata")]
mod driver;
#[cfg(feature = "kanata")]
mod geometry;

#[cfg(feature = "kanata")]
pub use discovery::KanataScanner;
#[cfg(feature = "kanata")]
pub use driver::KanataProtocol;

use crate::device_discovery::DeviceDriverScanner;
use crate::firmware::FirmwareBundle;
use crate::key_presenter::StandardKeyPresenter;
use crate::protocols::{ConnectionSpec, DeviceError, KeyboardProtocol};
use keypeek_core::keymap_editor::{EditorProfile, ReadOnlyEditorProfile};
use keypeek_core::KeyPresenter;
use std::sync::Arc;

#[cfg(feature = "kanata")]
pub(super) const MAX_LAYERS: usize = 32;

/// Stable identifier safe for INI keys and filenames, including IPv6 endpoints.
pub(crate) fn endpoint_id(address: std::net::SocketAddr) -> String {
    format!("kanata_{address}").replace([':', '[', ']'], "_")
}

pub struct KanataBundle;

impl FirmwareBundle for KanataBundle {
    fn create_presenter(&self) -> Arc<dyn KeyPresenter> {
        Arc::new(StandardKeyPresenter)
    }

    fn create_profile(&self) -> Arc<dyn EditorProfile> {
        Arc::new(ReadOnlyEditorProfile::new("Kanata", StandardKeyPresenter))
    }

    fn scanners(&self) -> Vec<Box<dyn DeviceDriverScanner>> {
        #[cfg(feature = "kanata")]
        {
            vec![Box::new(KanataScanner)]
        }
        #[cfg(not(feature = "kanata"))]
        {
            Vec::new()
        }
    }

    fn connect(&self, spec: &ConnectionSpec) -> Result<Box<dyn KeyboardProtocol>, DeviceError> {
        #[cfg(feature = "kanata")]
        {
            let ConnectionSpec::Kanata {
                config_path,
                address,
            } = spec
            else {
                return Err(DeviceError::Unsupported(
                    "Unsupported spec for Kanata bundle".into(),
                ));
            };
            let Some(addr) = address else {
                return Err(DeviceError::Transport(
                    "Kanata is running without a TCP server port. Start Kanata with `--port <PORT>` (for example `--port 5829`) and restart KeyPeek.".into(),
                ));
            };
            Ok(Box::new(KanataProtocol::connect(
                config_path.clone(),
                *addr,
            )?))
        }
        #[cfg(not(feature = "kanata"))]
        {
            let _ = spec;
            Err(DeviceError::Unsupported(
                "Kanata is only supported on desktop".to_string(),
            ))
        }
    }
}
