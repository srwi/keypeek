use super::is_kanata_executable_name;
#[cfg(target_os = "macos")]
use super::{parse_kanata_args, DiscoveredKanata};
use std::path::Path;

fn split_shell_like(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(super) fn parse_ps_line(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let tokens = split_shell_like(trimmed);
    if let Some(first) = tokens.first() {
        if Path::new(first)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_kanata_executable_name)
        {
            return Some(tokens);
        }
    }

    // Handle unquoted absolute executable paths containing spaces in `ps` output
    // (e.g. `/Library/Application Support/kanata/kanata --port 5829`).
    if trimmed.starts_with('/') {
        if let Some(flag_idx) = trimmed.find(" -") {
            let exe = trimmed[..flag_idx].trim_end();
            if Path::new(exe)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_kanata_executable_name)
            {
                let mut parsed = vec![exe.to_string()];
                parsed.extend(split_shell_like(&trimmed[flag_idx + 1..]));
                return Some(parsed);
            }
        } else if Path::new(trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_kanata_executable_name)
        {
            return Some(vec![trimmed.to_string()]);
        }
    }

    None
}

#[cfg(target_os = "macos")]
pub(super) fn discover_os_instances() -> Vec<DiscoveredKanata> {
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-axo", "args="])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_line)
        .filter_map(|args| parse_kanata_args(&args, None))
        .collect()
}
