//! Reads an RMK keyboard's layout, keymap and live state over Rynk.

use super::action::{read_key_action, read_morse, KeyAction};
use super::client::{self as cmd, RequestError, RynkClient};
use super::wire::{varint, Reader};
use crate::protocols::{
    DeviceError, DeviceEvent, EventSubscription, KeyboardProtocol, RawHidTransport, StopSignal,
};
use keypeek_core::{Key, KeySpec, KeyboardDefinition, KeyboardLayout, KeymapSnapshot, LayerInfo};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Before 1.0, a minor version may reshape messages, so the match is exact.
const PROTOCOL_VERSION: [u8; 2] = [0, 3];

/// RMK has no key press event, so presses are polled. Taps last longer than this.
const PRESS_POLL: Duration = Duration::from_millis(20);
/// How long to leave the matrix alone after the keyboard refused it for being locked.
const LOCKED_RETRY: Duration = Duration::from_secs(2);
/// Long enough for another tool to finish a batch of keymap writes.
const EDIT_SETTLES: Duration = Duration::from_millis(1500);

const MAX_LAYOUT_SIZE: usize = 1024 * 1024;

pub struct RynkProtocol {
    definition: KeyboardDefinition,
    snapshot: KeymapSnapshot,
    /// Moves to the event thread on subscription.
    client: Option<RynkClient>,
    stop_signal: StopSignal,
}

impl RynkProtocol {
    pub fn connect(
        vid: u16,
        pid: u16,
        transport: Box<dyn RawHidTransport>,
    ) -> Result<Self, DeviceError> {
        let mut client = RynkClient::new(transport);
        let version = client.request(cmd::GET_VERSION, &[])?;
        if version != PROTOCOL_VERSION {
            let [major, minor] = PROTOCOL_VERSION;
            return Err(DeviceError::Unsupported(format!(
                "The firmware speaks Rynk {version:?}, and KeyPeek needs {major}.{minor}"
            )));
        }

        // The firmware only reports layer changes to a host that has read its capabilities.
        let caps = Capabilities::read(&client.request(cmd::GET_CAPABILITIES, &[])?)?;
        let snapshot = read_snapshot(&mut client, &caps)?;
        let layouts = read_layouts(&mut client)?;
        Ok(Self {
            definition: KeyboardDefinition {
                vid,
                pid,
                rows: caps.rows,
                cols: caps.cols,
                layouts,
            },
            snapshot,
            client: Some(client),
            stop_signal: StopSignal::new(),
        })
    }
}

impl Drop for RynkProtocol {
    fn drop(&mut self) {
        self.stop_signal.stop();
    }
}

impl KeyboardProtocol for RynkProtocol {
    fn get_layout_definition(&self) -> &KeyboardDefinition {
        &self.definition
    }

    fn read_keymap(&self) -> Result<KeymapSnapshot, DeviceError> {
        Ok(self.snapshot.clone())
    }

    fn subscribe_events(&mut self) -> Result<EventSubscription, DeviceError> {
        let mut client = self
            .client
            .take()
            .ok_or_else(|| DeviceError::Protocol("Already subscribed to RMK events".to_string()))?;
        let (tx, rx) = mpsc::channel();
        let stop = self.stop_signal.clone();
        let (rows, cols) = (self.definition.rows, self.definition.cols);
        thread::spawn(move || {
            if let Err(error) = follow(&mut client, rows, cols, &tx, &stop) {
                let _ = tx.send(DeviceEvent::Disconnected(error.to_string()));
            }
        });
        Ok(EventSubscription::new(rx, self.stop_signal.clone()))
    }

    fn disconnect(&mut self) {
        self.stop_signal.stop();
    }

    fn supports_live_layout_switching(&self) -> bool {
        true
    }
}

/// Reports layer changes and key presses until stopped or an error ends the session.
fn follow(
    client: &mut RynkClient,
    rows: usize,
    cols: usize,
    tx: &mpsc::Sender<DeviceEvent>,
    stop: &StopSignal,
) -> Result<(), DeviceError> {
    let send = |event| tx.send(event).is_ok();
    let mut layers_stale = true;
    let mut last_edit = None;
    let mut pressed = vec![false; rows * cols];
    let mut next_poll = Instant::now();

    while !stop.is_stopped() {
        layers_stale |= client.take_layers_changed();
        if std::mem::take(&mut layers_stale) && !send(read_layers(client)?) {
            return Ok(());
        }

        if client.take_keymap_written() {
            last_edit = Some(Instant::now());
        }
        if last_edit.is_some_and(|at| at.elapsed() >= EDIT_SETTLES) {
            // KeyPeek reconnects by itself, which reads the new keymap.
            return Err(DeviceError::Protocol("The keymap changed".to_string()));
        }

        if Instant::now() >= next_poll {
            next_poll = Instant::now() + PRESS_POLL;
            let now = match client.request(cmd::GET_MATRIX_STATE, &[]) {
                Ok(reply) => read_pressed(&reply, rows, cols)?,
                Err(RequestError::Locked | RequestError::UnknownCommand) => {
                    next_poll = Instant::now() + LOCKED_RETRY;
                    vec![false; rows * cols]
                }
                Err(error) => return Err(error.into()),
            };
            for (i, (&was, &is)) in pressed.iter().zip(&now).enumerate() {
                let (row, col) = (i / cols, i % cols);
                let event = DeviceEvent::KeyPressed {
                    row,
                    col,
                    pressed: is,
                };
                if was != is && !send(event) {
                    return Ok(());
                }
            }
            pressed = now;
        }

        // Short enough to notice a stop signal soon even while the matrix is locked.
        let idle = next_poll.saturating_duration_since(Instant::now());
        client.wait(idle.min(Duration::from_millis(100)))?;
    }
    Ok(())
}

fn read_layers(client: &mut RynkClient) -> Result<DeviceEvent, DeviceError> {
    let (default, active) = match client.request(cmd::GET_LAYER_STATE, &[]) {
        Ok(reply) => {
            let mut r = Reader::new(&reply);
            let default = r.u8()?;
            let bytes = r.bytes(8)?;
            (
                default,
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            )
        }
        // Not every firmware can list the active layers. All of them know the topmost one.
        Err(RequestError::UnknownCommand) => {
            let default = Reader::new(&client.request(cmd::GET_DEFAULT_LAYER, &[])?).u8()?;
            let top = Reader::new(&client.request(cmd::GET_CURRENT_LAYER, &[])?).u8()?;
            (default, layer_bit(top))
        }
        Err(error) => return Err(error.into()),
    };
    // RMK lists the default layer as active, where KeyPeek takes an active layer to be held.
    Ok(DeviceEvent::LayersChanged {
        active_layers: active & !layer_bit(default),
        default_layers: layer_bit(default),
    })
}

fn layer_bit(layer: u8) -> u32 {
    1u32.checked_shl(layer.into()).unwrap_or(0)
}

/// Unpacks the matrix bitmap: one bit per key, with each row padded to whole bytes.
fn read_pressed(reply: &[u8], rows: usize, cols: usize) -> Result<Vec<bool>, DeviceError> {
    let mut r = Reader::new(reply);
    let length = r.varint()?;
    let bitmap = r.bytes(length)?;
    let stride = cols.div_ceil(8);
    Ok((0..rows * cols)
        .map(|i| {
            let (row, col) = (i / cols, i % cols);
            bitmap
                .get(row * stride + col / 8)
                .is_some_and(|byte| byte & (1 << (col % 8)) != 0)
        })
        .collect())
}

/// The parts of `DeviceCapabilities` needed here.
#[derive(Debug, PartialEq)]
struct Capabilities {
    layers: usize,
    rows: usize,
    cols: usize,
    morses: usize,
    ble_profiles: u8,
}

impl Capabilities {
    fn read(reply: &[u8]) -> Result<Self, DeviceError> {
        let mut r = Reader::new(reply);
        let (layers, rows, cols) = (r.u8()?, r.u8()?, r.u8()?);
        r.bytes(4)?; // encoders, combos, keys per combo, macros
        r.varint()?; // macro space
        r.bool()?; // macros writable
        let morses = r.u8()?;
        r.bytes(7)?; // patterns, forks, storage, lighting, split, peripherals, BLE
        let ble_profiles = r.u8()?;
        if rows == 0 || cols == 0 {
            return Err(DeviceError::Protocol(
                "The keyboard reports an empty key matrix".to_string(),
            ));
        }
        Ok(Self {
            layers: layers.into(),
            rows: rows.into(),
            cols: cols.into(),
            morses: morses.into(),
            ble_profiles,
        })
    }
}

fn read_snapshot(
    client: &mut RynkClient,
    caps: &Capabilities,
) -> Result<KeymapSnapshot, DeviceError> {
    let ended_early = || DeviceError::Protocol("The keymap ended early".to_string());
    let (rows, cols) = (caps.rows, caps.cols);
    let total = caps.layers * rows * cols;

    let mut actions = Vec::with_capacity(total);
    while actions.len() < total {
        let at = actions.len();
        let start = [at / (rows * cols), at / cols % rows, at % cols].map(|n| n as u8);
        let page = client.request(cmd::GET_KEYMAP_BULK, &start)?;
        actions.extend(Reader::new(&page).list(|r| read_key_action(r, caps.ble_profiles))?);
        if actions.len() == at {
            return Err(ended_early());
        }
    }

    let mut morses = Vec::with_capacity(caps.morses);
    while morses.len() < caps.morses {
        let at = morses.len();
        let page = client.request(cmd::GET_MORSE_BULK, &[at as u8])?;
        morses.extend(Reader::new(&page).list(|r| read_morse(r, caps.ble_profiles))?);
        if morses.len() == at {
            return Err(ended_early());
        }
    }

    let mut layers = LayerInfo::indexed(caps.layers);
    for (index, layer) in layers.iter_mut().enumerate() {
        match client.request(cmd::GET_LAYER_METADATA, &[index as u8]) {
            Ok(reply) => {
                let mut r = Reader::new(&reply);
                r.bool()?; // occupied
                layer.name = Some(r.string()?).filter(|name| !name.is_empty());
            }
            Err(RequestError::UnknownCommand) => break,
            Err(error) => return Err(error.into()),
        }
    }

    let mut specs = actions.into_iter().map(|action| match action {
        KeyAction::Spec(spec) => spec,
        KeyAction::Morse(index) => morses
            .get(usize::from(index))
            .cloned()
            .unwrap_or(KeySpec::None),
    });
    let actions = (0..caps.layers)
        .map(|_| {
            (0..rows)
                .map(|_| (0..cols).map(|_| specs.next()).collect())
                .collect()
        })
        .collect();
    Ok(KeymapSnapshot { layers, actions })
}

/// Reads every layout variant, with the firmware's default first.
fn read_layouts(client: &mut RynkClient) -> Result<Vec<KeyboardLayout>, DeviceError> {
    let mut blob = Vec::new();
    loop {
        let reply = client.request(cmd::GET_LAYOUT, &varint(blob.len()))?;
        let mut r = Reader::new(&reply);
        let total = r.varint()?;
        let count = r.varint()?;
        blob.extend_from_slice(r.bytes(count)?);
        if blob.len() >= total {
            break;
        }
        if count == 0 {
            return Err(DeviceError::Protocol("The layout ended early".to_string()));
        }
    }
    if blob.is_empty() {
        return Err(DeviceError::Unsupported(
            "The firmware does not describe its physical layout".to_string(),
        ));
    }
    let info = miniz_oxide::inflate::decompress_to_vec_with_limit(&blob, MAX_LAYOUT_SIZE)
        .map_err(|e| DeviceError::Protocol(format!("Cannot unpack the layout: {e}")))?;
    parse_layouts(&info)
}

/// Parses a `LayoutInfo`.
fn parse_layouts(info: &[u8]) -> Result<Vec<KeyboardLayout>, DeviceError> {
    let mut r = Reader::new(info);
    let default = usize::from(r.u8()?);
    let mut layouts = r.list(|r| {
        let name = r.string()?;
        let mut keys = r.list(read_key)?;
        r.list(|r| {
            r.bytes(9)?; // encoder id, x, y
            if r.bool()? {
                r.bytes(12)?;
            }
            Ok(())
        })?;
        move_to_origin(&mut keys);
        Ok(KeyboardLayout { name, keys })
    })?;
    for (index, layout) in layouts.iter_mut().enumerate() {
        if layout.name.is_empty() {
            layout.name = format!("Layout {}", index + 1);
        }
    }
    if default < layouts.len() {
        layouts[..=default].rotate_right(1);
    }
    Ok(layouts)
}

fn read_key(r: &mut Reader) -> Result<Key, DeviceError> {
    let (row, col) = (r.u8()?, r.u8()?);
    let (center_x, center_y) = (r.f32()?, r.f32()?);
    let (w, h, angle) = (r.f32()?, r.f32()?, r.f32()?);
    if r.bool()? {
        r.bytes(16)?; // second rectangle of an L-shaped key
    }
    if r.bool()? {
        r.bytes(12)?; // rotation pivot, already applied to the centre
    }
    Ok(Key {
        row: row.into(),
        col: col.into(),
        x: center_x - w / 2.0,
        y: center_y - h / 2.0,
        w,
        h,
        r: angle,
    })
}

/// Shifts keys so that the leftmost and topmost corners, after rotation, are at zero.
fn move_to_origin(keys: &mut [Key]) {
    let (mut left, mut top) = (f32::INFINITY, f32::INFINITY);
    for key in keys.iter() {
        let (sin, cos) = key.r.to_radians().sin_cos();
        let half_width = (key.w * cos.abs() + key.h * sin.abs()) / 2.0;
        let half_height = (key.w * sin.abs() + key.h * cos.abs()) / 2.0;
        left = left.min(key.x + key.w / 2.0 - half_width);
        top = top.min(key.y + key.h / 2.0 - half_height);
    }
    for key in keys {
        key.x -= left;
        key.y -= top;
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::{cobs_decode, cobs_encode};
    use super::*;
    use keypeek_core::{HidKey, LayerActivation, Modifiers};
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    const UNKNOWN_COMMAND: &[u8] = &[1, 6];
    const LOCKED: &[u8] = &[1, 7];

    /// Answers requests like a 1x2 keyboard with two layers, and records which ones it got.
    #[derive(Clone, Default)]
    struct FakeKeyboard {
        replies: Arc<Mutex<HashMap<u16, Vec<u8>>>>,
        outgoing: Arc<Mutex<VecDeque<Vec<u8>>>>,
        requests: Arc<Mutex<Vec<u16>>>,
        unplugged: Arc<Mutex<bool>>,
    }

    impl FakeKeyboard {
        fn new() -> Self {
            let keyboard = Self::default();
            for (cmd, payload) in [
                (cmd::GET_VERSION, vec![0, 3]),
                (
                    cmd::GET_CAPABILITIES,
                    vec![
                        2, 1, 2, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 4, 1, 0, 0, 0, 0, 1,
                    ],
                ),
                // A and MO(1), then transparent and morse 0.
                (cmd::GET_KEYMAP_BULK, vec![4, 2, 1, 0, 4, 2, 4, 1, 1, 5, 0]),
                // Tap B, hold Shift.
                (cmd::GET_MORSE_BULK, vec![1, 0, 2, 2, 1, 0, 5, 3, 2, 2]),
                (cmd::GET_LAYER_METADATA, [&[1, 3][..], b"Nav"].concat()),
                (cmd::GET_LAYOUT, layout_chunk()),
                (cmd::GET_LAYER_STATE, vec![0, 1, 0, 0, 0, 0, 0, 0, 0]),
                (cmd::GET_MATRIX_STATE, vec![1, 0]),
            ] {
                keyboard.reply(cmd, &[&[0][..], &payload].concat());
            }
            keyboard
        }

        fn reply(&self, cmd: u16, result: &[u8]) {
            self.replies.lock().unwrap().insert(cmd, result.to_vec());
        }

        fn send(&self, cmd: u16, seq: u8, payload: &[u8]) {
            let mut frame = cmd.to_le_bytes().to_vec();
            frame.push(seq);
            frame.extend_from_slice(payload);
            let mut outgoing = self.outgoing.lock().unwrap();
            for chunk in cobs_encode(&frame).chunks(32) {
                let mut report = chunk.to_vec();
                report.resize(32, 0);
                outgoing.push_back(report);
            }
        }

        fn connect(&self) -> Result<RynkProtocol, DeviceError> {
            RynkProtocol::connect(1, 2, Box::new(self.clone()))
        }
    }

    impl RawHidTransport for FakeKeyboard {
        fn write_output_report(&mut self, data: &[u8]) -> Result<(), DeviceError> {
            let frame = cobs_decode(&data[..data.len() - 1]).unwrap();
            let cmd = u16::from_le_bytes([frame[0], frame[1]]);
            self.requests.lock().unwrap().push(cmd);
            let reply = self.replies.lock().unwrap().get(&cmd).cloned();
            self.send(cmd, frame[2], &reply.unwrap_or(UNKNOWN_COMMAND.to_vec()));
            Ok(())
        }

        fn read_input_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, DeviceError> {
            if *self.unplugged.lock().unwrap() {
                return Err(DeviceError::Transport("unplugged".to_string()));
            }
            let report = self.outgoing.lock().unwrap().pop_front();
            if report.is_none() {
                thread::sleep(timeout.min(Duration::from_millis(1)));
            }
            Ok(report)
        }
    }

    /// Two variants: "Other" without keys, and the default "Main" with two keys.
    fn layout_info() -> Vec<u8> {
        let key = |col: u8, x: f32, angle: f32| {
            let mut bytes = vec![0, col];
            for value in [x, 0.0, 1.0, 1.0, angle] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend([0, 0]);
            bytes
        };
        [
            &[1, 2, 5][..],
            b"Other",
            &[0, 0, 4],
            b"Main",
            &[2],
            &key(0, 0.0, 0.0),
            &key(1, 1.5, 0.0),
            &[0],
        ]
        .concat()
    }

    fn layout_chunk() -> Vec<u8> {
        let blob = miniz_oxide::deflate::compress_to_vec(&layout_info(), 6);
        [varint(blob.len()), varint(blob.len()), blob].concat()
    }

    fn next(events: &EventSubscription) -> DeviceEvent {
        events.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn layers(active_layers: u32) -> DeviceEvent {
        DeviceEvent::LayersChanged {
            active_layers,
            default_layers: 1,
        }
    }

    #[test]
    fn reads_the_keymap_and_layout() {
        let protocol = FakeKeyboard::new().connect().unwrap();

        let snapshot = protocol.read_keymap().unwrap();
        assert_eq!(snapshot.layers[1].name.as_deref(), Some("Nav"));
        let b_with_shift = KeySpec::ModTap {
            hold: Modifiers::from_hid_mask(0x02),
            tap: HidKey::keyboard(0x05),
            tap_modifiers: Modifiers::default(),
        };
        assert_eq!(
            snapshot.actions,
            [
                [[
                    Some(KeySpec::KeyPress {
                        key: HidKey::keyboard(0x04),
                        modifiers: Modifiers::default(),
                    }),
                    Some(KeySpec::Layer {
                        layer: 1,
                        activation: LayerActivation::Momentary,
                    }),
                ]],
                [[Some(KeySpec::Transparent), Some(b_with_shift)]],
            ]
        );

        let definition = protocol.get_layout_definition();
        assert_eq!(definition.get_layout_names(), ["Main", "Other"]);
        let keys = &definition.layouts[0].keys;
        assert_eq!((keys[0].x, keys[0].y), (0.0, 0.0));
        assert_eq!((keys[1].x, keys[1].col), (1.5, 1));
    }

    /// The reply in rmk-types' wire_frames.snap, whose fields count up from 1.
    #[test]
    fn reads_capabilities() {
        let reply = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x01, 0x09, 0x0a, 0x0b, 0x01, 0x00,
            0x01, 0x0c, 0x01, 0x0d,
        ];
        assert_eq!(
            Capabilities::read(&reply).unwrap(),
            Capabilities {
                layers: 1,
                rows: 2,
                cols: 3,
                morses: 9,
                ble_profiles: 13,
            }
        );
        assert!(Capabilities::read(&[0; 24]).is_err());
    }

    #[test]
    fn rejects_other_protocol_versions() {
        let keyboard = FakeKeyboard::new();
        keyboard.reply(cmd::GET_VERSION, &[0, 0, 4]);
        assert!(matches!(
            keyboard.connect(),
            Err(DeviceError::Unsupported(_))
        ));
    }

    #[test]
    fn reports_layers_and_presses() {
        let keyboard = FakeKeyboard::new();
        let events = keyboard.connect().unwrap().subscribe_events_for_test();
        assert_eq!(next(&events), layers(0));

        keyboard.reply(cmd::GET_LAYER_STATE, &[0, 0, 0b11, 0, 0, 0, 0, 0, 0, 0]);
        keyboard.send(cmd::LAYER_CHANGE, 0, &[1]);
        assert_eq!(next(&events), layers(0b10));

        let press = |pressed| DeviceEvent::KeyPressed {
            row: 0,
            col: 1,
            pressed,
        };
        keyboard.reply(cmd::GET_MATRIX_STATE, &[0, 1, 0b10]);
        assert_eq!(next(&events), press(true));
        // Locking the keyboard while a key is down must not leave it lit.
        keyboard.reply(cmd::GET_MATRIX_STATE, LOCKED);
        assert_eq!(next(&events), press(false));
    }

    #[test]
    fn firmware_without_the_layer_extensions_still_works() {
        let keyboard = FakeKeyboard::new();
        keyboard.reply(cmd::GET_LAYER_METADATA, UNKNOWN_COMMAND);
        keyboard.reply(cmd::GET_LAYER_STATE, UNKNOWN_COMMAND);
        keyboard.reply(cmd::GET_DEFAULT_LAYER, &[0, 0]);
        keyboard.reply(cmd::GET_CURRENT_LAYER, &[0, 1]);

        let protocol = keyboard.connect().unwrap();
        assert_eq!(protocol.read_keymap().unwrap().layers[0].name, None);
        assert_eq!(next(&protocol.subscribe_events_for_test()), layers(0b10));
    }

    #[test]
    fn unplugging_ends_the_session() {
        let keyboard = FakeKeyboard::new();
        let events = keyboard.connect().unwrap().subscribe_events_for_test();
        assert_eq!(next(&events), layers(0));
        *keyboard.unplugged.lock().unwrap() = true;
        assert!(matches!(next(&events), DeviceEvent::Disconnected(_)));
    }

    #[test]
    fn an_edit_by_another_tool_ends_the_session_so_the_keymap_is_reread() {
        let keyboard = FakeKeyboard::new();
        let events = keyboard.connect().unwrap().subscribe_events_for_test();
        assert_eq!(next(&events), layers(0));
        keyboard.send(0x0102, 9, &[0]);
        assert!(matches!(next(&events), DeviceEvent::Disconnected(_)));
    }

    #[test]
    fn never_sends_a_write() {
        let keyboard = FakeKeyboard::new();
        let events = keyboard.connect().unwrap().subscribe_events_for_test();
        next(&events);
        let reads = [
            cmd::GET_VERSION,
            cmd::GET_CAPABILITIES,
            cmd::GET_LAYOUT,
            cmd::GET_KEYMAP_BULK,
            cmd::GET_MORSE_BULK,
            cmd::GET_LAYER_METADATA,
            cmd::GET_LAYER_STATE,
            cmd::GET_MATRIX_STATE,
        ];
        let requests = keyboard.requests.lock().unwrap();
        assert!(requests.iter().all(|cmd| reads.contains(cmd)));
    }

    #[test]
    fn rotated_keys_stay_inside_the_layout() {
        let mut keys = vec![Key {
            row: 0,
            col: 0,
            x: 4.0,
            y: 4.0,
            w: 2.0,
            h: 1.0,
            r: 90.0,
        }];
        move_to_origin(&mut keys);
        // Standing upright, the key covers x 0..1 and y 0..2 around its centre at (0.5, 1).
        assert!((keys[0].x + 0.5).abs() < 1e-5);
        assert!((keys[0].y - 0.5).abs() < 1e-5);
    }

    impl RynkProtocol {
        /// Subscribes and keeps the session running after the protocol itself is dropped.
        fn subscribe_events_for_test(mut self) -> EventSubscription {
            let events = self.subscribe_events().unwrap();
            self.stop_signal = StopSignal::new();
            events
        }
    }

    /// Reads (never writes) a real keyboard: `cargo test -- --ignored live_keyboard`.
    #[cfg(feature = "hidapi")]
    #[test]
    #[ignore = "needs an RMK keyboard on USB"]
    fn live_keyboard() {
        use crate::firmware::rynk::discovery::RynkScanner;
        use crate::key_presenter::present_standard_key;
        use crate::{device_discovery::DiscoveryContext, scan_all_hid, DeviceDriverScanner};

        let devices = RynkScanner.scan(&mut DiscoveryContext::new(scan_all_hid()));
        let device = devices.first().expect("no RMK keyboard found");
        println!("{}", device.display_name());
        let mut protocol = crate::connect_protocol(&device.spec).unwrap();
        let events = protocol.subscribe_events().unwrap();
        println!("{:?}", next(&events));

        let definition = protocol.get_layout_definition();
        let snapshot = protocol.read_keymap().unwrap();
        let names: Vec<_> = snapshot
            .layers
            .iter()
            .map(|layer| layer.name.clone().unwrap_or_default())
            .collect();
        println!(
            "layers {names:?}, layouts {:?}",
            definition.get_layout_names()
        );
        for (index, layer) in snapshot.actions.iter().enumerate() {
            println!("-- {index} {}", names[index]);
            for key in &definition.layouts[0].keys {
                let spec = layer[key.row][key.col].as_ref().unwrap();
                let Some(legend) = present_standard_key(spec, &names) else {
                    continue;
                };
                println!(
                    "{},{} {:?} {:?} {:?} {:?}",
                    key.row,
                    key.col,
                    legend.tap.full,
                    legend.argument.map(|a| a.full),
                    legend.symbol,
                    legend.layer_ref,
                );
            }
        }
    }
}
