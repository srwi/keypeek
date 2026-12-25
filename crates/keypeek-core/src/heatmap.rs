//! Per-keycode press heatmap domain logic, filtering, and tap-vs.-hold tracking.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::key_spec::{HidKey, KeySpec};

const fn is_pure_hid_modifier(key: HidKey) -> bool {
    key.page == 0x07 && (key.id >= 0xE0 && key.id <= 0xE7)
}

/// Returns `true` if `spec` is a dual-role action whose tap side can be tracked separately from hold.
pub fn is_dual_role_spec(spec: &KeySpec) -> bool {
    matches!(
        spec,
        KeySpec::ModTap { .. } | KeySpec::LayerTap { .. } | KeySpec::SpaceCadet(_)
    )
}

/// Normalizes a [`KeySpec`] into its canonical heatmap bucket, or returns `None` if the key
/// should be excluded from heatmap tracking (transparent/unbound slots, layer switches, and
/// pure modifier keys).
pub fn heatmap_target_spec(spec: &KeySpec) -> Option<KeySpec> {
    match spec {
        KeySpec::Transparent | KeySpec::None | KeySpec::Layer { .. } => None,
        KeySpec::KeyPress { key, .. } | KeySpec::KeyToggle { key, .. }
            if is_pure_hid_modifier(*key) =>
        {
            None
        }
        KeySpec::StickyKey { key: None, .. } => None,
        KeySpec::StickyKey { key: Some(key), .. } if is_pure_hid_modifier(*key) => None,
        KeySpec::ModTap {
            tap, tap_modifiers, ..
        }
        | KeySpec::LayerTap {
            tap, tap_modifiers, ..
        } => heatmap_target_spec(&KeySpec::KeyPress {
            key: *tap,
            modifiers: *tap_modifiers,
        }),
        KeySpec::SpaceCadet(sc) => Some(KeySpec::SpaceCadet(*sc)),
        other => Some(other.clone()),
    }
}

#[derive(Debug, Clone)]
struct ActivePress {
    bound_spec: KeySpec,
    other_key_pressed_while_held: bool,
    target_layer_activated: bool,
}

/// Pure state machine tracking active physical key presses to distinguish taps from holds
/// on dual-role keys (`ModTap`, `LayerTap`, `SpaceCadet`).
#[derive(Debug, Default)]
pub struct KeyPressTracker {
    active_presses: HashMap<(usize, usize), ActivePress>,
}

impl KeyPressTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_key_pressed(
        &mut self,
        row: usize,
        col: usize,
        bound_spec: Option<KeySpec>,
        active_layers: u32,
    ) {
        if self.active_presses.contains_key(&(row, col)) {
            return;
        }

        for press in self.active_presses.values_mut() {
            press.other_key_pressed_while_held = true;
        }

        if let Some(spec) = bound_spec {
            let target_layer_activated = match &spec {
                KeySpec::LayerTap { layer, .. } => 1u32
                    .checked_shl(*layer as u32)
                    .is_some_and(|mask| active_layers & mask != 0),
                _ => false,
            };

            self.active_presses.insert(
                (row, col),
                ActivePress {
                    bound_spec: spec,
                    other_key_pressed_while_held: false,
                    target_layer_activated,
                },
            );
        }
    }

    pub fn on_layers_changed(&mut self, active_layers: u32) {
        for press in self.active_presses.values_mut() {
            if let KeySpec::LayerTap { layer, .. } = press.bound_spec {
                if 1u32
                    .checked_shl(layer as u32)
                    .is_some_and(|mask| active_layers & mask != 0)
                {
                    press.target_layer_activated = true;
                }
            }
        }
    }

    pub fn on_key_released(&mut self, row: usize, col: usize) -> Option<KeySpec> {
        let press = self.active_presses.remove(&(row, col))?;

        match press.bound_spec {
            KeySpec::LayerTap {
                tap, tap_modifiers, ..
            } => {
                if press.target_layer_activated || press.other_key_pressed_while_held {
                    None
                } else {
                    heatmap_target_spec(&KeySpec::KeyPress {
                        key: tap,
                        modifiers: tap_modifiers,
                    })
                }
            }
            KeySpec::ModTap {
                tap, tap_modifiers, ..
            } => {
                if press.other_key_pressed_while_held {
                    None
                } else {
                    heatmap_target_spec(&KeySpec::KeyPress {
                        key: tap,
                        modifiers: tap_modifiers,
                    })
                }
            }
            KeySpec::SpaceCadet(sc) => {
                if press.other_key_pressed_while_held {
                    None
                } else {
                    Some(KeySpec::SpaceCadet(sc))
                }
            }
            other => heatmap_target_spec(&other),
        }
    }
}

/// Serializable entry pairing a normalized [`KeySpec`] with its recorded press count.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeatmapEntry {
    pub spec: KeySpec,
    pub count: u64,
}

/// Serializable snapshot of recorded per-keycode press counts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeatmapData {
    pub version: u32,
    pub entries: Vec<HeatmapEntry>,
}

impl Default for HeatmapData {
    fn default() -> Self {
        Self {
            version: 1,
            entries: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
struct HeatmapInner {
    counts: HashMap<KeySpec, u64>,
    total_presses: u64,
    max_count: u64,
}

/// Thread-safe aggregate storing per-keycode press counts.
pub struct Heatmap {
    inner: Mutex<HeatmapInner>,
    dirty: AtomicBool,
    flush_now: AtomicBool,
}

impl Default for Heatmap {
    fn default() -> Self {
        Self::new()
    }
}

impl Heatmap {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HeatmapInner::default()),
            dirty: AtomicBool::new(false),
            flush_now: AtomicBool::new(false),
        }
    }

    pub fn from_data(data: HeatmapData) -> Self {
        let mut counts = HashMap::new();
        for entry in data.entries {
            if entry.count == 0 {
                continue;
            }
            if let Some(target) = heatmap_target_spec(&entry.spec) {
                let slot = counts.entry(target).or_insert(0u64);
                *slot = slot.saturating_add(entry.count);
            }
        }

        let mut total_presses = 0u64;
        let mut max_count = 0u64;
        for &count in counts.values() {
            total_presses = total_presses.saturating_add(count);
            if count > max_count {
                max_count = count;
            }
        }

        Self {
            inner: Mutex::new(HeatmapInner {
                counts,
                total_presses,
                max_count,
            }),
            dirty: AtomicBool::new(false),
            flush_now: AtomicBool::new(false),
        }
    }

    pub fn to_data(&self) -> HeatmapData {
        let inner = self.inner.lock().unwrap();
        let entries = inner
            .counts
            .iter()
            .map(|(spec, &count)| HeatmapEntry {
                spec: spec.clone(),
                count,
            })
            .collect();
        HeatmapData {
            version: 1,
            entries,
        }
    }

    pub fn record(&self, spec: KeySpec) {
        let Some(target) = heatmap_target_spec(&spec) else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        let count = inner.counts.entry(target).or_insert(0);
        *count = count.saturating_add(1);
        let new_count = *count;
        inner.total_presses = inner.total_presses.saturating_add(1);
        if new_count > inner.max_count {
            inner.max_count = new_count;
        }
        drop(inner);
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub fn count_for(&self, spec: &KeySpec) -> Option<u64> {
        let target = heatmap_target_spec(spec)?;
        let inner = self.inner.lock().unwrap();
        Some(inner.counts.get(&target).copied().unwrap_or(0))
    }

    pub fn stats(&self) -> (u64, u64) {
        let inner = self.inner.lock().unwrap();
        (inner.total_presses, inner.max_count)
    }

    pub fn reset(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.counts.clear();
        inner.total_presses = 0;
        inner.max_count = 0;
        drop(inner);
        self.dirty.store(true, Ordering::Relaxed);
        self.flush_now.store(true, Ordering::Relaxed);
    }

    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }

    pub fn take_flush_now(&self) -> bool {
        self.flush_now.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_spec::{
        CustomBinding, CustomKind, CustomParam, LayerActivation, Modifiers, MouseAction,
        MouseButton, SpaceCadet,
    };

    fn plain_key(id: u16) -> KeySpec {
        KeySpec::KeyPress {
            key: HidKey::keyboard(id),
            modifiers: Modifiers::default(),
        }
    }

    #[test]
    fn heatmap_target_spec_filters_modifiers_layers_and_empty_slots() {
        assert_eq!(heatmap_target_spec(&KeySpec::Transparent), None);
        assert_eq!(heatmap_target_spec(&KeySpec::None), None);
        assert_eq!(
            heatmap_target_spec(&KeySpec::Layer {
                layer: 1,
                activation: LayerActivation::Momentary,
            }),
            None
        );
        assert_eq!(
            heatmap_target_spec(&KeySpec::Layer {
                layer: 2,
                activation: LayerActivation::Toggle,
            }),
            None
        );

        // Pure HID modifiers (0xE0..=0xE7) on page 0x07
        for usage in 0xE0..=0xE7 {
            assert_eq!(heatmap_target_spec(&plain_key(usage)), None);
            assert_eq!(
                heatmap_target_spec(&KeySpec::KeyToggle {
                    key: HidKey::keyboard(usage),
                    modifiers: Modifiers::default(),
                }),
                None
            );
            assert_eq!(
                heatmap_target_spec(&KeySpec::StickyKey {
                    key: Some(HidKey::keyboard(usage)),
                    modifiers: Modifiers::default(),
                }),
                None
            );
        }

        // Modifier-only StickyKey (OSM)
        assert_eq!(
            heatmap_target_spec(&KeySpec::StickyKey {
                key: None,
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
            }),
            None
        );

        // Non-modifier StickyKey is retained
        let sticky_a = KeySpec::StickyKey {
            key: Some(HidKey::keyboard(0x04)),
            modifiers: Modifiers::default(),
        };
        assert_eq!(heatmap_target_spec(&sticky_a), Some(sticky_a));

        // Consumer usage 0xE0 is NOT a keyboard modifier
        let consumer_e0 = KeySpec::KeyPress {
            key: HidKey::consumer(0xE0),
            modifiers: Modifiers::default(),
        };
        assert_eq!(heatmap_target_spec(&consumer_e0), Some(consumer_e0));
    }

    #[test]
    fn heatmap_target_spec_maps_dual_role_and_retains_actions() {
        let mod_tap = KeySpec::ModTap {
            hold: Modifiers {
                ctrl: true,
                ..Default::default()
            },
            tap: HidKey::keyboard(0x09), // F
            tap_modifiers: Modifiers::default(),
        };
        assert!(is_dual_role_spec(&mod_tap));
        assert_eq!(heatmap_target_spec(&mod_tap), Some(plain_key(0x09)));

        let layer_tap = KeySpec::LayerTap {
            layer: 1,
            tap: HidKey::keyboard(0x2C), // Space
            tap_modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
        };
        assert!(is_dual_role_spec(&layer_tap));
        assert_eq!(
            heatmap_target_spec(&layer_tap),
            Some(KeySpec::KeyPress {
                key: HidKey::keyboard(0x2C),
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
            })
        );

        let sc = KeySpec::SpaceCadet(SpaceCadet::LeftShiftOpenParen);
        assert!(is_dual_role_spec(&sc));
        assert_eq!(heatmap_target_spec(&sc), Some(sc));

        let ctrl_c = KeySpec::KeyPress {
            key: HidKey::keyboard(0x06),
            modifiers: Modifiers {
                ctrl: true,
                ..Default::default()
            },
        };
        assert!(!is_dual_role_spec(&ctrl_c));
        assert_eq!(heatmap_target_spec(&ctrl_c), Some(ctrl_c));
        assert_eq!(
            heatmap_target_spec(&KeySpec::CapsWord),
            Some(KeySpec::CapsWord)
        );
    }

    #[test]
    fn tracker_distinguishes_mod_tap_tap_vs_hold() {
        let mut tracker = KeyPressTracker::new();
        let mt_ctrl_f = KeySpec::ModTap {
            hold: Modifiers {
                ctrl: true,
                ..Default::default()
            },
            tap: HidKey::keyboard(0x09),
            tap_modifiers: Modifiers::default(),
        };
        let key_c = plain_key(0x06);

        // Tap MT(Ctrl, F) alone -> counts F
        tracker.on_key_pressed(0, 0, Some(mt_ctrl_f.clone()), 0);
        // Duplicate press while held is ignored
        tracker.on_key_pressed(0, 0, Some(mt_ctrl_f.clone()), 0);
        assert_eq!(tracker.on_key_released(0, 0), Some(plain_key(0x09)));

        // Hold MT(Ctrl, F) + press C -> only C counts
        tracker.on_key_pressed(0, 0, Some(mt_ctrl_f), 0);
        tracker.on_key_pressed(0, 1, Some(key_c.clone()), 0);
        assert_eq!(tracker.on_key_released(0, 1), Some(key_c));
        assert_eq!(tracker.on_key_released(0, 0), None);
    }

    #[test]
    fn tracker_distinguishes_layer_tap_tap_vs_hold() {
        let mut tracker = KeyPressTracker::new();
        let lt_space = KeySpec::LayerTap {
            layer: 1,
            tap: HidKey::keyboard(0x2C),
            tap_modifiers: Modifiers::default(),
        };

        // Tap LT(1, Space) alone without layer activating -> counts Space
        tracker.on_key_pressed(1, 0, Some(lt_space.clone()), 0);
        assert_eq!(tracker.on_key_released(1, 0), Some(plain_key(0x2C)));

        // Hold LT(1, Space) + layer 1 activates -> hold discarded even if no other key pressed
        tracker.on_key_pressed(1, 0, Some(lt_space), 0);
        tracker.on_layers_changed(1 << 1);
        assert_eq!(tracker.on_key_released(1, 0), None);
    }

    #[test]
    fn tracker_distinguishes_space_cadet_tap_vs_hold() {
        let mut tracker = KeyPressTracker::new();
        let sc = KeySpec::SpaceCadet(SpaceCadet::LeftShiftOpenParen);
        let key_a = plain_key(0x04);

        // Tap alone -> counts SpaceCadet
        tracker.on_key_pressed(0, 0, Some(sc.clone()), 0);
        assert_eq!(tracker.on_key_released(0, 0), Some(sc.clone()));

        // Held while pressing A -> counts A, discards SpaceCadet hold
        tracker.on_key_pressed(0, 0, Some(sc), 0);
        tracker.on_key_pressed(0, 1, Some(key_a.clone()), 0);
        assert_eq!(tracker.on_key_released(0, 1), Some(key_a));
        assert_eq!(tracker.on_key_released(0, 0), None);
    }

    #[test]
    fn heatmap_record_lookup_reset_and_dirty_flags() {
        let hm = Heatmap::new();
        assert!(!hm.take_dirty());
        assert!(!hm.take_flush_now());
        assert_eq!(hm.stats(), (0, 0));

        let a = plain_key(0x04);
        let b = plain_key(0x05);
        let lshift = plain_key(0xE1);

        assert_eq!(hm.count_for(&a), Some(0));
        assert_eq!(hm.count_for(&lshift), None);

        hm.record(lshift.clone());
        assert_eq!(hm.stats(), (0, 0));
        assert!(!hm.take_dirty());

        hm.record(a.clone());
        hm.record(a.clone());
        hm.record(b.clone());
        assert_eq!(hm.count_for(&a), Some(2));
        assert_eq!(hm.count_for(&b), Some(1));
        assert_eq!(hm.stats(), (3, 2));
        assert!(hm.take_dirty());
        assert!(!hm.take_dirty());
        assert!(!hm.take_flush_now());

        // ModTap tapping A reads the same bucket as plain A
        let mt_a = KeySpec::ModTap {
            hold: Modifiers {
                alt: true,
                ..Default::default()
            },
            tap: HidKey::keyboard(0x04),
            tap_modifiers: Modifiers::default(),
        };
        assert_eq!(hm.count_for(&mt_a), Some(2));

        hm.reset();
        assert_eq!(hm.stats(), (0, 0));
        assert_eq!(hm.count_for(&a), Some(0));
        assert!(hm.take_dirty());
        assert!(hm.take_flush_now());
        assert!(!hm.take_flush_now());
    }

    #[test]
    fn heatmap_data_json_roundtrip_and_filtering() {
        let original = HeatmapData {
            version: 1,
            entries: vec![
                HeatmapEntry {
                    spec: plain_key(0x04),
                    count: 15,
                },
                HeatmapEntry {
                    spec: KeySpec::SpaceCadet(SpaceCadet::RightShiftEnter),
                    count: 4,
                },
                HeatmapEntry {
                    spec: KeySpec::Mouse(MouseAction::Press(MouseButton::Left)),
                    count: 7,
                },
                HeatmapEntry {
                    spec: KeySpec::Custom(CustomBinding {
                        kind: CustomKind::Macro,
                        id: 3,
                        name: Some("M3".to_string()),
                        param1: Some(CustomParam::Number(42)),
                        param2: None,
                    }),
                    count: 2,
                },
                // Zero-count and excluded entries should be dropped on load
                HeatmapEntry {
                    spec: plain_key(0x05),
                    count: 0,
                },
                HeatmapEntry {
                    spec: plain_key(0xE0),
                    count: 99,
                },
            ],
        };

        let json = serde_json::to_string_pretty(&original).unwrap();
        let parsed: HeatmapData = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, original);

        let hm = Heatmap::from_data(parsed);
        assert_eq!(hm.stats(), (28, 15));
        assert_eq!(hm.count_for(&plain_key(0x04)), Some(15));
        assert_eq!(hm.count_for(&plain_key(0x05)), Some(0));
        assert_eq!(hm.count_for(&plain_key(0xE0)), None);
        assert_eq!(
            hm.count_for(&KeySpec::SpaceCadet(SpaceCadet::RightShiftEnter)),
            Some(4)
        );
        assert!(!hm.take_dirty());

        let reloaded = Heatmap::from_data(hm.to_data());
        assert_eq!(reloaded.stats(), (28, 15));
        assert_eq!(reloaded.count_for(&plain_key(0x04)), Some(15));
    }
}
