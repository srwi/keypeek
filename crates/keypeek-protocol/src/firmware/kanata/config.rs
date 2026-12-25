use super::codec::action_to_key_spec;
use super::geometry::{build_keyboard_definition, preset_os_codes};
use super::MAX_LAYERS;
use crate::protocols::DeviceError;
use kanata_keyberon::action::Action;
use kanata_parser::cfg::Cfg;
use kanata_parser::keys::OsCode;
#[cfg(test)]
use keypeek_core::KeySpec;
use keypeek_core::{KeyboardDefinition, KeymapSnapshot, LayerInfo};
use std::path::{Path, PathBuf};

pub(super) struct KanataConfig {
    pub definition: KeyboardDefinition,
    pub snapshot: KeymapSnapshot,
    pub layer_names: Vec<String>,
}

/// Explicit paths are authoritative. Otherwise try the cache and then OS defaults.
pub(super) fn resolve_and_parse_config(
    explicit_path: Option<&Path>,
    cache_file: Option<&Path>,
    server_layers: &[String],
    initial_layer: &str,
) -> Result<KanataConfig, DeviceError> {
    let parse = |path: &Path| -> Result<_, DeviceError> {
        let cfg = kanata_parser::cfg::new_from_file(path).map_err(|e| {
            DeviceError::Protocol(format!(
                "Failed to parse Kanata configuration '{}': {e}",
                path.display()
            ))
        })?;
        let parsed = parse_config(cfg)?;
        ensure_layers_match(&parsed.layer_names, server_layers, initial_layer)?;
        Ok(parsed)
    };

    if let Some(path) = explicit_path {
        let config = parse(path)?;
        if let Some(file) = cache_file {
            save_cached_config_path(file, path);
        }
        return Ok(config);
    }

    let cached = cache_file.and_then(load_cached_config_path);
    for path in cached.into_iter().chain(default_kanata_config_candidates()) {
        if path.is_file() {
            match parse(&path) {
                Ok(config) => return Ok(config),
                Err(e) => log::warn!("Skipping Kanata config '{}': {e}", path.display()),
            }
        }
    }
    Err(DeviceError::LayoutFileRequired)
}

fn ensure_layers_match(
    cfg_layers: &[String],
    server_layers: &[String],
    initial_layer: &str,
) -> Result<(), DeviceError> {
    if !cfg_layers.iter().any(|name| name == initial_layer) {
        return Err(DeviceError::Protocol(format!(
            "Kanata reports active layer '{initial_layer}', which is missing from the selected configuration"
        )));
    }
    if !server_layers.is_empty() && cfg_layers != server_layers {
        return Err(DeviceError::Protocol(format!(
            "Selected Kanata configuration defines layers [{}], but the running Kanata server reports [{}]",
            cfg_layers.join(", "),
            server_layers.join(", ")
        )));
    }
    Ok(())
}

pub(super) fn cached_config_file(address: std::net::SocketAddr) -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "srwi", "KeyPeek").map(|dirs| {
        dirs.cache_dir()
            .join(format!("{}_config_path.txt", super::endpoint_id(address)))
    })
}

fn load_cached_config_path(file: &Path) -> Option<PathBuf> {
    let content = std::fs::read_to_string(file).ok()?;
    Some(PathBuf::from(content.trim()))
}

fn save_cached_config_path(file: &Path, path: &Path) {
    if let (Some(parent), Some(path)) = (file.parent(), path.to_str()) {
        let _ = std::fs::create_dir_all(parent);
        let _ = std::fs::write(file, path);
    }
}

fn default_kanata_config_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    candidates.push(PathBuf::from("kanata.kbd"));

    if let Some(base) = directories::BaseDirs::new() {
        let standard = base.config_dir().join("kanata").join("kanata.kbd");
        if !candidates.contains(&standard) {
            candidates.push(standard);
        }
        #[cfg(target_os = "linux")]
        {
            let home_fallback = base
                .home_dir()
                .join(".config")
                .join("kanata")
                .join("kanata.kbd");
            if !candidates.contains(&home_fallback) {
                candidates.push(home_fallback);
            }
        }
    }

    candidates
}

pub(super) fn parse_config(config: Cfg) -> Result<KanataConfig, DeviceError> {
    let layer_names: Vec<String> = config
        .layer_info
        .iter()
        .map(|layer| layer.name.clone())
        .collect();
    if layer_names.is_empty() {
        return Err(DeviceError::Protocol(
            "Kanata configuration does not define any layers".to_string(),
        ));
    }
    if layer_names.len() > MAX_LAYERS {
        return Err(DeviceError::Unsupported(format!(
            "Kanata configuration defines {} layers; KeyPeek supports at most {MAX_LAYERS}",
            layer_names.len()
        )));
    }

    let layout = config.layout.b();
    let layout_layers = layout.layers;
    if layout_layers.len() < layer_names.len() {
        return Err(DeviceError::Protocol(format!(
            "Kanata parser returned {} keymap layers for {} layer definitions",
            layout_layers.len(),
            layer_names.len()
        )));
    }

    // Dense 1 × N column table: all preset keys plus any extra mapped Kanata keys.
    let mut ordered_codes = preset_os_codes();
    let mut extra_mapped: Vec<OsCode> = config
        .mapped_keys
        .iter()
        .copied()
        .filter(|code| !ordered_codes.contains(code))
        .collect();
    extra_mapped.sort_by_key(|code| usize::from(*code));
    ordered_codes.extend(extra_mapped);

    let definition = build_keyboard_definition(&ordered_codes);
    let cols = ordered_codes.len();

    let mut actions = vec![vec![vec![None; cols]; 1]; layer_names.len()];
    for (layer_index, layer_actions) in actions.iter_mut().enumerate() {
        let key_actions = &layout_layers[layer_index][0];
        for (col, &os_code) in ordered_codes.iter().enumerate() {
            let action = key_actions
                .get(usize::from(os_code))
                .filter(|_| config.mapped_keys.contains(&os_code))
                .copied()
                .unwrap_or(Action::Trans);
            layer_actions[0][col] = Some(action_to_key_spec(action, layer_index, os_code));
        }
    }

    let snapshot = KeymapSnapshot {
        layers: layer_names
            .iter()
            .enumerate()
            .map(|(index, name)| LayerInfo {
                id: index as u32,
                name: Some(name.clone()),
            })
            .collect(),
        actions,
    };

    Ok(KanataConfig {
        definition,
        snapshot,
        layer_names,
    })
}

#[cfg(test)]
pub(super) fn action_for(
    snapshot: &KeymapSnapshot,
    layer: usize,
    os_code: OsCode,
) -> Option<&KeySpec> {
    let col = preset_os_codes().iter().position(|&c| c == os_code)?;
    snapshot.actions.get(layer)?.first()?.get(col)?.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use keypeek_core::{HidKey, LayerActivation, Modifiers};

    #[test]
    fn pok3r_config_decodes_layers_and_unmapped_tkl_passthrough() {
        let source = r#"
            (defcfg process-unmapped-keys no)
            (defalias mofn (layer-toggle function))
            (defsrc
              grv  1   2   3   4   5   6   7   8   9   0   -   =   bspc
              tab  q   w   e   r   t   y   u   i   o   p   [   ]   \
              caps a   s   d   f   g   h   j   k   l   ;   '   ret
              lsft z   x   c   v   b   n   m   ,   .   /   rsft
              lctl lmet lalt           spc           ralt rmet cmp  rctl
            )
            (deflayer default
              grv  1   2   3   4   5   6   7   8   9   0   -   =   bspc
              tab  q   w   e   r   t   y   u   i   o   p   [   ]   \
              @mofn a   s   d   f   g   h   j   k   l   ;   '   ret
              lsft z   x   c   v   b   n   m   ,   .   /   rsft
              lctl lmet lalt           spc           ralt rmet cmp  rctl
            )
            (deflayer function
              grv  f1  f2  f3  f4  f5  f6  f7  f8  f9  f10 f11 f12 del
              tab  q   w   e   r   t   y    pgup up pgdn p   [   ]   \
              caps a   s   d   f   g   home left down rght ;   '   ret
              lsft z   x   c   v   b   end  m   ,   .   /   rsft
              lctl lmet lalt           spc           ralt rmet cmp  rctl
            )
        "#;
        let cfg = kanata_parser::cfg::new_from_str(source, std::iter::empty().collect()).unwrap();
        let KanataConfig {
            definition,
            snapshot,
            layer_names: names,
        } = parse_config(cfg).unwrap();

        assert_eq!(names, ["default", "function"]);
        assert_eq!(definition.layouts.len(), 8);
        assert_eq!(definition.layouts[0].name, "ANSI 60%");
        assert!(definition.cols < 120, "expected dense matrix");

        // CapsLock on base layer activates layer 1 momentarily
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_CAPSLOCK),
            Some(&KeySpec::Layer {
                layer: 1,
                activation: LayerActivation::Momentary,
            })
        );

        // 'i' on function layer is Up arrow (HID 0x52)
        assert_eq!(
            action_for(&snapshot, 1, OsCode::KEY_I),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x52),
                modifiers: Modifiers::default(),
            })
        );

        // Unmapped F1 key in TKL preset passes through on Layer 0 and is Transparent on Layer 1
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_F1),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x3A),
                modifiers: Modifiers::default(),
            })
        );
        assert_eq!(
            action_for(&snapshot, 1, OsCode::KEY_F1),
            Some(&KeySpec::Transparent)
        );
    }

    #[test]
    fn transparent_on_base_layer_resolves_to_passthrough_key() {
        let source = r#"
            (defsrc a b)
            (deflayer base _ b)
            (deflayer nav _ _)
        "#;
        let cfg = kanata_parser::cfg::new_from_str(source, std::iter::empty().collect()).unwrap();
        let snapshot = parse_config(cfg).unwrap().snapshot;

        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_A),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x04),
                modifiers: Modifiers::default(),
            })
        );
        assert_eq!(
            action_for(&snapshot, 1, OsCode::KEY_A),
            Some(&KeySpec::Transparent)
        );
    }
}
