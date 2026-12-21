//! Presentation visual builders for [`LayoutKey`] and modifier representations.

use keypeek_core::{BorderStyle, KeycodeKind, Label, LayoutKey, Modifiers};

/// Pure layer-switch key: the target layer is the centered label and `border`
/// hints how the layer activates; there are no legend strips.
pub fn layer_switch_key(layer_id: u8, label: Label, border: BorderStyle) -> LayoutKey {
    LayoutKey {
        tap: label,
        kind: KeycodeKind::Modifier,
        layer_ref: Some(layer_id),
        border,
        ..Default::default()
    }
}

/// Layer-tap key: tapping produces `tap_key`, holding activates `layer_id`.
pub fn layer_tap_key(layer_id: u8, tap_key: LayoutKey, behavior: Option<Label>) -> LayoutKey {
    LayoutKey {
        tap: tap_key.tap,
        behavior,
        argument: tap_key.argument,
        shifted: tap_key.shifted,
        ralt: tap_key.ralt,
        ralt_shifted: tap_key.ralt_shifted,
        symbol: tap_key.symbol,
        kind: KeycodeKind::Modifier,
        layer_ref: Some(layer_id),
        border: BorderStyle::None,
        ..Default::default()
    }
}

/// Mod-tap / Hold-tap key: tapping produces `tap_key`, holding applies `hold_label`.
pub fn mod_tap_key(
    tap_key: LayoutKey,
    hold_label: Label,
    hold_mod_mask: Option<u16>,
    behavior: Option<Label>,
) -> LayoutKey {
    LayoutKey {
        tap: tap_key.tap,
        behavior,
        argument: Some(hold_label),
        shifted: tap_key.shifted,
        ralt: tap_key.ralt,
        ralt_shifted: tap_key.ralt_shifted,
        mod_mask: hold_mod_mask,
        symbol: tap_key.symbol,
        kind: KeycodeKind::Basic,
        layer_ref: None,
        border: BorderStyle::None,
    }
}

/// Tap-hold key without a dedicated style: tapping produces `tap_key`, and the bottom strip shows
/// what holding does.
pub fn tap_hold_key(tap_key: LayoutKey, hold_key: LayoutKey) -> LayoutKey {
    let action = match hold_key.symbol {
        Some(symbol) if hold_key.tap.is_empty() => Label::new(symbol),
        _ => hold_key.tap,
    };
    let hold_label = match hold_key.argument {
        Some(mods) => Label::new(format!("{}+{}", mods.full, action.full)),
        None => action,
    };
    LayoutKey {
        // The bottom strip is taken, so the tap's own modifiers move to the top one.
        behavior: tap_key.argument,
        argument: Some(hold_label),
        mod_mask: hold_key.mod_mask,
        kind: hold_key.kind,
        layer_ref: hold_key.layer_ref,
        ..tap_key
    }
}

/// One-shot modifier key: shows modifier glyphs as `tap` with an OSM behavior badge.
pub fn one_shot_mod_key(
    mod_label: Label,
    mod_mask: Option<u16>,
    behavior: Option<Label>,
) -> LayoutKey {
    LayoutKey {
        tap: mod_label,
        behavior,
        mod_mask,
        kind: KeycodeKind::Modifier,
        ..Default::default()
    }
}

/// Resolves a key pressed with modifiers.
///
/// If the modifiers are text-producing (Shift, RAlt / Level 3, Shift+RAlt,
/// or macOS Option) on Keyboard page 0x07, this resolves to the resulting flat
/// character without badges. Otherwise, it renders the base key with modifier glyphs.
pub fn mod_combo_key(
    page: u16,
    usage_id: u16,
    mods: Modifiers,
    base_key: Option<LayoutKey>,
) -> LayoutKey {
    let base_key = base_key.or_else(|| crate::hid_labels::hid_usage_to_layout_key(page, usage_id));

    if page == 0x07 {
        let alt_is_level3 = cfg!(target_os = "macos") || mods.right_alt;
        let has_ctrl = mods.ctrl || mods.right_ctrl;
        let has_gui = mods.gui || mods.right_gui;
        let has_shift = mods.shift || mods.right_shift;
        let has_alt = mods.alt || mods.right_alt;
        let text_modifier = if !has_ctrl && !has_gui {
            if has_shift && !has_alt {
                Some(crate::os_layout::Modifier::Shift)
            } else if has_alt && !has_shift && alt_is_level3 {
                Some(crate::os_layout::Modifier::RAlt)
            } else if has_shift && has_alt && alt_is_level3 {
                Some(crate::os_layout::Modifier::ShiftRAlt)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(m) = text_modifier {
            let resolved = crate::os_layout::resolve(usage_id, m)
                .or_else(|| match m {
                    crate::os_layout::Modifier::Shift => {
                        base_key.as_ref().and_then(|k| k.shifted.clone())
                    }
                    crate::os_layout::Modifier::RAlt => {
                        base_key.as_ref().and_then(|k| k.ralt.clone())
                    }
                    crate::os_layout::Modifier::ShiftRAlt => {
                        base_key.as_ref().and_then(|k| k.ralt_shifted.clone())
                    }
                    _ => None,
                })
                .filter(|t| !t.trim().is_empty() && !t.contains(char::is_control));

            if let Some(text) = resolved {
                return LayoutKey {
                    tap: Label::new(text),
                    ..Default::default()
                };
            }
        }
    }

    let (tap, symbol) = match base_key {
        Some(k) => (k.tap, k.symbol),
        None => (Label::new(format!("0x{:02X}", usage_id)), None),
    };

    LayoutKey {
        tap,
        argument: Some(mods.label()),
        symbol,
        kind: KeycodeKind::Modifier,
        ..Default::default()
    }
}
