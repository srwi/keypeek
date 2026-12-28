use super::config::{cached_config_file, resolve_and_parse_config, KanataConfig};
use crate::protocols::{
    DeviceError, DeviceEvent, EventSubscription, KeyboardProtocol, Reopener, StopSignal,
};
use kanata_tcp_protocol::{ClientMessage, ServerMessage};
use keypeek_core::{KeyboardDefinition, KeymapSnapshot};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, OnceLock};
use std::thread;
use std::time::Duration;

const MAX_TCP_MESSAGE_SIZE: usize = 64 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_HANDSHAKE_MESSAGES: usize = 8;

struct KanataReopener {
    address: SocketAddr,
    config_path: Option<PathBuf>,
    cache_file: Option<PathBuf>,
    // Each session ends on its first reload. Keep the new path for all retries.
    reloaded_path: OnceLock<PathBuf>,
}

impl Reopener for KanataReopener {
    fn reopen(&self) -> Result<Box<dyn KeyboardProtocol>, DeviceError> {
        let path = self
            .reloaded_path
            .get()
            .or(self.config_path.as_ref())
            .cloned();
        Ok(Box::new(KanataProtocol::connect_with_cache(
            path,
            self.address,
            self.cache_file.clone(),
        )?))
    }
}

pub struct KanataProtocol {
    reopener: Arc<KanataReopener>,
    config: KanataConfig,
    initial_layer: String,
    reader: Option<BufReader<TcpStream>>,
    stop_signal: StopSignal,
}

impl KanataProtocol {
    pub(super) fn connect(
        config_path: Option<PathBuf>,
        address: SocketAddr,
    ) -> Result<Self, DeviceError> {
        Self::connect_with_cache(config_path, address, cached_config_file(address))
    }

    fn connect_with_cache(
        config_path: Option<PathBuf>,
        socket_address: SocketAddr,
        cache_file: Option<PathBuf>,
    ) -> Result<Self, DeviceError> {
        let stream =
            TcpStream::connect_timeout(&socket_address, HANDSHAKE_TIMEOUT).map_err(|e| {
                DeviceError::Transport(format!(
                    "Could not connect to Kanata TCP server at {socket_address}: {e}. \
                     Ensure Kanata is running with `--port {}`.",
                    socket_address.port()
                ))
            })?;
        stream
            .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(|e| DeviceError::Transport(format!("Failed to configure Kanata TCP: {e}")))?;
        stream
            .set_write_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(|e| DeviceError::Transport(format!("Failed to configure Kanata TCP: {e}")))?;

        let mut reader = BufReader::new(stream);

        // 1. Read initial LayerChange greeting sent by Kanata upon TCP connect.
        let mut initial_layer = match read_server_message(&mut reader)? {
            ServerMessage::LayerChange { new } => new,
            _ => {
                return Err(DeviceError::Protocol(
                    "Kanata TCP server did not send its current layer on connect".to_string(),
                ));
            }
        };

        // 2. Request the full list of layer names so config auto-detection can validate them.
        let mut req = serde_json::to_vec(&ClientMessage::RequestLayerNames {}).map_err(|e| {
            DeviceError::Protocol(format!("Failed to encode RequestLayerNames: {e}"))
        })?;
        req.push(b'\n');
        reader.get_mut().write_all(&req).map_err(|e| {
            DeviceError::Transport(format!("Failed to query Kanata layer names: {e}"))
        })?;

        let mut server_layer_names = Vec::new();
        for _ in 0..MAX_HANDSHAKE_MESSAGES {
            match read_server_message(&mut reader)? {
                ServerMessage::LayerNames { names } => {
                    server_layer_names = names;
                    break;
                }
                ServerMessage::LayerChange { new } => {
                    initial_layer = new;
                }
                ServerMessage::Error { msg } => {
                    log::warn!("Kanata TCP server error during handshake: {msg}");
                    break;
                }
                _ => {}
            }
        }

        // 3. Resolve and parse the .kbd config file (explicit -> cache -> default -> prompt).
        let config = resolve_and_parse_config(
            config_path.as_deref(),
            cache_file.as_deref(),
            &server_layer_names,
            &initial_layer,
        )?;

        Ok(Self {
            reopener: Arc::new(KanataReopener {
                address: socket_address,
                config_path,
                cache_file,
                reloaded_path: OnceLock::new(),
            }),
            config,
            initial_layer,
            reader: Some(reader),
            stop_signal: StopSignal::new(),
        })
    }
}

impl KeyboardProtocol for KanataProtocol {
    fn get_layout_definition(&self) -> &KeyboardDefinition {
        &self.config.definition
    }

    fn read_keymap(&self) -> Result<KeymapSnapshot, DeviceError> {
        Ok(self.config.snapshot.clone())
    }

    fn subscribe_events(&mut self) -> Result<EventSubscription, DeviceError> {
        let reader = self.reader.take().ok_or_else(|| {
            DeviceError::Protocol("Already subscribed to Kanata events".to_string())
        })?;

        let (event_tx, event_rx) = mpsc::channel();
        let initial_event = layer_change_event(&self.initial_layer, &self.config.layer_names)?;
        event_tx.send(initial_event).map_err(|e| {
            DeviceError::Transport(format!("Failed to queue initial Kanata layer: {e}"))
        })?;

        let reopener = self.reopener.clone();
        let reader_stop = self.stop_signal.clone();
        let layer_names = self.config.layer_names.clone();
        thread::spawn(move || {
            if let Err(reason) =
                read_kanata_events(reader, &event_tx, &layer_names, reader_stop, reopener)
            {
                let _ = event_tx.send(DeviceEvent::Disconnected(reason));
            }
        });

        Ok(EventSubscription::new(event_rx, self.stop_signal.clone()))
    }

    fn reopener(&self) -> Option<Arc<dyn Reopener>> {
        Some(self.reopener.clone())
    }

    fn disconnect(&mut self) {
        self.stop_signal.stop();
    }

    fn supports_live_layout_switching(&self) -> bool {
        true
    }
}

impl Drop for KanataProtocol {
    fn drop(&mut self) {
        self.stop_signal.stop();
    }
}

// Preserve partial frames across timeouts and read at most one byte past the limit.
fn read_frame(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    let remaining = MAX_TCP_MESSAGE_SIZE + 1 - buf.len();
    let result = reader.take(remaining as u64).read_until(b'\n', buf);
    if buf.len() > MAX_TCP_MESSAGE_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Kanata TCP message exceeded the maximum message size",
        ));
    }
    result
}

fn read_server_message(reader: &mut BufReader<TcpStream>) -> Result<ServerMessage, DeviceError> {
    let mut buf = Vec::new();
    let bytes = read_frame(reader, &mut buf)
        .map_err(|e| DeviceError::Transport(format!("Failed to read Kanata TCP message: {e}")))?;
    if bytes == 0 {
        return Err(DeviceError::Transport(
            "Kanata TCP server closed the connection during handshake".to_string(),
        ));
    }
    serde_json::from_slice::<ServerMessage>(&buf)
        .map_err(|e| DeviceError::Protocol(format!("Invalid Kanata TCP message: {e}")))
}

fn layer_change_event(name: &str, layer_names: &[String]) -> Result<DeviceEvent, DeviceError> {
    let index = layer_names
        .iter()
        .position(|layer_name| layer_name == name)
        .ok_or_else(|| {
            DeviceError::Protocol(format!(
                "Kanata reports unknown layer '{name}'; reload the Kanata configuration in KeyPeek"
            ))
        })?;
    let layer_mask = 1u32.checked_shl(index as u32).ok_or_else(|| {
        DeviceError::Unsupported(format!("Kanata layer index {index} is not supported"))
    })?;
    Ok(DeviceEvent::LayersChanged {
        active_layers: if index == 0 { 0 } else { layer_mask },
        default_layers: 1,
    })
}

fn read_kanata_events(
    mut reader: BufReader<TcpStream>,
    event_tx: &mpsc::Sender<DeviceEvent>,
    layer_names: &[String],
    stop_signal: StopSignal,
    reopener: Arc<KanataReopener>,
) -> Result<(), String> {
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|e| format!("Failed to configure Kanata TCP event reader: {e}"))?;

    let mut pending = Vec::new();
    while !stop_signal.is_stopped() {
        match read_frame(&mut reader, &mut pending) {
            Ok(0) => return Err("Kanata TCP connection closed".into()),
            Ok(_) if pending.last() == Some(&b'\n') => {}
            Ok(_) => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(e) => return Err(format!("Kanata TCP event reader failed: {e}")),
        }

        let message = serde_json::from_slice(&pending)
            .map_err(|e| format!("Invalid Kanata TCP event: {e}"))?;
        pending.clear();
        match message {
            ServerMessage::LayerChange { new } => {
                let event = layer_change_event(&new, layer_names).map_err(|e| e.to_string())?;
                if event_tx.send(event).is_err() {
                    break;
                }
            }
            ServerMessage::ConfigFileReload { new } => {
                let path = PathBuf::from(new);
                if path.is_file() {
                    let _ = reopener.reloaded_path.set(path);
                }
                return Err(
                    "Kanata configuration reloaded; reconnecting to refresh the overlay".into(),
                );
            }
            ServerMessage::Error { msg } => return Err(format!("Kanata TCP server error: {msg}")),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocols::WriteSupport;
    use std::net::TcpListener;

    #[test]
    fn frame_limit_includes_partial_reads_and_stops_before_unbounded_input() {
        let mut buf = vec![b'x'; MAX_TCP_MESSAGE_SIZE - 1];
        read_frame(&mut &b"\n"[..], &mut buf).unwrap();
        assert_eq!(buf.len(), MAX_TCP_MESSAGE_SIZE);

        for tail in [b"x\n".as_slice(), b"xxxx"] {
            buf.truncate(MAX_TCP_MESSAGE_SIZE - 1);
            let mut input = tail;
            let err = read_frame(&mut input, &mut buf).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(input.len(), tail.len() - 2);
        }
    }

    #[test]
    fn active_kanata_layer_sets_expected_bitmasks() {
        let layers = vec!["base".to_string(), "nav".to_string()];
        assert_eq!(
            layer_change_event("base", &layers).unwrap(),
            DeviceEvent::LayersChanged {
                active_layers: 0,
                default_layers: 1,
            }
        );
        assert_eq!(
            layer_change_event("nav", &layers).unwrap(),
            DeviceEvent::LayersChanged {
                active_layers: 2,
                default_layers: 1,
            }
        );
        assert!(layer_change_event("missing", &layers).is_err());
    }

    #[test]
    fn mock_tcp_handshake_and_event_streaming() {
        let temp_path =
            std::env::temp_dir().join(format!("keypeek_kanata_test_{}.kbd", std::process::id()));
        std::fs::write(
            &temp_path,
            "(defsrc a b)\n(deflayer base a b)\n(deflayer nav left right)\n",
        )
        .unwrap();

        let next_path = temp_path.with_extension("next.kbd");
        std::fs::write(
            &next_path,
            "(defsrc a b)\n(deflayer base b a)\n(deflayer nav left right)\n",
        )
        .unwrap();
        let new = next_path.to_str().unwrap().to_owned();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let handshake = || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .write_all(
                        &ServerMessage::LayerChange {
                            new: "base".to_string(),
                        }
                        .as_bytes(),
                    )
                    .unwrap();

                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req = String::new();
                reader.read_line(&mut req).unwrap();
                let parsed: ClientMessage = serde_json::from_str(&req).unwrap();
                assert!(matches!(parsed, ClientMessage::RequestLayerNames {}));

                stream
                    .write_all(
                        &ServerMessage::LayerNames {
                            names: vec!["base".to_string(), "nav".to_string()],
                        }
                        .as_bytes(),
                    )
                    .unwrap();
                stream
            };
            let mut stream = handshake();
            stream
                .write_all(
                    &ServerMessage::LayerChange {
                        new: "nav".to_string(),
                    }
                    .as_bytes(),
                )
                .unwrap();
            stream
                .write_all(&ServerMessage::ConfigFileReload { new }.as_bytes())
                .unwrap();
            handshake();
        });

        let mut protocol =
            KanataProtocol::connect_with_cache(Some(temp_path.clone()), address, None).unwrap();
        assert!(protocol.supports_live_layout_switching());
        assert_eq!(protocol.write_support(), WriteSupport::None);

        let reopener = protocol.reopener().unwrap();
        let sub = protocol.subscribe_events().unwrap();
        assert_eq!(
            sub.recv_timeout(Duration::from_secs(1)).unwrap(),
            DeviceEvent::LayersChanged {
                active_layers: 0,
                default_layers: 1,
            }
        );
        assert_eq!(
            sub.recv_timeout(Duration::from_secs(1)).unwrap(),
            DeviceEvent::LayersChanged {
                active_layers: 2,
                default_layers: 1,
            }
        );
        assert!(matches!(
            sub.recv_timeout(Duration::from_secs(1)).unwrap(),
            DeviceEvent::Disconnected(_)
        ));

        // The two files have identical layer names, so compare actual bindings.
        let reopened = reopener.reopen().unwrap();
        assert_ne!(
            protocol.read_keymap().unwrap().actions,
            reopened.read_keymap().unwrap().actions
        );
        server.join().unwrap();
        let _ = std::fs::remove_file(&next_path);
        let _ = std::fs::remove_file(&temp_path);
    }

    #[test]
    #[ignore]
    fn live_kanata_connect_and_auto_discover() {
        let mut protocol = KanataProtocol::connect(None, "127.0.0.1:5829".parse().unwrap())
            .expect("should connect to live kanata.service and auto-discover kanata.kbd");
        let snapshot = protocol.read_keymap().expect("should read keymap");
        assert!(
            !snapshot.layers.is_empty(),
            "expected at least one layer from live Kanata config"
        );
        let sub = protocol
            .subscribe_events()
            .expect("should subscribe to live Kanata events");
        let first = sub
            .recv_timeout(Duration::from_secs(1))
            .expect("should receive initial layer event");
        assert!(matches!(first, DeviceEvent::LayersChanged { .. }));
        protocol.disconnect();
    }
}
