use super::{parse_kanata_args, DiscoveredKanata};

pub(super) fn discover_os_instances() -> Vec<DiscoveredKanata> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let self_pid = std::process::id();
    let mut found = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };
        if pid == self_pid {
            continue;
        }

        let proc_dir = entry.path();
        let Ok(raw_cmdline) = std::fs::read(proc_dir.join("cmdline")) else {
            continue;
        };
        if raw_cmdline.is_empty() {
            continue;
        }

        let mut args: Vec<String> = raw_cmdline
            .split(|&b| b == 0)
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        while args.last().is_some_and(String::is_empty) {
            args.pop();
        }
        let cwd = args
            .iter()
            .any(|arg| arg.starts_with("-c") || arg.starts_with("--cfg"))
            .then(|| std::fs::read_link(proc_dir.join("cwd")).ok())
            .flatten();
        if let Some(instance) = parse_kanata_args(&args, cwd.as_deref()) {
            found.push(instance);
        }
    }

    found
}
