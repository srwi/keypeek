//! Decodes RMK key actions into [`KeySpec`].
//!
//! Postcard sends an enum as its variant's position in the Rust declaration, not as its USB usage.
//! The tables here follow the declaration order in `rmk-types` 0.4.

use super::wire::Reader;
use crate::protocols::DeviceError;
use keypeek_core::{
    BacklightAction, BluetoothAction, ComboAction, CustomBinding, CustomKind, CustomParam, HidKey,
    KeySpec, LayerActivation, LightingAction, Modifiers, MouseAction, MouseButton, OutputTarget,
    PowerAction, RgbAction,
};

/// Consumer usages of `HidKeyCode::AudioMute..=Launchpad`, which RMK sends on the consumer page.
const MEDIA_KEYS: [u16; 27] = [
    0xe2, 0xe9, 0xea, 0xb5, 0xb6, 0xb7, 0xcd, 0xb2, 0xb8, 0x18a, 0x192, 0x194, 0x221, 0x223, 0x224,
    0x225, 0x226, 0x227, 0x22a, 0xb3, 0xb4, 0x6f, 0x70, 0x19f, 0x1cb, 0x29f, 0x2a0,
];

/// Consumer usages of `HidKeyCode::AcRedo..=BrightnessAuto`.
const APP_KEYS: [u16; 24] = [
    0x279, 0x65, 0xb0, 0xb1, 0xb9, 0xbc, 0xcc, 0x19e, 0x201, 0x202, 0x203, 0x204, 0x207, 0x208,
    0x209, 0x21a, 0x21b, 0x21c, 0x21d, 0x21f, 0x29d, 0x73, 0x74, 0x75,
];

/// Consumer usages of `ConsumerKey`.
const CONSUMER_KEYS: [u16; 56] = [
    0x00, 0x65, 0x6f, 0x70, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xbc, 0xcc,
    0xcd, 0xe2, 0xe9, 0xea, 0xeb, 0x18a, 0x192, 0x194, 0x19e, 0x19f, 0x1cb, 0x201, 0x202, 0x203,
    0x204, 0x205, 0x206, 0x207, 0x208, 0x209, 0x21a, 0x21b, 0x21c, 0x21d, 0x21e, 0x21f, 0x221,
    0x223, 0x224, 0x225, 0x226, 0x227, 0x22a, 0x29d, 0x29f, 0x2a0, 0x279, 0x73, 0x74, 0x75,
];

/// What one key position holds on one layer.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyAction {
    Spec(KeySpec),
    /// Index into the morse (tap dance) table, which is read separately.
    Morse(u8),
}

/// Decodes a `KeyAction`. `ble_profiles` gives the `User` actions their meaning.
pub fn read_key_action(r: &mut Reader, ble_profiles: u8) -> Result<KeyAction, DeviceError> {
    Ok(KeyAction::Spec(match r.varint()? {
        0 => KeySpec::None,
        1 => KeySpec::Transparent,
        2 | 3 => read_action(r, ble_profiles)?,
        4 => {
            let tap = read_action(r, ble_profiles)?;
            let hold = read_action(r, ble_profiles)?;
            r.u8()?; // timing profile
            tap_hold(tap, hold)
        }
        5 => return Ok(KeyAction::Morse(r.u8()?)),
        6 => {
            let layer = r.u8()?;
            let modifier = r.varint()?;
            let hold = layer_mod(layer, 1u8.checked_shl(modifier as u32).unwrap_or(0));
            tap_hold(hid_key(r.varint()?, Modifiers::default()), hold)
        }
        tag => return Err(unknown("key action", tag)),
    }))
}

/// Decodes a morse entry, reduced to the tap and the hold that a keycap has room for.
pub fn read_morse(r: &mut Reader, ble_profiles: u8) -> Result<KeySpec, DeviceError> {
    const TAP: usize = 0b10;
    const HOLD: usize = 0b11;

    r.varint()?; // timing profile
    let (mut tap, mut hold) = (KeySpec::None, KeySpec::None);
    for (pattern, action) in r.list(|r| Ok((r.varint()?, read_action(r, ble_profiles)?)))? {
        match pattern {
            TAP => tap = action,
            HOLD => hold = action,
            _ => {}
        }
    }
    Ok(tap_hold(tap, hold))
}

fn read_action(r: &mut Reader, ble_profiles: u8) -> Result<KeySpec, DeviceError> {
    Ok(match r.varint()? {
        0 => KeySpec::None,
        1 => match r.varint()? {
            0 => hid_key(r.varint()?, Modifiers::default()),
            1 => consumer_key(CONSUMER_KEYS.get(r.varint()?).copied().unwrap_or(0)),
            2 => match r.varint()? {
                0 => KeySpec::None,
                n @ 1..=3 => key_press(HidKey::system(0x80 + n as u16), Modifiers::default()),
                _ => named("Restart PC", None),
            },
            tag => return Err(unknown("key page", tag)),
        },
        2 => modifier_key(r.u8()?),
        3 => {
            let key = r.varint()?;
            hid_key(key, Modifiers::from_hid_mask(r.u8()?))
        }
        4 => layer(r.u8()?, LayerActivation::Momentary),
        5 => layer_mod(r.u8()?, r.u8()?),
        6 => named("Layer Off", Some(CustomParam::Layer(r.u8()?))),
        7 => layer(r.u8()?, LayerActivation::Toggle),
        8 => layer(r.u8()?, LayerActivation::Default),
        9 => layer(r.u8()?, LayerActivation::To),
        10 => named("Lower", None),
        11 => named("Upper", None),
        12 => unnamed(CustomKind::Macro, r.u8()?),
        13 => layer(r.u8()?, LayerActivation::Sticky),
        14 => KeySpec::StickyKey {
            key: None,
            modifiers: Modifiers::from_hid_mask(r.u8()?),
        },
        15 => match hid_key(r.varint()?, Modifiers::default()) {
            KeySpec::KeyPress { key, modifiers } => KeySpec::StickyKey {
                key: Some(key),
                modifiers,
            },
            other => other,
        },
        16 => light(r.varint()?),
        17 => keyboard_control(r.varint()?),
        18 => match r.varint()? {
            0 => KeySpec::GraveEscape,
            _ => KeySpec::KeyRepeat,
        },
        19 => user(r.u8()?, ble_profiles),
        20 => layer(r.u8()?, LayerActivation::PersistentDefault),
        21 => named(&format!("Unicode {}", r.varint()?), None),
        tag => return Err(unknown("action", tag)),
    })
}

/// Combines what tapping and holding a key do, using the most specific [`KeySpec`] that fits.
fn tap_hold(tap: KeySpec, hold: KeySpec) -> KeySpec {
    match (tap, hold) {
        (tap, KeySpec::None) => tap,
        (KeySpec::None, hold) => hold,
        // Auto shift. The legend already has the shifted character.
        (tap, hold) if is_shifted(&tap, &hold) => tap,
        (
            KeySpec::KeyPress { key, modifiers },
            KeySpec::Layer {
                layer,
                activation: LayerActivation::Momentary,
            },
        ) => KeySpec::LayerTap {
            layer,
            tap: key,
            tap_modifiers: modifiers,
        },
        (tap, hold) => match (held_modifiers(&hold), tap) {
            (Some(hold), KeySpec::KeyPress { key, modifiers }) => KeySpec::ModTap {
                hold,
                tap: key,
                tap_modifiers: modifiers,
            },
            (_, tap) => KeySpec::TapHold {
                tap: Box::new(tap),
                hold: Box::new(hold),
            },
        },
    }
}

/// Whether `hold` types the same key as `tap`, with Shift.
fn is_shifted(tap: &KeySpec, hold: &KeySpec) -> bool {
    match (tap, hold) {
        (
            KeySpec::KeyPress { key, modifiers },
            KeySpec::KeyPress {
                key: held_key,
                modifiers: held,
            },
        ) => key == held_key && modifiers.is_empty() && matches!(held.to_hid_mask(), 0x02 | 0x20),
        _ => false,
    }
}

/// The modifiers an action holds down, if that is all it does.
fn held_modifiers(spec: &KeySpec) -> Option<Modifiers> {
    match spec {
        KeySpec::KeyPress { key, modifiers }
            if key.page == 0x07 && (0xe0..=0xe7).contains(&key.id) =>
        {
            Some(Modifiers::from_hid_mask(
                modifiers.to_hid_mask() | 1 << (key.id - 0xe0),
            ))
        }
        _ => None,
    }
}

/// A modifier key. Several at once become the first one, pressed with the others.
fn modifier_key(mask: u8) -> KeySpec {
    if mask == 0 {
        return KeySpec::None;
    }
    let first = mask.trailing_zeros() as u16;
    key_press(
        HidKey::keyboard(0xe0 + first),
        Modifiers::from_hid_mask(mask & (mask - 1)),
    )
}

/// Resolves a `HidKeyCode` by its position in the enum.
fn hid_key(position: usize, modifiers: Modifiers) -> KeySpec {
    let key = match position {
        0 => return KeySpec::None,
        1..=0xa4 => HidKey::keyboard(position as u16),
        0xa5..=0xa7 => HidKey::system(0x81 + (position - 0xa5) as u16),
        0xa8..=0xc2 => HidKey::consumer(MEDIA_KEYS[position - 0xa8]),
        0xc3..=0xd5 => return KeySpec::Mouse(mouse(position - 0xc3)),
        0xd6..=0xdd => HidKey::keyboard(0xe0 + (position - 0xd6) as u16),
        0xde..=0xf5 => HidKey::consumer(APP_KEYS[position - 0xde]),
        _ => return named(&format!("Key {position}"), None),
    };
    if key.page == 0x0c && modifiers.is_empty() {
        consumer_key(key.id)
    } else {
        key_press(key, modifiers)
    }
}

/// A consumer key, given a name if KeyPeek's consumer labels do not cover it.
fn consumer_key(usage: u16) -> KeySpec {
    match usage {
        0 => KeySpec::None,
        0xeb => named("Reserved", None),
        0x1cb => named("Assistant", None),
        0x205 => named("Maximize", None),
        0x206 => named("Minimize", None),
        0x21e => named("Select All", None),
        _ => key_press(HidKey::consumer(usage), Modifiers::default()),
    }
}

/// `HidKeyCode::MouseUp..=MouseAccel2`.
fn mouse(position: usize) -> MouseAction {
    match position {
        0 => MouseAction::Move { x: 0, y: -1 },
        1 => MouseAction::Move { x: 0, y: 1 },
        2 => MouseAction::Move { x: -1, y: 0 },
        3 => MouseAction::Move { x: 1, y: 0 },
        4 => MouseAction::Press(MouseButton::Left),
        5 => MouseAction::Press(MouseButton::Right),
        6 => MouseAction::Press(MouseButton::Middle),
        7 => MouseAction::Press(MouseButton::Button4),
        8 => MouseAction::Press(MouseButton::Button5),
        9..=11 => MouseAction::Press(MouseButton::Other(position as u32 - 3)),
        12 => MouseAction::Scroll { x: 0, y: 1 },
        13 => MouseAction::Scroll { x: 0, y: -1 },
        14 => MouseAction::Scroll { x: -1, y: 0 },
        15 => MouseAction::Scroll { x: 1, y: 0 },
        _ => MouseAction::Acceleration(position as u8 - 16),
    }
}

/// `LightAction`, by position.
fn light(position: usize) -> KeySpec {
    let backlight = |action| KeySpec::Lighting(LightingAction::Backlight(action));
    let rgb = |action| KeySpec::Lighting(LightingAction::Rgb(action));
    match position {
        0 => backlight(BacklightAction::On),
        1 => backlight(BacklightAction::Off),
        2 => backlight(BacklightAction::Toggle),
        3 => backlight(BacklightAction::Dec),
        4 => backlight(BacklightAction::Inc),
        5 => backlight(BacklightAction::Cycle),
        6 => backlight(BacklightAction::BreathingToggle),
        7 => rgb(RgbAction::Toggle),
        8 => rgb(RgbAction::EffectInc),
        9 => rgb(RgbAction::EffectDec),
        10 => rgb(RgbAction::HueInc),
        11 => rgb(RgbAction::HueDec),
        12 => rgb(RgbAction::SatInc),
        13 => rgb(RgbAction::SatDec),
        14 => rgb(RgbAction::BrightInc),
        15 => rgb(RgbAction::BrightDec),
        16 => rgb(RgbAction::SpeedInc),
        17 => rgb(RgbAction::SpeedDec),
        18 => named("RGB Plain", None),
        19 => named("RGB Breathe", None),
        20 => named("RGB Rainbow", None),
        21 => named("RGB Swirl", None),
        22 => named("RGB Snake", None),
        23 => named("RGB Knight", None),
        24 => named("RGB Xmas", None),
        25 => named("RGB Gradient", None),
        26 => named("RGB Test", None),
        27 => named("RGB Twinkle", None),
        28 => named("Light Output", None),
        _ => named(&format!("Light {position}"), None),
    }
}

/// `KeyboardAction`, by position.
fn keyboard_control(position: usize) -> KeySpec {
    match position {
        0 => KeySpec::Power(PowerAction::Bootloader),
        1 => KeySpec::Power(PowerAction::Reset),
        2 => named("Clear Storage", None),
        3 => KeySpec::Combo(ComboAction::On),
        4 => KeySpec::Combo(ComboAction::Off),
        5 => KeySpec::Combo(ComboAction::Toggle),
        6 => KeySpec::CapsWord,
        7 => KeySpec::Output(OutputTarget::Usb),
        8 => KeySpec::Output(OutputTarget::Ble),
        9 => named("Unicode Mode", None),
        10 => named("Maintenance", None),
        11 => named("Swap Ctrl/Gui", None),
        _ => named(&format!("Control {position}"), None),
    }
}

/// RMK's `User` keys: one per Bluetooth profile, then next, previous, clear and USB/BLE toggle.
/// Boards may give the ones after that a meaning of their own.
fn user(id: u8, ble_profiles: u8) -> KeySpec {
    match id.checked_sub(ble_profiles) {
        _ if ble_profiles == 0 => unnamed(CustomKind::User, id),
        None => KeySpec::Bluetooth(BluetoothAction::Select(id)),
        Some(0) => KeySpec::Bluetooth(BluetoothAction::Next),
        Some(1) => KeySpec::Bluetooth(BluetoothAction::Prev),
        Some(2) => KeySpec::Bluetooth(BluetoothAction::Clear),
        Some(3) => KeySpec::Output(OutputTarget::Toggle),
        Some(_) => unnamed(CustomKind::User, id),
    }
}

fn key_press(key: HidKey, modifiers: Modifiers) -> KeySpec {
    KeySpec::KeyPress { key, modifiers }
}

fn layer(layer: u8, activation: LayerActivation) -> KeySpec {
    KeySpec::Layer { layer, activation }
}

fn layer_mod(id: u8, mask: u8) -> KeySpec {
    layer(
        id,
        LayerActivation::LayerMod(Modifiers::from_hid_mask(mask)),
    )
}

fn unnamed(kind: CustomKind, id: u8) -> KeySpec {
    KeySpec::Custom(CustomBinding {
        kind,
        id: id.into(),
        name: None,
        param1: None,
        param2: None,
    })
}

fn named(name: &str, param1: Option<CustomParam>) -> KeySpec {
    KeySpec::Custom(CustomBinding {
        kind: CustomKind::Keyboard,
        id: 0,
        name: Some(name.to_string()),
        param1,
        param2: None,
    })
}

fn unknown(what: &str, tag: usize) -> DeviceError {
    DeviceError::Protocol(format!("Unknown RMK {what} {tag}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_presenter::present_standard_key;

    fn decode(bytes: &[u8]) -> KeyAction {
        let mut r = Reader::new(bytes);
        let action = read_key_action(&mut r, 4).unwrap();
        assert!(r.is_empty());
        action
    }

    fn spec(bytes: &[u8]) -> KeySpec {
        match decode(bytes) {
            KeyAction::Spec(spec) => spec,
            KeyAction::Morse(_) => panic!("unexpected morse"),
        }
    }

    fn key(id: u16) -> KeySpec {
        key_press(HidKey::keyboard(id), Modifiers::default())
    }

    /// Byte strings from rmk-types' wire_values.snap.
    #[test]
    fn decodes_rmk_golden_values() {
        assert_eq!(spec(&[0x00]), KeySpec::None);
        assert_eq!(spec(&[0x01]), KeySpec::Transparent);
        assert_eq!(spec(&[0x02, 0x01, 0x00, 0x04]), key(0x04));
        assert_eq!(decode(&[0x05, 0x03]), KeyAction::Morse(3));
        assert_eq!(
            spec(&[0x04, 0x01, 0x00, 0x04, 0x04, 0x03, 0xff]),
            KeySpec::LayerTap {
                layer: 3,
                tap: HidKey::keyboard(0x04),
                tap_modifiers: Modifiers::default(),
            }
        );
        assert_eq!(
            spec(&[0x06, 0x01, 0x02, 0x2b]),
            KeySpec::TapHold {
                tap: Box::new(key(0x2b)),
                hold: Box::new(layer_mod(1, 0x04)),
            }
        );
        let mut morse = Reader::new(&[0x00, 0x01, 0x02, 0x01, 0x00, 0x04]);
        assert_eq!(read_morse(&mut morse, 0).unwrap(), key(0x04));
        assert!(morse.is_empty());
    }

    #[test]
    fn hid_keys_resolve_by_position() {
        let plain = |position| hid_key(position, Modifiers::default());
        assert_eq!(plain(0xa8), consumer_key(0xe2)); // AudioMute
        assert_eq!(plain(0xc3), KeySpec::Mouse(mouse(0))); // MouseUp
        assert_eq!(plain(0xd5), KeySpec::Mouse(MouseAction::Acceleration(2)));
        assert_eq!(plain(0xd6), key(0xe0)); // LCtrl
        assert_eq!(plain(0xf5), consumer_key(0x75)); // BrightnessAuto
    }

    #[test]
    fn every_key_has_a_readable_legend() {
        let keys = (4..=0xf5).map(|n| hid_key(n, Modifiers::default()));
        let consumer = CONSUMER_KEYS.iter().map(|&usage| consumer_key(usage));
        let controls = (0..=28).map(light).chain((0..=11).map(keyboard_control));
        for spec in keys.chain(consumer).chain(controls) {
            let legend = present_standard_key(&spec, &[]).unwrap();
            assert!(!legend.tap.full.starts_with("0x"), "{spec:?}");
        }
    }

    #[test]
    fn held_modifiers_become_a_mod_tap() {
        assert_eq!(modifier_key(0x02), key(0xe1));
        // Tap A, hold Ctrl+Shift.
        assert_eq!(
            spec(&[0x04, 0x01, 0x00, 0x04, 0x02, 0x03, 0xff]),
            KeySpec::ModTap {
                hold: Modifiers::from_hid_mask(0x03),
                tap: HidKey::keyboard(0x04),
                tap_modifiers: Modifiers::default(),
            }
        );
    }

    #[test]
    fn auto_shift_keeps_the_plain_legend() {
        // Tap A, hold Shift+A, then the same with Shift+B.
        assert_eq!(spec(&[4, 1, 0, 0x04, 3, 0x04, 0x02, 0xff]), key(0x04));
        assert!(matches!(
            spec(&[4, 1, 0, 0x04, 3, 0x05, 0x02, 0xff]),
            KeySpec::TapHold { .. }
        ));
    }

    #[test]
    fn user_keys_depend_on_the_profile_count() {
        assert_eq!(user(3, 4), KeySpec::Bluetooth(BluetoothAction::Select(3)));
        assert_eq!(user(4, 4), KeySpec::Bluetooth(BluetoothAction::Next));
        assert_eq!(user(7, 4), KeySpec::Output(OutputTarget::Toggle));
        assert_eq!(user(12, 4), unnamed(CustomKind::User, 12));
        assert_eq!(user(0, 0), unnamed(CustomKind::User, 0));
    }

    #[test]
    fn unknown_actions_are_errors() {
        assert!(read_key_action(&mut Reader::new(&[0x07]), 0).is_err());
        assert!(read_key_action(&mut Reader::new(&[0x02, 0x7f]), 0).is_err());
    }
}
