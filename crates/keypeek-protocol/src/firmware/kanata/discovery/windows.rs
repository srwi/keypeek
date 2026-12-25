use super::{is_kanata_executable_name, normalize_address, DiscoveredKanata};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

fn find_kanata_pids() -> HashSet<u32> {
    let mut pids = HashSet::new();
    let self_pid = std::process::id();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return pids;
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            if entry.th32ProcessID != self_pid {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if is_kanata_executable_name(&exe_name) {
                    pids.insert(entry.th32ProcessID);
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }

    let _ = unsafe { CloseHandle(snapshot) };
    pids
}

fn fetch_tcp_table_buffer(af: u32) -> Option<Vec<u32>> {
    let mut size: u32 = 0;
    let first =
        unsafe { GetExtendedTcpTable(None, &mut size, false, af, TCP_TABLE_OWNER_PID_LISTENER, 0) };
    if first != ERROR_INSUFFICIENT_BUFFER.0 && first != NO_ERROR.0 {
        return None;
    }
    if size == 0 {
        return None;
    }

    for _ in 0..3 {
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let res = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                af,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if res == NO_ERROR.0 {
            return Some(buf);
        }
        if res != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
    }
    None
}

pub(super) fn discover_os_instances() -> Vec<DiscoveredKanata> {
    let pids = find_kanata_pids();
    if pids.is_empty() {
        return Vec::new();
    }

    let mut found = Vec::new();
    let mut add_listener = |pid, ip: IpAddr, port: u32| {
        if pids.contains(&pid) {
            if let Some(address) = normalize_address(SocketAddr::new(ip, u16::from_be(port as u16)))
            {
                found.push(DiscoveredKanata {
                    address: Some(address),
                    config_path: None,
                });
            }
        }
    };

    if let Some(buf) = fetch_tcp_table_buffer(AF_INET.0 as u32) {
        const _: () = assert!(std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table) == 4);
        // SAFETY: IPv4 rows contain only integers and follow the DWORD count.
        for row in unsafe { tcp_rows::<MIB_TCPROW_OWNER_PID>(&buf) } {
            add_listener(
                row.dwOwningPid,
                Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).into(),
                row.dwLocalPort,
            );
        }
    }
    if let Some(buf) = fetch_tcp_table_buffer(AF_INET6.0 as u32) {
        const _: () = assert!(std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table) == 4);
        // SAFETY: IPv6 rows contain only integers and follow the DWORD count.
        for row in unsafe { tcp_rows::<MIB_TCP6ROW_OWNER_PID>(&buf) } {
            add_listener(
                row.dwOwningPid,
                Ipv6Addr::from(row.ucLocalAddr).into(),
                row.dwLocalPort,
            );
        }
    }
    if found.is_empty() {
        found.push(DiscoveredKanata {
            address: None,
            config_path: None,
        });
    }
    found
}

/// # Safety
/// T must be the table's row type with all bit patterns valid.
unsafe fn tcp_rows<T>(buf: &[u32]) -> &[T] {
    let Some((&count, data)) = buf.split_first() else {
        return &[];
    };
    // SAFETY: the caller guarantees that the bytes are valid T values.
    let (prefix, rows, _) = unsafe { data.align_to::<T>() };
    if !prefix.is_empty() {
        return &[];
    }
    rows.get(..count as usize).unwrap_or_default()
}

#[test]
fn tcp_table_rejects_truncated_rows() {
    // SAFETY: IPv4 rows contain only integers.
    unsafe {
        assert!(tcp_rows::<MIB_TCPROW_OWNER_PID>(&[1, 0]).is_empty());
        assert_eq!(
            tcp_rows::<MIB_TCPROW_OWNER_PID>(&[1, 0, 0, 0, 0, 0, 0]).len(),
            1
        );
    }
}
