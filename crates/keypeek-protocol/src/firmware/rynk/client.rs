//! A read-only Rynk session over raw HID.

use super::wire::{cobs_decode, cobs_encode};
use crate::protocols::{DeviceError, RawHidTransport};
use std::time::{Duration, Instant};

pub const GET_VERSION: u16 = 0x0001;
pub const GET_CAPABILITIES: u16 = 0x0002;
pub const GET_LAYOUT: u16 = 0x0009;
pub const GET_DEFAULT_LAYER: u16 = 0x0103;
pub const GET_KEYMAP_BULK: u16 = 0x0107;
pub const GET_LAYER_METADATA: u16 = 0x0109;
pub const GET_MORSE_BULK: u16 = 0x0403;
pub const GET_CURRENT_LAYER: u16 = 0x0801;
pub const GET_MATRIX_STATE: u16 = 0x0802;
pub const GET_LAYER_STATE: u16 = 0x0808;
pub const LAYER_CHANGE: u16 = 0x8001;

/// Commands that change what a key shows. KeyPeek never sends them, but sees other tools' replies:
/// SetKeyAction, SetKeymapBulk, SetLayerMetadata, SetMorse, SetMorseBulk.
const KEYMAP_WRITES: [u16; 5] = [0x0102, 0x0108, 0x010a, 0x0402, 0x0404];

/// Every open handle receives every report, so other tools see our replies too. RMK's own host
/// client numbers its requests from 1 and drops replies numbered 0, so with 0 it never takes one
/// of ours for its own. We send one request at a time and need no numbering ourselves.
const SEQ: u8 = 0;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_FRAME: usize = 128 * 1024;

#[derive(Debug)]
pub enum RequestError {
    /// The link failed or the keyboard stopped answering.
    Device(DeviceError),
    /// This firmware does not have the command.
    UnknownCommand,
    /// The command is refused while the keyboard is locked.
    Locked,
    /// The keyboard answered with another error.
    Rejected { cmd: u16, code: Option<u8> },
}

impl From<DeviceError> for RequestError {
    fn from(error: DeviceError) -> Self {
        Self::Device(error)
    }
}

impl From<RequestError> for DeviceError {
    fn from(error: RequestError) -> Self {
        match error {
            RequestError::Device(error) => error,
            RequestError::UnknownCommand => {
                Self::Unsupported("The firmware lacks a Rynk command KeyPeek needs".to_string())
            }
            RequestError::Locked => Self::Protocol("The keyboard is locked".to_string()),
            RequestError::Rejected { cmd, code } => {
                Self::Protocol(format!("Rynk command {cmd:#06x} failed (error {code:?})"))
            }
        }
    }
}

pub struct RynkClient {
    transport: Box<dyn RawHidTransport>,
    partial: Vec<u8>,
    layers_changed: bool,
    keymap_written: bool,
}

impl RynkClient {
    pub fn new(transport: Box<dyn RawHidTransport>) -> Self {
        Self {
            transport,
            partial: Vec::new(),
            layers_changed: false,
            keymap_written: false,
        }
    }

    /// Whether the active layers changed since the last call.
    pub fn take_layers_changed(&mut self) -> bool {
        std::mem::take(&mut self.layers_changed)
    }

    /// Whether another tool changed the keymap since the last call.
    pub fn take_keymap_written(&mut self) -> bool {
        std::mem::take(&mut self.keymap_written)
    }

    /// Sends one request and returns the payload of its successful reply.
    pub fn request(&mut self, cmd: u16, payload: &[u8]) -> Result<Vec<u8>, RequestError> {
        let mut frame = cmd.to_le_bytes().to_vec();
        frame.push(SEQ);
        frame.extend_from_slice(payload);
        self.transport.write_output_report(&cobs_encode(&frame))?;

        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RequestError::Device(DeviceError::Transport(
                    "The keyboard did not answer".to_string(),
                )));
            }
            let Some(reply) = self.receive(left, Some(cmd))? else {
                continue;
            };
            return match reply[..] {
                [0, ref payload @ ..] => Ok(payload.to_vec()),
                [_, 6, ..] => Err(RequestError::UnknownCommand),
                [_, 7, ..] => Err(RequestError::Locked),
                _ => Err(RequestError::Rejected {
                    cmd,
                    code: reply.get(1).copied(),
                }),
            };
        }
    }

    /// Takes in the next report, waiting up to `timeout` for it.
    pub fn wait(&mut self, timeout: Duration) -> Result<(), DeviceError> {
        self.receive(timeout, None).map(|_| ())
    }

    fn receive(
        &mut self,
        timeout: Duration,
        awaited: Option<u16>,
    ) -> Result<Option<Vec<u8>>, DeviceError> {
        let report = self.transport.read_input_report(timeout)?;
        let mut reply = None;
        // Frames span reports, end with a zero, and the last report is padded with zeros.
        for byte in report.unwrap_or_default() {
            if byte != 0 {
                if self.partial.len() < MAX_FRAME {
                    self.partial.push(byte);
                }
                continue;
            }
            let frame = cobs_decode(&std::mem::take(&mut self.partial)).unwrap_or_default();
            let [low, high, seq, ref payload @ ..] = frame[..] else {
                continue;
            };
            let cmd = u16::from_le_bytes([low, high]);
            if cmd == LAYER_CHANGE {
                self.layers_changed = true;
            } else if seq == SEQ && awaited == Some(cmd) {
                reply = Some(payload.to_vec());
            } else if KEYMAP_WRITES.contains(&cmd) {
                self.keymap_written = true;
            }
        }
        Ok(reply)
    }
}
