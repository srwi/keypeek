use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

pub mod transport;
pub use transport::RawHidTransport;

#[cfg(test)]
pub use transport::MockHidTransport;

/// Unified domain error for keyboard communication, configuration, and driver operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// Device is locked (e.g. an unlock key combination is required).
    DeviceLocked,
    /// A layout definition file is required because the device was not found in the VIA catalog.
    LayoutFileRequired,
    /// Physical or transport connection error (e.g. serial port, BLE, HID I/O).
    Transport(String),
    /// Protocol communication error or unexpected payload.
    Protocol(String),
    /// Feature, operation, or binding not supported by this keyboard or protocol.
    Unsupported(String),
}

impl DeviceError {
    /// Guidance shown when a device is locked and needs to be unlocked before connecting.
    pub const LOCKED_GUIDANCE: &'static str =
        "Unlock it on the keyboard (e.g. via &studio_unlock for ZMK) and try again, or set CONFIG_ZMK_STUDIO_LOCKING=n in your .conf file if your keymap doesn't have an unlock key.";
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceLocked => write!(f, "Device is locked. {}", Self::LOCKED_GUIDANCE),
            Self::LayoutFileRequired => write!(f, "Layout definition file is required"),
            Self::Transport(msg) => write!(f, "Transport error: {msg}"),
            Self::Protocol(msg) => write!(f, "Protocol error: {msg}"),
            Self::Unsupported(msg) => write!(f, "Unsupported: {msg}"),
        }
    }
}

impl Error for DeviceError {}

impl From<Box<dyn Error>> for DeviceError {
    fn from(err: Box<dyn Error>) -> Self {
        if let Some(device_err) = err.downcast_ref::<DeviceError>() {
            return device_err.clone();
        }
        Self::Protocol(err.to_string())
    }
}

impl From<String> for DeviceError {
    fn from(msg: String) -> Self {
        Self::Protocol(msg)
    }
}

impl From<&str> for DeviceError {
    fn from(msg: &str) -> Self {
        Self::Protocol(msg.to_string())
    }
}

/// Strongly-typed events emitted by a keyboard driver or protocol adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// Layer bitmasks changed.
    LayersChanged {
        active_layers: u32,
        default_layers: u32,
    },
    /// A physical key at (row, col) was pressed or released.
    KeyPressed {
        row: usize,
        col: usize,
        pressed: bool,
    },
    /// The physical connection was dropped.
    Disconnected(String),
}

/// A layer packet's size field is `sizeof(layer_state_t)` and at most 4 bytes.
const MAX_LAYER_STATE_BYTES: usize = 4;
/// Leading byte of a layer-state packet, followed by a size and two bitmasks.
const LAYER_STATE_PACKET: u8 = 0xff;
/// Leading byte of a key event packet, followed by `row`, `col`, `pressed`.
const KEY_EVENT_PACKET: u8 = 0xF1;

/// Decodes raw HID packets emitted by KeyPeek companion firmware modules
/// (QMK/Vial `srwi/keypeek_layer_notify` and ZMK raw-HID adapter).
pub fn decode_raw_hid_packet(response: &[u8]) -> Option<DeviceEvent> {
    let response = if response.first() == Some(&0) && response.len() > 1 {
        &response[1..]
    } else {
        response
    };
    match response.first().copied() {
        Some(LAYER_STATE_PACKET) if response.len() >= 2 => {
            let size = response[1] as usize;
            if size != 0 && size <= MAX_LAYER_STATE_BYTES && 2 + 2 * size <= response.len() {
                let mut default_bytes = [0u8; 4];
                default_bytes[..size].copy_from_slice(&response[2..2 + size]);
                let default_layers = u32::from_le_bytes(default_bytes);

                let mut layer_bytes = [0u8; 4];
                layer_bytes[..size].copy_from_slice(&response[2 + size..2 + 2 * size]);
                let active_layers = u32::from_le_bytes(layer_bytes);

                Some(DeviceEvent::LayersChanged {
                    active_layers,
                    default_layers,
                })
            } else {
                None
            }
        }
        Some(KEY_EVENT_PACKET) if response.len() >= 4 => {
            let row = response[1] as usize;
            let col = response[2] as usize;
            let pressed = response[3] != 0;
            Some(DeviceEvent::KeyPressed { row, col, pressed })
        }
        _ => None,
    }
}

/// Cancellation token used to stop asynchronous transport reader loops.
#[derive(Clone, Default, Debug)]
pub struct StopSignal(Arc<AtomicBool>);

impl StopSignal {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl From<Arc<AtomicBool>> for StopSignal {
    fn from(inner: Arc<AtomicBool>) -> Self {
        Self(inner)
    }
}

/// An active subscription to keyboard events with RAII cancellation.
///
/// When dropped, `EventSubscription` signals the associated [`StopSignal`]
/// to immediately terminate background hardware reader loops, avoiding
/// thread leaks on inactive or silent devices.
pub struct EventSubscription {
    rx: mpsc::Receiver<DeviceEvent>,
    stop_signal: StopSignal,
}

impl EventSubscription {
    pub fn new(rx: mpsc::Receiver<DeviceEvent>, stop_signal: StopSignal) -> Self {
        Self { rx, stop_signal }
    }

    pub fn stop_signal(&self) -> &StopSignal {
        &self.stop_signal
    }
}

impl std::ops::Deref for EventSubscription {
    type Target = mpsc::Receiver<DeviceEvent>;

    fn deref(&self) -> &Self::Target {
        &self.rx
    }
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        self.stop_signal.stop();
    }
}

/// Pumps raw HID responses through `decode_raw_hid_packet` and sends resulting `DeviceEvent`s.
/// Retries on transient errors and emits `DeviceEvent::Disconnected` after consecutive failures.
/// Stops cleanly when `stop_signal` is stopped.
pub fn pump_hid_reader<F>(
    mut read: F,
    event_tx: mpsc::Sender<DeviceEvent>,
    disconnect_msg: &str,
    stop_signal: StopSignal,
) where
    F: FnMut() -> Result<Option<Vec<u8>>, String>,
{
    const MAX_CONSECUTIVE_ERRORS: u32 = 5;
    let mut consecutive_errors: u32 = 0;

    loop {
        if stop_signal.is_stopped() {
            break;
        }

        match read() {
            Ok(Some(bytes)) => {
                consecutive_errors = 0;
                if stop_signal.is_stopped() {
                    break;
                }
                if let Some(event) = decode_raw_hid_packet(&bytes) {
                    if event_tx.send(event).is_err() {
                        break;
                    }
                }
            }
            Ok(None) => {
                // Timeout / no data. Back off briefly if read was non-blocking.
                #[cfg(not(target_arch = "wasm32"))]
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => {
                if stop_signal.is_stopped() {
                    break;
                }
                consecutive_errors += 1;
                if consecutive_errors >= MAX_CONSECUTIVE_ERRORS {
                    let _ = event_tx.send(DeviceEvent::Disconnected(disconnect_msg.to_string()));
                    break;
                }
                #[cfg(not(target_arch = "wasm32"))]
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
}

use keypeek_core::{KeySpec, KeyboardDefinition, KeymapSnapshot, LayerInfo};

pub type ActionFilter = Arc<dyn Fn(&KeySpec) -> bool + Send + Sync>;

/// How a protocol persists keymap writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteSupport {
    /// The protocol cannot write keymaps.
    None,
    /// Every write persists at once (QMK/Vial).
    Immediate,
    /// Writes are staged in RAM until `save_keymap` persists them (ZMK).
    Staged,
}

/// Communicates with a keyboard device.
pub trait KeyboardProtocol: Send {
    fn get_layout_definition(&self) -> &KeyboardDefinition;

    fn read_keymap(&self) -> Result<KeymapSnapshot, DeviceError>;

    /// Subscribes to layer-state and key-press events from the device.
    fn subscribe_events(&mut self) -> Result<EventSubscription, DeviceError>;

    /// Signals the protocol to stop background reading and release hardware handles.
    fn disconnect(&mut self) {}

    fn write_support(&self) -> WriteSupport {
        WriteSupport::None
    }

    /// Writes one key binding.
    fn set_key(
        &mut self,
        _layer: &LayerInfo,
        _layer_index: usize,
        _row: usize,
        _col: usize,
        _spec: &KeySpec,
    ) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("write not supported".to_string()))
    }

    /// Persists pending writes to flash storage.
    fn save_keymap(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }

    /// Acquires an exclusive write lock before key writes.
    fn acquire_edit_lock(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }

    /// Releases any active write lock on the device.
    fn release_edit_lock(&mut self) {}

    fn reopener(&self) -> Option<Arc<dyn Reopener>> {
        None
    }

    fn action_filter(&self) -> Option<ActionFilter> {
        None
    }

    /// Returns whether the layout can be switched while connected.
    fn supports_live_layout_switching(&self) -> bool {
        false
    }
}

pub trait Reopener: Send + Sync {
    fn reopen(&self) -> Result<Box<dyn KeyboardProtocol>, DeviceError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZmkTransportConfig {
    Serial(String),
    Ble(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionSpec {
    Via {
        vid: u16,
        pid: u16,
        json_path: String,
    },
    Vial {
        vid: u16,
        pid: u16,
    },
    Zmk {
        vid: u16,
        pid: u16,
        transport: ZmkTransportConfig,
    },
    Kanata {
        config_path: Option<std::path::PathBuf>,
        address: Option<std::net::SocketAddr>,
    },
}

impl ConnectionSpec {
    /// Sets the external layout/configuration file path on specs that accept one.
    pub fn set_layout_file(&mut self, path: &str) {
        match self {
            Self::Via { json_path, .. } => *json_path = path.to_string(),
            Self::Kanata { config_path, .. } => *config_path = Some(path.into()),
            Self::Vial { .. } | Self::Zmk { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_layer_state_packet() {
        // Valid 0xff layer packet: [0xff, size=4, default_state (le), layer_state (le)]
        let mut packet = vec![0xff, 4];
        packet.extend_from_slice(&1u32.to_le_bytes()); // default layer = 1
        packet.extend_from_slice(&4u32.to_le_bytes()); // active layer = 4

        let event = decode_raw_hid_packet(&packet);
        assert_eq!(
            event,
            Some(DeviceEvent::LayersChanged {
                active_layers: 4,
                default_layers: 1,
            })
        );
    }

    #[test]
    fn test_decode_layer_state_invalid_size() {
        // Size 0 is invalid
        let packet = vec![0xff, 0, 1, 0, 0, 0, 4, 0, 0, 0];
        assert_eq!(decode_raw_hid_packet(&packet), None);

        // Size > 4 is invalid
        let packet = vec![0xff, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(decode_raw_hid_packet(&packet), None);

        // Truncated buffer
        let packet = vec![0xff, 4, 1, 0];
        assert_eq!(decode_raw_hid_packet(&packet), None);
    }

    #[test]
    fn test_decode_key_event_packet() {
        // Key press: [0xF1, row, col, pressed]
        let packet = vec![0xF1, 2, 5, 1];
        assert_eq!(
            decode_raw_hid_packet(&packet),
            Some(DeviceEvent::KeyPressed {
                row: 2,
                col: 5,
                pressed: true,
            })
        );

        // Key release
        let packet = vec![0xF1, 2, 5, 0];
        assert_eq!(
            decode_raw_hid_packet(&packet),
            Some(DeviceEvent::KeyPressed {
                row: 2,
                col: 5,
                pressed: false,
            })
        );
    }

    #[test]
    fn test_decode_unknown_packet() {
        let packet = vec![0x00, 1, 2, 3];
        assert_eq!(decode_raw_hid_packet(&packet), None);

        let empty: [u8; 0] = [];
        assert_eq!(decode_raw_hid_packet(&empty), None);
    }

    #[test]
    fn test_decode_with_leading_zero_report_id() {
        let packet = vec![0x00, 0xF1, 3, 4, 1];
        assert_eq!(
            decode_raw_hid_packet(&packet),
            Some(DeviceEvent::KeyPressed {
                row: 3,
                col: 4,
                pressed: true,
            })
        );
    }
}
