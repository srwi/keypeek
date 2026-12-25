//! Atomic JSON file persistence for per-keycode heatmap data on desktop.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use directories::ProjectDirs;
use keypeek_core::{Heatmap, HeatmapData};

static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Returns the default `heatmap.json` path in the KeyPeek configuration directory.
pub fn default_heatmap_path() -> Option<PathBuf> {
    ProjectDirs::from("dev", "srwi", "KeyPeek").map(|d| d.config_dir().join("heatmap.json"))
}

/// Loads heatmap data from `path`, falling back to empty [`HeatmapData`] if missing or corrupt.
pub fn load_heatmap_file(path: &Path) -> HeatmapData {
    let Ok(bytes) = fs::read(path) else {
        return HeatmapData::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Atomically saves `data` to `path` via a sibling `.tmp` file and `fs::rename`.
pub fn save_heatmap_file(path: &Path, data: &HeatmapData) -> Result<(), String> {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create heatmap directory: {e}"))?;
    }

    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);

    let json = serde_json::to_vec_pretty(data)
        .map_err(|e| format!("Failed to serialize heatmap data: {e}"))?;
    fs::write(&tmp_path, json)
        .map_err(|e| format!("Failed to write temporary heatmap file: {e}"))?;
    fs::rename(&tmp_path, path)
        .map_err(|e| format!("Failed to replace heatmap file: {e}"))?;
    Ok(())
}

/// Flushes `heatmap` to `path` only if its dirty flag is set.
pub fn flush_heatmap_if_dirty(heatmap: &Heatmap, path: Option<&Path>) {
    let Some(path) = path else {
        return;
    };
    if heatmap.take_dirty() {
        if let Err(e) = save_heatmap_file(path, &heatmap.to_data()) {
            eprintln!("KeyPeek: {e}");
        }
    }
}

/// Unconditionally flushes `heatmap` to `path` and clears its dirty flag.
pub fn flush_heatmap_now(heatmap: &Heatmap, path: Option<&Path>) {
    let Some(path) = path else {
        return;
    };
    let _ = heatmap.take_dirty();
    if let Err(e) = save_heatmap_file(path, &heatmap.to_data()) {
        eprintln!("KeyPeek: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keypeek_core::{HeatmapEntry, HidKey, KeySpec, Modifiers};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_test_dir(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "keypeek_heatmap_file_{label}_{}_{}",
            std::process::id(),
            id
        ))
    }

    #[test]
    fn roundtrip_and_overwrite_atomically() {
        let dir = temp_test_dir("roundtrip");
        let path = dir.join("nested").join("heatmap.json");

        let data1 = HeatmapData {
            version: 1,
            entries: vec![HeatmapEntry {
                spec: KeySpec::KeyPress {
                    key: HidKey::keyboard(0x04),
                    modifiers: Modifiers::default(),
                },
                count: 42,
            }],
        };

        save_heatmap_file(&path, &data1).expect("first save should succeed");
        assert!(path.is_file());
        assert_eq!(load_heatmap_file(&path), data1);

        let data2 = HeatmapData {
            version: 1,
            entries: vec![HeatmapEntry {
                spec: KeySpec::KeyPress {
                    key: HidKey::keyboard(0x2C),
                    modifiers: Modifiers::default(),
                },
                count: 100,
            }],
        };
        save_heatmap_file(&path, &data2).expect("overwrite save should succeed");
        assert_eq!(load_heatmap_file(&path), data2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_and_corrupt_files_fall_back_to_default() {
        let dir = temp_test_dir("fallback");
        let missing = dir.join("does_not_exist.json");
        assert_eq!(load_heatmap_file(&missing), HeatmapData::default());

        fs::create_dir_all(&dir).unwrap();
        let corrupt = dir.join("corrupt.json");
        fs::write(&corrupt, b"{ not valid json").unwrap();
        assert_eq!(load_heatmap_file(&corrupt), HeatmapData::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
