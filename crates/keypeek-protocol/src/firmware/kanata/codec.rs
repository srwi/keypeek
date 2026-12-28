use super::MAX_LAYERS;
use kanata_keyberon::action::Action;
use kanata_keyberon::key_code::KeyCode;
use kanata_parser::custom_action::{Btn, CustomAction, MWheelDirection, MoveDirection};
use kanata_parser::keys::OsCode;
use keypeek_core::{
    BacklightAction, CustomBinding, CustomKind, CustomParam, HidKey, KeySpec, LayerActivation,
    LightingAction, Modifiers, MouseAction, MouseButton,
};

/// Converts a physical [`OsCode`] into its standard passthrough [`KeySpec`].
fn oscode_passthrough_spec(os_code: OsCode) -> KeySpec {
    keycode_to_key_spec(KeyCode::from(os_code))
}

/// Converts a Kanata [`Action`] at `(layer_index, os_code)` into a normalized [`KeySpec`].
pub(super) fn action_to_key_spec<'a>(
    action: Action<'a, &'a CustomAction>,
    layer_index: usize,
    os_code: OsCode,
) -> KeySpec {
    match action {
        Action::NoOp => KeySpec::None,
        Action::Trans => {
            if layer_index == 0 {
                oscode_passthrough_spec(os_code)
            } else {
                KeySpec::Transparent
            }
        }
        Action::Src => oscode_passthrough_spec(os_code),
        Action::KeyCode(kc) => keycode_to_key_spec(kc),
        Action::MultipleKeyCodes(keys) => keycodes_to_key_spec(keys),
        Action::MultipleActions(actions) => {
            multiple_actions_to_key_spec(actions, layer_index, os_code)
        }
        Action::Layer(layer) if layer < MAX_LAYERS => KeySpec::Layer {
            layer: layer as u8,
            activation: LayerActivation::Momentary,
        },
        Action::DefaultLayer(layer) if layer < MAX_LAYERS => KeySpec::Layer {
            layer: layer as u8,
            activation: LayerActivation::Default,
        },
        Action::HoldTap(ht) => hold_tap_to_key_spec(ht.hold, ht.tap, os_code),
        Action::OneShot(os) => one_shot_to_key_spec(*os.action, os_code),
        Action::Roll(roll) => action_to_key_spec(*roll.action, layer_index, os_code),
        Action::Repeat => KeySpec::KeyRepeat,
        Action::TapDance(td) => tap_dance_to_key_spec(td.actions, os_code),
        Action::Chords(_) => named_custom(CustomKind::User, "Chord"),
        Action::Fork(_) => named_custom(CustomKind::User, "Fork"),
        Action::Switch(_) => named_custom(CustomKind::User, "Switch"),
        Action::Sequence { .. } | Action::RepeatableSequence { .. } => {
            named_custom(CustomKind::Macro, "Macro")
        }
        Action::CancelSequences => named_custom(CustomKind::User, "Cancel"),
        Action::ReleaseState(_) => named_custom(CustomKind::User, "Release"),
        Action::OneShotIgnoreEventsTicks(_) => named_custom(CustomKind::User, "OneShot"),
        Action::Custom(custom) => custom_action_to_key_spec(custom),
        _ => named_custom(CustomKind::Raw, "Custom"),
    }
}

fn custom_action_to_key_spec(custom: &CustomAction) -> KeySpec {
    match custom {
        CustomAction::MoveMouse {
            direction,
            distance,
            ..
        } => mouse_move_spec(*direction, *distance),
        CustomAction::MoveMouseAccel {
            direction,
            max_distance,
            ..
        } => mouse_move_spec(*direction, *max_distance),
        CustomAction::MWheel {
            direction,
            distance,
            ..
        } => mouse_scroll_spec(*direction, *distance),
        CustomAction::MWheelNotch { direction } => mouse_scroll_spec(*direction, 1),
        CustomAction::Mouse(button) | CustomAction::MouseTap(button) => {
            KeySpec::Mouse(MouseAction::Press(mouse_button(*button)))
        }
        CustomAction::CapsWord(_) => KeySpec::CapsWord,
        CustomAction::Repeat => KeySpec::KeyRepeat,
        CustomAction::Unmodded { keys, .. } | CustomAction::Unshifted { keys } => {
            keycodes_to_key_spec(keys)
        }
        CustomAction::Unicode(ch) => named_custom(CustomKind::User, ch.to_string()),
        CustomAction::LiveReload
        | CustomAction::LiveReloadNext
        | CustomAction::LiveReloadPrev
        | CustomAction::LiveReloadNum(_)
        | CustomAction::LiveReloadFile(_) => named_custom(CustomKind::User, "Reload"),
        CustomAction::Cmd(_) | CustomAction::CmdLog(..) | CustomAction::CmdOutputKeys(_) => {
            named_custom(CustomKind::User, "Cmd")
        }
        CustomAction::DynamicMacroRecord(_) => named_custom(CustomKind::Macro, "Rec"),
        CustomAction::DynamicMacroRecordStop(_) => named_custom(CustomKind::Macro, "Stop"),
        CustomAction::DynamicMacroPlay(_) => named_custom(CustomKind::Macro, "Play"),
        CustomAction::SequenceLeader(..) => named_custom(CustomKind::User, "Leader"),
        CustomAction::SequenceCancel => named_custom(CustomKind::User, "Cancel"),
        _ => named_custom(CustomKind::User, "Custom"),
    }
}

fn hold_tap_to_key_spec<'a>(
    hold: Action<'a, &'a CustomAction>,
    tap: Action<'a, &'a CustomAction>,
    os_code: OsCode,
) -> KeySpec {
    let tap_key = extract_tap_key(tap, os_code);

    // 1. Mod-tap: hold is pure modifier(s) and tap is a key (+ optional modifiers)
    if let (Some(hold_mods), Some((tap_hid, tap_mods))) = (extract_pure_modifiers(hold), tap_key) {
        if !hold_mods.is_empty() {
            return KeySpec::ModTap {
                hold: hold_mods,
                tap: tap_hid,
                tap_modifiers: tap_mods,
            };
        }
    }

    // 2. Layer-tap: hold activates a layer and tap is a key (+ optional modifiers)
    if let (Some(layer), Some((tap_hid, tap_mods))) = (extract_layer(hold), tap_key) {
        return KeySpec::LayerTap {
            layer,
            tap: tap_hid,
            tap_modifiers: tap_mods,
        };
    }

    // 3. General dual-key hold-tap: hold key + tap key
    if let (Some((hold_hid, _)), Some((tap_hid, _))) = (extract_tap_key(hold, os_code), tap_key) {
        return KeySpec::Custom(CustomBinding {
            kind: CustomKind::User,
            id: 0,
            name: Some("HT".to_string()),
            param1: Some(CustomParam::Key(hold_hid)),
            param2: Some(CustomParam::Key(tap_hid)),
        });
    }

    // 4. Fallback with whichever side is representable
    if let Some(layer) = extract_layer(hold) {
        return KeySpec::Custom(CustomBinding {
            kind: CustomKind::User,
            id: 0,
            name: Some("HT".to_string()),
            param1: Some(CustomParam::Layer(layer)),
            param2: None,
        });
    }
    if let Some((tap_hid, _)) = tap_key {
        return KeySpec::Custom(CustomBinding {
            kind: CustomKind::User,
            id: 0,
            name: Some("HT".to_string()),
            param1: Some(CustomParam::Key(tap_hid)),
            param2: None,
        });
    }

    named_custom(CustomKind::User, "HT")
}

fn one_shot_to_key_spec<'a>(action: Action<'a, &'a CustomAction>, os_code: OsCode) -> KeySpec {
    if let Some(layer) = extract_layer(action) {
        return KeySpec::Layer {
            layer,
            activation: LayerActivation::Sticky,
        };
    }
    if let Some(mods) = extract_pure_modifiers(action) {
        if !mods.is_empty() {
            return KeySpec::StickyKey {
                key: None,
                modifiers: mods,
            };
        }
    }
    if let Some((key, modifiers)) = extract_tap_key(action, os_code) {
        return KeySpec::StickyKey {
            key: Some(key),
            modifiers,
        };
    }
    named_custom(CustomKind::User, "OneShot")
}

fn multiple_actions_to_key_spec<'a>(
    actions: &'a [Action<'a, &'a CustomAction>],
    layer_index: usize,
    os_code: OsCode,
) -> KeySpec {
    // Check for Layer + Modifier(s) pattern (Kanata's equivalent of QMK LM(layer, mod)).
    let mut layer_target = None;
    let mut mods = Modifiers::default();
    let mut only_layer_and_mods = !actions.is_empty();
    for action in actions {
        match action {
            Action::Layer(l) if *l < MAX_LAYERS && layer_target.is_none() => {
                layer_target = Some(*l as u8);
            }
            other => {
                if let Some(m) = extract_pure_modifiers(*other) {
                    mods = merge_modifiers(mods, m);
                } else {
                    only_layer_and_mods = false;
                    break;
                }
            }
        }
    }
    if only_layer_and_mods {
        if let Some(layer) = layer_target {
            return KeySpec::Layer {
                layer,
                activation: if mods.is_empty() {
                    LayerActivation::Momentary
                } else {
                    LayerActivation::LayerMod(mods)
                },
            };
        }
    }

    // Filter out auxiliary side-effect actions (push-msg, fake-key, delay, no-op)
    // so patterns like `(multi (push-msg ...) a)` still render as `A`.
    let primary: Vec<Action<'a, &'a CustomAction>> = actions
        .iter()
        .copied()
        .filter(|a| !is_auxiliary_action(*a))
        .collect();
    if primary.len() == 1 {
        return action_to_key_spec(primary[0], layer_index, os_code);
    }

    named_custom(CustomKind::User, "Multi")
}

fn is_auxiliary_action(action: Action<'_, &CustomAction>) -> bool {
    matches!(
        action,
        Action::NoOp
            | Action::Custom(
                CustomAction::PushMessage(_)
                    | CustomAction::Delay(_)
                    | CustomAction::DelayOnRelease(_)
                    | CustomAction::FakeKey { .. }
                    | CustomAction::FakeKeyOnRelease { .. }
                    | CustomAction::FakeKeyOnIdle(_)
                    | CustomAction::FakeKeyOnPhysicalIdle(_)
                    | CustomAction::FakeKeyHoldForDuration(_)
                    | CustomAction::FakeKeyReleaseAll
            )
    )
}

fn tap_dance_to_key_spec<'a>(
    actions: &'a [&'a Action<'a, &'a CustomAction>],
    os_code: OsCode,
) -> KeySpec {
    if let Some(first) = actions.first() {
        if let Some((hid, _)) = extract_tap_key(**first, os_code) {
            return KeySpec::Custom(CustomBinding {
                kind: CustomKind::TapDance,
                id: 0,
                name: Some("TD".to_string()),
                param1: Some(CustomParam::Key(hid)),
                param2: None,
            });
        }
        if let Some(layer) = extract_layer(**first) {
            return KeySpec::Custom(CustomBinding {
                kind: CustomKind::TapDance,
                id: 0,
                name: Some("TD".to_string()),
                param1: Some(CustomParam::Layer(layer)),
                param2: None,
            });
        }
    }
    named_custom(CustomKind::TapDance, "TD")
}

fn extract_layer(action: Action<'_, &CustomAction>) -> Option<u8> {
    match action {
        Action::Layer(l) if l < MAX_LAYERS => Some(l as u8),
        Action::Roll(roll) => extract_layer(*roll.action),
        Action::MultipleActions(actions) => actions.iter().find_map(|a| extract_layer(*a)),
        _ => None,
    }
}

fn extract_pure_modifiers(action: Action<'_, &CustomAction>) -> Option<Modifiers> {
    match action {
        Action::KeyCode(kc) => keycode_to_modifier(kc),
        Action::MultipleKeyCodes(keys) if !keys.is_empty() => {
            let mut mods = Modifiers::default();
            for &kc in *keys {
                let m = keycode_to_modifier(kc)?;
                mods = merge_modifiers(mods, m);
            }
            Some(mods)
        }
        Action::OneShot(os) => extract_pure_modifiers(*os.action),
        Action::Roll(roll) => extract_pure_modifiers(*roll.action),
        _ => None,
    }
}

fn extract_tap_key(
    action: Action<'_, &CustomAction>,
    os_code: OsCode,
) -> Option<(HidKey, Modifiers)> {
    match action {
        Action::KeyCode(kc) => keycode_to_hid(kc).map(|hid| (hid, Modifiers::default())),
        Action::MultipleKeyCodes(keys) => split_keycodes(keys),
        Action::Trans | Action::Src => {
            keycode_to_hid(KeyCode::from(os_code)).map(|hid| (hid, Modifiers::default()))
        }
        Action::Roll(roll) => extract_tap_key(*roll.action, os_code),
        Action::Custom(CustomAction::Unmodded { keys, .. } | CustomAction::Unshifted { keys }) => {
            split_keycodes(keys)
        }
        _ => None,
    }
}

fn split_keycodes(keys: &[KeyCode]) -> Option<(HidKey, Modifiers)> {
    if keys.is_empty() {
        return None;
    }

    let mut mods = Modifiers::default();
    let mut non_mods = Vec::new();
    for &kc in keys {
        if let Some(m) = keycode_to_modifier(kc) {
            mods = merge_modifiers(mods, m);
        } else {
            non_mods.push(kc);
        }
    }

    if non_mods.len() == 1 {
        let hid = keycode_to_hid(non_mods[0])?;
        return Some((hid, mods));
    }

    if non_mods.is_empty() {
        if keys.len() == 1 {
            return keycode_to_hid(keys[0]).map(|hid| (hid, Modifiers::default()));
        }
        // Multi-modifier combo (e.g. Hyper = LCtrl+LShift+LAlt+LGui)
        let last = *keys.last()?;
        let last_hid = keycode_to_hid(last)?;
        let mut remaining_mods = Modifiers::default();
        for &kc in &keys[..keys.len() - 1] {
            if let Some(m) = keycode_to_modifier(kc) {
                remaining_mods = merge_modifiers(remaining_mods, m);
            }
        }
        return Some((last_hid, remaining_mods));
    }

    None
}

fn keycodes_to_key_spec(keys: &[KeyCode]) -> KeySpec {
    if let Some((key, modifiers)) = split_keycodes(keys) {
        return KeySpec::KeyPress { key, modifiers };
    }
    let label = keys
        .iter()
        .map(|k| format!("{k:?}"))
        .collect::<Vec<_>>()
        .join("+");
    named_custom(CustomKind::Raw, label)
}

fn keycode_to_key_spec(kc: KeyCode) -> KeySpec {
    match kc {
        KeyCode::ErrorUndefined | KeyCode::No => KeySpec::None,
        KeyCode::KbdIllumUp => KeySpec::Lighting(LightingAction::Backlight(BacklightAction::Inc)),
        KeyCode::KbdIllumDown => KeySpec::Lighting(LightingAction::Backlight(BacklightAction::Dec)),
        _ => match keycode_to_hid(kc) {
            Some(key) => KeySpec::KeyPress {
                key,
                modifiers: Modifiers::default(),
            },
            None => named_custom(CustomKind::Raw, format!("{kc:?}")),
        },
    }
}

fn merge_modifiers(a: Modifiers, b: Modifiers) -> Modifiers {
    Modifiers::from_hid_mask(a.to_hid_mask() | b.to_hid_mask())
}

fn named_custom(kind: CustomKind, name: impl Into<String>) -> KeySpec {
    KeySpec::Custom(CustomBinding {
        kind,
        id: 0,
        name: Some(name.into()),
        param1: None,
        param2: None,
    })
}

fn keycode_to_modifier(kc: KeyCode) -> Option<Modifiers> {
    let mut m = Modifiers::default();
    match kc {
        KeyCode::LCtrl => m.ctrl = true,
        KeyCode::LShift => m.shift = true,
        KeyCode::LAlt => m.alt = true,
        KeyCode::LGui => m.gui = true,
        KeyCode::RCtrl => m.right_ctrl = true,
        KeyCode::RShift => m.right_shift = true,
        KeyCode::RAlt => m.right_alt = true,
        KeyCode::RGui => m.right_gui = true,
        _ => return None,
    }
    Some(m)
}

/// Maps a [`kanata_keyberon::key_code::KeyCode`] to its standard USB HID [`HidKey`].
pub(super) fn keycode_to_hid(kc: KeyCode) -> Option<HidKey> {
    use KeyCode::*;

    let hid = match kc {
        // Letters (Page 0x07, 0x04..=0x1D)
        A => HidKey::keyboard(0x04),
        B => HidKey::keyboard(0x05),
        C => HidKey::keyboard(0x06),
        D => HidKey::keyboard(0x07),
        E => HidKey::keyboard(0x08),
        F => HidKey::keyboard(0x09),
        G => HidKey::keyboard(0x0A),
        H => HidKey::keyboard(0x0B),
        I => HidKey::keyboard(0x0C),
        J => HidKey::keyboard(0x0D),
        K => HidKey::keyboard(0x0E),
        L => HidKey::keyboard(0x0F),
        M => HidKey::keyboard(0x10),
        N => HidKey::keyboard(0x11),
        O => HidKey::keyboard(0x12),
        P => HidKey::keyboard(0x13),
        Q => HidKey::keyboard(0x14),
        R => HidKey::keyboard(0x15),
        S => HidKey::keyboard(0x16),
        T => HidKey::keyboard(0x17),
        U => HidKey::keyboard(0x18),
        V => HidKey::keyboard(0x19),
        W => HidKey::keyboard(0x1A),
        X => HidKey::keyboard(0x1B),
        Y => HidKey::keyboard(0x1C),
        Z => HidKey::keyboard(0x1D),

        // Digits (0x1E..=0x27)
        Kb1 => HidKey::keyboard(0x1E),
        Kb2 => HidKey::keyboard(0x1F),
        Kb3 => HidKey::keyboard(0x20),
        Kb4 => HidKey::keyboard(0x21),
        Kb5 => HidKey::keyboard(0x22),
        Kb6 => HidKey::keyboard(0x23),
        Kb7 => HidKey::keyboard(0x24),
        Kb8 => HidKey::keyboard(0x25),
        Kb9 => HidKey::keyboard(0x26),
        Kb0 => HidKey::keyboard(0x27),

        // Controls & punctuation (0x28..=0x39)
        Enter => HidKey::keyboard(0x28),
        Escape => HidKey::keyboard(0x29),
        BSpace => HidKey::keyboard(0x2A),
        Tab => HidKey::keyboard(0x2B),
        Space => HidKey::keyboard(0x2C),
        Minus => HidKey::keyboard(0x2D),
        Equal => HidKey::keyboard(0x2E),
        LBracket => HidKey::keyboard(0x2F),
        RBracket => HidKey::keyboard(0x30),
        Bslash => HidKey::keyboard(0x31),
        SColon => HidKey::keyboard(0x33),
        Quote => HidKey::keyboard(0x34),
        Grave => HidKey::keyboard(0x35),
        Comma => HidKey::keyboard(0x36),
        Dot => HidKey::keyboard(0x37),
        Slash => HidKey::keyboard(0x38),
        CapsLock => HidKey::keyboard(0x39),

        // Function keys F1..F12 (0x3A..=0x45)
        F1 => HidKey::keyboard(0x3A),
        F2 => HidKey::keyboard(0x3B),
        F3 => HidKey::keyboard(0x3C),
        F4 => HidKey::keyboard(0x3D),
        F5 => HidKey::keyboard(0x3E),
        F6 => HidKey::keyboard(0x3F),
        F7 => HidKey::keyboard(0x40),
        F8 => HidKey::keyboard(0x41),
        F9 => HidKey::keyboard(0x42),
        F10 => HidKey::keyboard(0x43),
        F11 => HidKey::keyboard(0x44),
        F12 => HidKey::keyboard(0x45),

        // Navigation & system keys (0x46..=0x52)
        SysReq | PScreen => HidKey::keyboard(0x46),
        ScrollLock => HidKey::keyboard(0x47),
        Pause => HidKey::keyboard(0x48),
        Insert => HidKey::keyboard(0x49),
        Home => HidKey::keyboard(0x4A),
        PgUp => HidKey::keyboard(0x4B),
        Delete => HidKey::keyboard(0x4C),
        End => HidKey::keyboard(0x4D),
        PgDown => HidKey::keyboard(0x4E),
        Right => HidKey::keyboard(0x4F),
        Left => HidKey::keyboard(0x50),
        Down => HidKey::keyboard(0x51),
        Up => HidKey::keyboard(0x52),

        // Keypad (0x53..=0x67)
        NumLock => HidKey::keyboard(0x53),
        KpSlash => HidKey::keyboard(0x54),
        KpAsterisk => HidKey::keyboard(0x55),
        KpMinus => HidKey::keyboard(0x56),
        KpPlus => HidKey::keyboard(0x57),
        KpEnter => HidKey::keyboard(0x58),
        Kp1 => HidKey::keyboard(0x59),
        Kp2 => HidKey::keyboard(0x5A),
        Kp3 => HidKey::keyboard(0x5B),
        Kp4 => HidKey::keyboard(0x5C),
        Kp5 => HidKey::keyboard(0x5D),
        Kp6 => HidKey::keyboard(0x5E),
        Kp7 => HidKey::keyboard(0x5F),
        Kp8 => HidKey::keyboard(0x60),
        Kp9 => HidKey::keyboard(0x61),
        Kp0 => HidKey::keyboard(0x62),
        KpDot => HidKey::keyboard(0x63),
        NonUsBslash => HidKey::keyboard(0x64),
        Application | Menu => HidKey::keyboard(0x65),
        KpEqual | KpEqualSign => HidKey::keyboard(0x67),

        // F13..F24 (0x68..=0x73)
        F13 => HidKey::keyboard(0x68),
        F14 => HidKey::keyboard(0x69),
        F15 => HidKey::keyboard(0x6A),
        F16 => HidKey::keyboard(0x6B),
        F17 => HidKey::keyboard(0x6C),
        F18 => HidKey::keyboard(0x6D),
        F19 => HidKey::keyboard(0x6E),
        F20 => HidKey::keyboard(0x6F),
        F21 => HidKey::keyboard(0x70),
        F22 => HidKey::keyboard(0x71),
        F23 => HidKey::keyboard(0x72),
        F24 => HidKey::keyboard(0x73),

        // Editing, international, and locking keys
        Execute | K0xC7 => HidKey::keyboard(0x74),
        Help => HidKey::keyboard(0x75),
        K0xC5 => HidKey::keyboard(0x76),
        Select | K0xC6 => HidKey::keyboard(0x77),
        Stop => HidKey::keyboard(0x78),
        Again => HidKey::keyboard(0x79),
        Undo => HidKey::keyboard(0x7A),
        Cut => HidKey::keyboard(0x7B),
        Copy => HidKey::keyboard(0x7C),
        Paste => HidKey::keyboard(0x7D),
        Find => HidKey::keyboard(0x7E),
        LockingCapsLock => HidKey::keyboard(0x82),
        LockingNumLock => HidKey::keyboard(0x83),
        LockingScrollLock => HidKey::keyboard(0x84),
        KpComma => HidKey::keyboard(0x85),
        Intl1 => HidKey::keyboard(0x87),
        Intl2 | K0xB2 => HidKey::keyboard(0x88),
        Intl3 => HidKey::keyboard(0x89),
        Intl4 | K0xB0 => HidKey::keyboard(0x8A),
        Intl5 | K0xAF => HidKey::keyboard(0x8B),
        Intl6 | NonUsHash => HidKey::keyboard(0x8C),
        Intl7 => HidKey::keyboard(0x8D),
        Intl8 => HidKey::keyboard(0x8E),
        Intl9 => HidKey::keyboard(0x8F),
        Lang1 => HidKey::keyboard(0x90),
        Lang2 => HidKey::keyboard(0x91),
        Lang3 | K0xB1 => HidKey::keyboard(0x92),
        Lang4 | K0xB3 => HidKey::keyboard(0x93),
        Lang5 | K0xC0 => HidKey::keyboard(0x94),
        Lang6 => HidKey::keyboard(0x95),
        Lang7 => HidKey::keyboard(0x96),
        Lang8 => HidKey::keyboard(0x97),
        Lang9 => HidKey::keyboard(0x98),
        AltErase => HidKey::keyboard(0x99),
        Cancel => HidKey::keyboard(0x9B),
        Clear => HidKey::keyboard(0x9C),
        Prior => HidKey::keyboard(0x9D),
        Return => HidKey::keyboard(0x9E),
        Separator => HidKey::keyboard(0x9F),
        Out => HidKey::keyboard(0xA0),
        Oper => HidKey::keyboard(0xA1),
        ClearAgain => HidKey::keyboard(0xA2),
        CrSel => HidKey::keyboard(0xA3),
        ExSel => HidKey::keyboard(0xA4),
        K0xDB => HidKey::keyboard(0xB6),
        K0xDC => HidKey::keyboard(0xB7),

        // Modifiers (0xE0..=0xE7)
        LCtrl => HidKey::keyboard(0xE0),
        LShift => HidKey::keyboard(0xE1),
        LAlt => HidKey::keyboard(0xE2),
        LGui => HidKey::keyboard(0xE3),
        RCtrl => HidKey::keyboard(0xE4),
        RShift => HidKey::keyboard(0xE5),
        RAlt => HidKey::keyboard(0xE6),
        RGui => HidKey::keyboard(0xE7),

        // Consumer / Media (Page 0x0C)
        BrightnessUp => HidKey::consumer(0x6F),
        BrightnessDown => HidKey::consumer(0x70),
        MediaNextSong => HidKey::consumer(0xB5),
        MediaPreviousSong => HidKey::consumer(0xB6),
        MediaStop | MediaStopCD => HidKey::consumer(0xB7),
        MediaEjectCD => HidKey::consumer(0xB8),
        MediaPlayPause => HidKey::consumer(0xCD),
        Mute | MediaMute => HidKey::consumer(0xE2),
        VolUp => HidKey::consumer(0xE9),
        VolDown => HidKey::consumer(0xEA),
        MediaCalc => HidKey::consumer(0x192),
        MediaWWW => HidKey::consumer(0x196),
        MediaCoffee => HidKey::consumer(0x19E),
        MediaFind => HidKey::consumer(0x21F),
        MediaBack => HidKey::consumer(0x224),
        MediaForward => HidKey::consumer(0x225),
        MediaRefresh => HidKey::consumer(0x227),
        MediaScrollUp => HidKey::consumer(0x233),
        MediaScrollDown => HidKey::consumer(0x234),
        MediaEdit => HidKey::consumer(0x23D),

        // System Control (Page 0x01)
        Power => HidKey::system(0x81),
        MediaSleep => HidKey::system(0x82),
        Wakeup => HidKey::system(0x83),

        _ => return None,
    };
    Some(hid)
}

fn mouse_scroll_spec(direction: MWheelDirection, distance: u16) -> KeySpec {
    let distance = distance as i16;
    let (x, y) = match direction {
        MWheelDirection::Up => (0, distance),
        MWheelDirection::Down => (0, -distance),
        MWheelDirection::Left => (-distance, 0),
        MWheelDirection::Right => (distance, 0),
    };
    KeySpec::Mouse(MouseAction::Scroll { x, y })
}

fn mouse_button(button: Btn) -> MouseButton {
    match button {
        Btn::Left => MouseButton::Left,
        Btn::Right => MouseButton::Right,
        Btn::Mid => MouseButton::Middle,
        Btn::Forward => MouseButton::Button4,
        Btn::Backward => MouseButton::Button5,
    }
}

fn mouse_move_spec(direction: MoveDirection, distance: u16) -> KeySpec {
    let distance = distance as i16;
    let (x, y) = match direction {
        MoveDirection::Up => (0, -distance),
        MoveDirection::Down => (0, distance),
        MoveDirection::Left => (-distance, 0),
        MoveDirection::Right => (distance, 0),
    };
    KeySpec::Mouse(MouseAction::Move { x, y })
}

#[cfg(test)]
mod tests {
    use super::super::config::{action_for, parse_config};
    use super::*;

    fn parse(source: &str) -> keypeek_core::KeymapSnapshot {
        let cfg = kanata_parser::cfg::new_from_str(source, std::iter::empty().collect()).unwrap();
        parse_config(cfg).unwrap().snapshot
    }

    #[test]
    fn basic_keys_and_modified_combos_decode_to_hid_keyspecs() {
        let snapshot = parse(
            r#"
            (defsrc a b c d)
            (deflayer base a C-c S-9 volu)
        "#,
        );

        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_A),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x04),
                modifiers: Modifiers::default(),
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_B),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x06),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_C),
            Some(&KeySpec::KeyPress {
                key: HidKey::keyboard(0x26),
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_D),
            Some(&KeySpec::KeyPress {
                key: HidKey::consumer(0xE9),
                modifiers: Modifiers::default(),
            })
        );
    }

    #[test]
    fn hold_tap_decodes_to_mod_tap_layer_tap_and_dual_key() {
        let snapshot = parse(
            r#"
            (defsrc a s d)
            (deflayer base
                (tap-hold 200 200 a lctl)
                (tap-hold 200 200 spc (layer-while-held nav))
                (tap-hold 200 200 esc caps))
            (deflayer nav _ _ _)
        "#,
        );

        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_A),
            Some(&KeySpec::ModTap {
                hold: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                tap: HidKey::keyboard(0x04),
                tap_modifiers: Modifiers::default(),
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_S),
            Some(&KeySpec::LayerTap {
                layer: 1,
                tap: HidKey::keyboard(0x2C),
                tap_modifiers: Modifiers::default(),
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_D),
            Some(&KeySpec::Custom(CustomBinding {
                kind: CustomKind::User,
                id: 0,
                name: Some("HT".to_string()),
                param1: Some(CustomParam::Key(HidKey::keyboard(0x39))),
                param2: Some(CustomParam::Key(HidKey::keyboard(0x29))),
            }))
        );
    }

    #[test]
    fn one_shot_caps_word_repeat_and_mouse_actions_decode() {
        let snapshot = parse(
            r#"
            (defsrc a b c d e f g)
            (deflayer base
                (one-shot 2000 lsft)
                (one-shot 2000 (layer-while-held sym))
                (caps-word 2000)
                rpt
                (movemouse-up 1 3)
                mlft
                (mwheel-down 1 4))
            (deflayer sym _ _ _ _ _ _ _)
        "#,
        );

        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_A),
            Some(&KeySpec::StickyKey {
                key: None,
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_B),
            Some(&KeySpec::Layer {
                layer: 1,
                activation: LayerActivation::Sticky,
            })
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_C),
            Some(&KeySpec::CapsWord)
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_D),
            Some(&KeySpec::KeyRepeat)
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_E),
            Some(&KeySpec::Mouse(MouseAction::Move { x: 0, y: -3 }))
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_F),
            Some(&KeySpec::Mouse(MouseAction::Press(MouseButton::Left)))
        );
        assert_eq!(
            action_for(&snapshot, 0, OsCode::KEY_G),
            Some(&KeySpec::Mouse(MouseAction::Scroll { x: 0, y: -4 }))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hid_to_evdev_table_is_consistent_with_kanata_keycode_to_hid() {
        for (hid_usage, &evdev) in crate::os_layout::linux::HID_TO_EVDEV.iter().enumerate() {
            if evdev == 0 {
                continue;
            }
            let os_code = OsCode::from_u16(u16::from(evdev))
                .unwrap_or_else(|| panic!("evdev {evdev} (HID 0x{hid_usage:02X}) has no OsCode"));
            let kc = KeyCode::from(os_code);
            let mapped = keycode_to_hid(kc).unwrap_or_else(|| {
                panic!("Kanata KeyCode {kc:?} (evdev {evdev}, HID 0x{hid_usage:02X}) missing in keycode_to_hid")
            });
            if mapped.page == 0x07 {
                assert_eq!(
                    crate::os_layout::linux::HID_TO_EVDEV[usize::from(mapped.id)],
                    evdev,
                    "round-trip mismatch for HID 0x{hid_usage:02X} -> evdev {evdev} -> KeyCode {kc:?} -> HID 0x{:02X}",
                    mapped.id
                );
            }
        }
    }
}
