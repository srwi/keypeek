use crate::device_discovery::{DeviceDriverScanner, DiscoveredDevice, DiscoveryContext};
use crate::protocols::ConnectionSpec;
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux::discover_os_instances;
#[cfg(target_os = "macos")]
use macos::discover_os_instances;
#[cfg(target_os = "windows")]
use windows::discover_os_instances;

/// Optional environment variable to specify a Kanata TCP endpoint directly
/// (for example `127.0.0.1:5829` or `5829`) in restricted environments such as
/// containers, VMs, or `hidepid=2` systems where process inspection is blocked.
const ENV_KANATA_ADDR: &str = "KEYPEEK_KANATA_ADDR";

pub struct KanataScanner;

impl DeviceDriverScanner for KanataScanner {
    fn scan(&self, _ctx: &mut DiscoveryContext) -> Vec<DiscoveredDevice> {
        let mut instances = discover_os_instances();

        if let Ok(raw_addr) = std::env::var(ENV_KANATA_ADDR) {
            if let Some(addr) = normalize_port_arg(&raw_addr) {
                instances.push(DiscoveredKanata {
                    address: Some(addr),
                    config_path: None,
                });
            }
        }

        deduplicate_instances(instances)
            .into_iter()
            .map(DiscoveredKanata::into_discovered_device)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscoveredKanata {
    address: Option<SocketAddr>,
    config_path: Option<PathBuf>,
}

impl DiscoveredKanata {
    fn into_discovered_device(self) -> DiscoveredDevice {
        let base_name = match &self.address {
            Some(addr) => format!("Kanata [{addr}]"),
            None => "Kanata".to_string(),
        };
        DiscoveredDevice {
            base_name,
            usb_id: None,
            driver_id: "kanata",
            protocol_label: "TCP",
            requires_layout_file: false,
            spec: ConnectionSpec::Kanata {
                config_path: self.config_path,
                address: self.address,
            },
        }
    }
}

fn is_kanata_executable_name(file_name: &str) -> bool {
    let lower = file_name.trim().to_ascii_lowercase();
    let lower = lower.strip_suffix(".exe").unwrap_or(&lower);
    if lower.contains('.') {
        return false;
    }
    if lower.starts_with("kanata-tray") || lower.starts_with("kanata_tray") {
        return false;
    }
    lower == "kanata" || lower.starts_with("kanata_") || lower.starts_with("kanata-")
}

fn normalize_address(addr: SocketAddr) -> Option<SocketAddr> {
    match addr {
        _ if addr.port() == 0 => None,
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => {
            Some((Ipv4Addr::LOCALHOST, v4.port()).into())
        }
        SocketAddr::V6(v6) if v6.ip().is_unspecified() => {
            Some((Ipv6Addr::LOCALHOST, v6.port()).into())
        }
        _ => Some(addr),
    }
}

fn normalize_port_arg(raw: &str) -> Option<SocketAddr> {
    let raw = raw.trim();
    let addr = match raw.split_once(':') {
        None => (Ipv4Addr::LOCALHOST, raw.parse::<u16>().ok()?).into(),
        Some((host, port)) if host.eq_ignore_ascii_case("localhost") => {
            (Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?).into()
        }
        _ => raw.parse().ok()?,
    };
    normalize_address(addr)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn parse_kanata_args(args: &[String], cwd: Option<&Path>) -> Option<DiscoveredKanata> {
    let exe = Path::new(args.first()?).file_name()?.to_str()?;
    if !is_kanata_executable_name(exe) || args.get(1).map(String::as_str) == Some("msg") {
        return None;
    }
    let mut address = None;
    let mut config_path = None;
    let mut args = args.iter().skip(1).map(String::as_str);
    while let Some(arg) = args.next() {
        if matches!(
            arg,
            "--check" | "-h" | "--help" | "-V" | "--version" | "-l" | "--list"
        ) {
            return None;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(flag, "-p" | "--port" | "-c" | "--cfg") {
            continue;
        }
        let Some(value) = inline.or_else(|| args.next()) else {
            break;
        };
        if matches!(flag, "-p" | "--port") {
            address = normalize_port_arg(value);
        } else if config_path.is_none() && !value.trim().is_empty() {
            let path = cwd.unwrap_or(Path::new("")).join(value.trim());
            config_path = path.is_file().then_some(path);
        }
    }
    Some(DiscoveredKanata {
        address,
        config_path,
    })
}

fn deduplicate_instances(instances: Vec<DiscoveredKanata>) -> Vec<DiscoveredKanata> {
    let mut by_address = BTreeMap::new();
    for instance in instances {
        let entry = by_address.entry(instance.address).or_insert(None);
        if entry.is_none() {
            *entry = instance.config_path;
        }
    }
    // Only show the missing-port hint if there are no usable listeners.
    if by_address.len() > 1 {
        by_address.remove(&None);
    }
    by_address
        .into_iter()
        .map(|(address, config_path)| DiscoveredKanata {
            address,
            config_path,
        })
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn discover_os_instances() -> Vec<DiscoveredKanata> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::macos::parse_ps_line;
    use super::*;
    use crate::firmware::bundle_for_spec;
    use crate::protocols::DeviceError;

    #[test]
    fn executable_name_matching() {
        assert!(is_kanata_executable_name("kanata"));
        assert!(is_kanata_executable_name("kanata.exe"));
        assert!(is_kanata_executable_name("KANATA.EXE"));
        assert!(is_kanata_executable_name("kanata_gui.exe"));
        assert!(is_kanata_executable_name(
            "kanata_windows_tty_winIOv2_x64.exe"
        ));
        assert!(is_kanata_executable_name("kanata-cmd"));

        assert!(!is_kanata_executable_name("kanata-tray"));
        assert!(!is_kanata_executable_name("kanata-tray.exe"));
        assert!(!is_kanata_executable_name("kanata_tray"));
        assert!(!is_kanata_executable_name("kanata.kbd"));
        assert!(!is_kanata_executable_name("kanata.service"));
        assert!(!is_kanata_executable_name("vim"));
        assert!(!is_kanata_executable_name("b\u{fc}hne"));
        assert!(!is_kanata_executable_name(""));
    }

    #[test]
    fn port_arg_normalization() {
        for (input, expected) in [
            ("5829", "127.0.0.1:5829"),
            ("127.0.0.1:4039", "127.0.0.1:4039"),
            ("0.0.0.0:5829", "127.0.0.1:5829"),
            ("[::]:5829", "[::1]:5829"),
            ("localhost:5829", "127.0.0.1:5829"),
        ] {
            assert_eq!(normalize_port_arg(input), Some(expected.parse().unwrap()));
        }
        assert_eq!(normalize_port_arg("0"), None);
        assert_eq!(normalize_port_arg("not-a-port"), None);
    }

    #[test]
    fn duplicate_endpoints_keep_config_and_suppress_missing_port_hint() {
        let address = normalize_port_arg("5829");
        let known = DiscoveredKanata {
            address,
            config_path: Some("test.kbd".into()),
        };
        let empty = DiscoveredKanata {
            address,
            config_path: None,
        };
        let hint = DiscoveredKanata {
            address: None,
            config_path: None,
        };
        assert_eq!(
            deduplicate_instances(vec![hint, empty.clone(), known.clone(), empty]),
            vec![known]
        );
    }

    #[test]
    fn parse_kanata_cli_args_and_cfg() {
        let temp_dir = std::env::temp_dir().join(format!(
            "keypeek_kanata_discovery_test_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let cfg_file = temp_dir.join("test.kbd");
        std::fs::write(&cfg_file, "(defsrc a)\n(deflayer base a)\n").unwrap();

        let args = vec![
            "/usr/local/bin/kanata".to_string(),
            "--cfg".to_string(),
            "test.kbd".to_string(),
            "--port".to_string(),
            "127.0.0.1:5829".to_string(),
        ];
        let parsed = parse_kanata_args(&args, Some(&temp_dir)).expect("should parse kanata");
        assert_eq!(parsed.address, Some("127.0.0.1:5829".parse().unwrap()));
        assert_eq!(parsed.config_path.as_ref(), Some(&cfg_file));

        let bare_port = vec![
            "kanata".to_string(),
            "-p=4039".to_string(),
            format!("--cfg={}", cfg_file.display()),
        ];
        let parsed_bare = parse_kanata_args(&bare_port, None).expect("should parse equals syntax");
        assert_eq!(parsed_bare.address, Some("127.0.0.1:4039".parse().unwrap()));
        assert_eq!(parsed_bare.config_path.as_ref(), Some(&cfg_file));

        let no_port = vec![
            "kanata".to_string(),
            "-c".to_string(),
            cfg_file.to_string_lossy().into_owned(),
        ];
        let parsed_no_port =
            parse_kanata_args(&no_port, None).expect("should detect running without port");
        assert_eq!(parsed_no_port.address, None);
        assert_eq!(parsed_no_port.config_path.as_ref(), Some(&cfg_file));

        // Non-daemon / helper invocations must be ignored.
        assert!(parse_kanata_args(&["kanata".into(), "--check".into()], None).is_none());
        assert!(parse_kanata_args(&["kanata".into(), "--list".into()], None).is_none());
        assert!(
            parse_kanata_args(&["kanata".into(), "msg".into(), "layer".into()], None).is_none()
        );
        assert!(parse_kanata_args(
            &["kanata-tray".into(), "--port".into(), "5829".into()],
            None
        )
        .is_none());

        let _ = std::fs::remove_file(&cfg_file);
        let _ = std::fs::remove_dir(&temp_dir);
    }

    #[test]
    fn parse_macos_ps_lines() {
        let standard =
            parse_ps_line("/usr/local/bin/kanata --port 5829 --cfg /etc/kanata/kanata.kbd")
                .expect("should parse standard ps line");
        let parsed = parse_kanata_args(&standard, None).unwrap();
        assert_eq!(parsed.address, Some("127.0.0.1:5829".parse().unwrap()));

        let spaced_bin = parse_ps_line("/Library/Application Support/kanata/kanata --port 5829")
            .expect("should parse spaced executable path");
        let parsed_spaced = parse_kanata_args(&spaced_bin, None).unwrap();
        assert_eq!(
            parsed_spaced.address,
            Some("127.0.0.1:5829".parse().unwrap())
        );

        assert!(parse_ps_line("vim /etc/kanata/kanata.kbd").is_none());
        assert!(parse_ps_line("grep --color kanata").is_none());
    }

    #[test]
    fn missing_port_returns_actionable_transport_error() {
        let dev = DiscoveredKanata {
            address: None,
            config_path: None,
        }
        .into_discovered_device();
        assert_eq!(dev.display_name(), "Kanata (TCP)");

        let bundle = bundle_for_spec(&dev.spec);
        let err = bundle
            .connect(&dev.spec)
            .err()
            .expect("missing port should fail with guidance");
        assert!(matches!(err, DeviceError::Transport(msg) if msg.contains("--port")));
    }

    #[test]
    #[ignore]
    fn live_kanata_scanner_discovers_running_service() {
        let devices = KanataScanner.scan(&mut DiscoveryContext::default());
        assert!(
            !devices.is_empty(),
            "expected KanataScanner to discover running kanata.service"
        );
        let dev = &devices[0];
        assert_eq!(dev.display_name(), "Kanata [127.0.0.1:5829] (TCP)");
        assert!(matches!(
            &dev.spec,
            ConnectionSpec::Kanata {
                config_path,
                address: Some(addr),
            } if *addr == "127.0.0.1:5829".parse::<SocketAddr>().unwrap() && config_path.as_deref() == Some(Path::new("/etc/kanata/kanata.kbd"))
        ));
    }
}
