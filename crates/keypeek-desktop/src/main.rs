#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::Duration;

use keypeek_core::Heatmap;
use keypeek_presentation::FileSettingsStore;
use keypeek_protocol::{discover_devices, os_layout, scan_all_hid};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    os_layout::init();
    let settings_store = Arc::new(FileSettingsStore::default());
    let available_devices = discover_devices(scan_all_hid());

    let heatmap_path = keypeek_desktop::heatmap_file::default_heatmap_path();
    let heatmap = Arc::new(match heatmap_path.as_deref() {
        Some(path) => Heatmap::from_data(keypeek_desktop::heatmap_file::load_heatmap_file(path)),
        None => Heatmap::new(),
    });

    if let Some(path) = heatmap_path.clone() {
        let heatmap_for_saver = Arc::clone(&heatmap);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(60));
            keypeek_desktop::heatmap_file::flush_heatmap_if_dirty(&heatmap_for_saver, Some(&path));
        });
    }

    let result = keypeek_desktop::run(
        settings_store,
        available_devices,
        Arc::clone(&heatmap),
        heatmap_path.clone(),
    );
    keypeek_desktop::heatmap_file::flush_heatmap_if_dirty(&heatmap, heatmap_path.as_deref());
    result
}
