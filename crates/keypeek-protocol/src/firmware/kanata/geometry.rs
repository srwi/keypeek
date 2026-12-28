use kanata_parser::keys::OsCode;
use keypeek_core::{Key, KeyboardDefinition, KeyboardLayout};

#[derive(Clone, Copy)]
enum Standard {
    Ansi,
    Iso,
}

#[derive(Clone, Copy)]
enum FormFactor {
    Sixty,
    SixtyFive,
    Tkl,
    Full,
}

#[derive(Clone, Copy)]
struct KeyPlacement {
    code: OsCode,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn rect(code: OsCode, x: f32, y: f32, w: f32, h: f32) -> KeyPlacement {
    KeyPlacement { code, x, y, w, h }
}

fn unit(code: OsCode, x: f32, y: f32) -> KeyPlacement {
    rect(code, x, y, 1.0, 1.0)
}

fn push_row(keys: &mut Vec<KeyPlacement>, start_x: f32, y: f32, codes: &[OsCode]) {
    for (i, &code) in codes.iter().enumerate() {
        keys.push(unit(code, start_x + i as f32, y));
    }
}

fn layout_placements(standard: Standard, form: FormFactor) -> Vec<KeyPlacement> {
    use OsCode::*;

    let mut keys = Vec::new();
    let has_f_row = matches!(form, FormFactor::Tkl | FormFactor::Full);
    let y0 = if has_f_row { 1.25 } else { 0.0 };

    // Function row (TKL / Full)
    if has_f_row {
        keys.push(unit(KEY_ESC, 0.0, 0.0));
        push_row(&mut keys, 2.0, 0.0, &[KEY_F1, KEY_F2, KEY_F3, KEY_F4]);
        push_row(&mut keys, 6.5, 0.0, &[KEY_F5, KEY_F6, KEY_F7, KEY_F8]);
        push_row(&mut keys, 11.0, 0.0, &[KEY_F9, KEY_F10, KEY_F11, KEY_F12]);
        push_row(
            &mut keys,
            15.25,
            0.0,
            &[KEY_SYSRQ, KEY_SCROLLLOCK, KEY_PAUSE],
        );
    }

    // Number row (y0)
    push_row(
        &mut keys,
        0.0,
        y0,
        &[
            KEY_GRAVE, KEY_1, KEY_2, KEY_3, KEY_4, KEY_5, KEY_6, KEY_7, KEY_8, KEY_9, KEY_0,
            KEY_MINUS, KEY_EQUAL,
        ],
    );
    keys.push(rect(KEY_BACKSPACE, 13.0, y0, 2.0, 1.0));

    // Top alpha row (y0 + 1.0)
    keys.push(rect(KEY_TAB, 0.0, y0 + 1.0, 1.5, 1.0));
    push_row(
        &mut keys,
        1.5,
        y0 + 1.0,
        &[
            KEY_Q,
            KEY_W,
            KEY_E,
            KEY_R,
            KEY_T,
            KEY_Y,
            KEY_U,
            KEY_I,
            KEY_O,
            KEY_P,
            KEY_LEFTBRACE,
            KEY_RIGHTBRACE,
        ],
    );
    match standard {
        Standard::Ansi => {
            keys.push(rect(KEY_BACKSLASH, 13.5, y0 + 1.0, 1.5, 1.0));
        }
        Standard::Iso => {
            keys.push(rect(KEY_ENTER, 13.75, y0 + 1.0, 1.25, 2.0));
        }
    }

    // Home row (y0 + 2.0)
    keys.push(rect(KEY_CAPSLOCK, 0.0, y0 + 2.0, 1.75, 1.0));
    push_row(
        &mut keys,
        1.75,
        y0 + 2.0,
        &[
            KEY_A,
            KEY_S,
            KEY_D,
            KEY_F,
            KEY_G,
            KEY_H,
            KEY_J,
            KEY_K,
            KEY_L,
            KEY_SEMICOLON,
            KEY_APOSTROPHE,
        ],
    );
    match standard {
        Standard::Ansi => {
            keys.push(rect(KEY_ENTER, 12.75, y0 + 2.0, 2.25, 1.0));
        }
        Standard::Iso => {
            // ISO '#' / NUHS key (Linux evdev 43 = KEY_BACKSLASH).
            keys.push(unit(KEY_BACKSLASH, 12.75, y0 + 2.0));
        }
    }

    // Bottom alpha row (y0 + 3.0)
    match standard {
        Standard::Ansi => {
            keys.push(rect(KEY_LEFTSHIFT, 0.0, y0 + 3.0, 2.25, 1.0));
        }
        Standard::Iso => {
            keys.push(rect(KEY_LEFTSHIFT, 0.0, y0 + 3.0, 1.25, 1.0));
            keys.push(unit(KEY_102ND, 1.25, y0 + 3.0));
        }
    }
    push_row(
        &mut keys,
        2.25,
        y0 + 3.0,
        &[
            KEY_Z, KEY_X, KEY_C, KEY_V, KEY_B, KEY_N, KEY_M, KEY_COMMA, KEY_DOT, KEY_SLASH,
        ],
    );
    match form {
        FormFactor::SixtyFive => {
            keys.push(rect(KEY_RIGHTSHIFT, 12.25, y0 + 3.0, 1.75, 1.0));
            keys.push(unit(KEY_UP, 14.0, y0 + 3.0));
        }
        FormFactor::Sixty | FormFactor::Tkl | FormFactor::Full => {
            keys.push(rect(KEY_RIGHTSHIFT, 12.25, y0 + 3.0, 2.75, 1.0));
        }
    }

    // Bottom modifier row (y0 + 4.0)
    keys.push(rect(KEY_LEFTCTRL, 0.0, y0 + 4.0, 1.25, 1.0));
    keys.push(rect(KEY_LEFTMETA, 1.25, y0 + 4.0, 1.25, 1.0));
    keys.push(rect(KEY_LEFTALT, 2.5, y0 + 4.0, 1.25, 1.0));
    keys.push(rect(KEY_SPACE, 3.75, y0 + 4.0, 6.25, 1.0));
    match form {
        FormFactor::SixtyFive => {
            keys.push(unit(KEY_RIGHTALT, 10.0, y0 + 4.0));
            keys.push(unit(KEY_RIGHTMETA, 11.0, y0 + 4.0));
            keys.push(unit(KEY_RIGHTCTRL, 12.0, y0 + 4.0));
            keys.push(unit(KEY_LEFT, 13.0, y0 + 4.0));
            keys.push(unit(KEY_DOWN, 14.0, y0 + 4.0));
            keys.push(unit(KEY_RIGHT, 15.0, y0 + 4.0));

            // 65% right navigation column
            keys.push(unit(KEY_DELETE, 15.0, y0));
            keys.push(unit(KEY_HOME, 15.0, y0 + 1.0));
            keys.push(unit(KEY_PAGEUP, 15.0, y0 + 2.0));
            keys.push(unit(KEY_PAGEDOWN, 15.0, y0 + 3.0));
        }
        FormFactor::Sixty | FormFactor::Tkl | FormFactor::Full => {
            keys.push(rect(KEY_RIGHTALT, 10.0, y0 + 4.0, 1.25, 1.0));
            keys.push(rect(KEY_RIGHTMETA, 11.25, y0 + 4.0, 1.25, 1.0));
            keys.push(rect(KEY_COMPOSE, 12.5, y0 + 4.0, 1.25, 1.0));
            keys.push(rect(KEY_RIGHTCTRL, 13.75, y0 + 4.0, 1.25, 1.0));
        }
    }

    // Navigation cluster (TKL / Full)
    if matches!(form, FormFactor::Tkl | FormFactor::Full) {
        push_row(&mut keys, 15.25, y0, &[KEY_INSERT, KEY_HOME, KEY_PAGEUP]);
        push_row(
            &mut keys,
            15.25,
            y0 + 1.0,
            &[KEY_DELETE, KEY_END, KEY_PAGEDOWN],
        );
        keys.push(unit(KEY_UP, 16.25, y0 + 3.0));
        push_row(&mut keys, 15.25, y0 + 4.0, &[KEY_LEFT, KEY_DOWN, KEY_RIGHT]);
    }

    // Numpad (Full)
    if matches!(form, FormFactor::Full) {
        push_row(
            &mut keys,
            18.5,
            y0,
            &[KEY_NUMLOCK, KEY_KPSLASH, KEY_KPASTERISK, KEY_KPMINUS],
        );
        push_row(&mut keys, 18.5, y0 + 1.0, &[KEY_KP7, KEY_KP8, KEY_KP9]);
        keys.push(rect(KEY_KPPLUS, 21.5, y0 + 1.0, 1.0, 2.0));
        push_row(&mut keys, 18.5, y0 + 2.0, &[KEY_KP4, KEY_KP5, KEY_KP6]);
        push_row(&mut keys, 18.5, y0 + 3.0, &[KEY_KP1, KEY_KP2, KEY_KP3]);
        keys.push(rect(KEY_KPENTER, 21.5, y0 + 3.0, 1.0, 2.0));
        keys.push(rect(KEY_KP0, 18.5, y0 + 4.0, 2.0, 1.0));
        keys.push(unit(KEY_KPDOT, 20.5, y0 + 4.0));
    }

    keys
}

const PRESETS: [(&str, Standard, FormFactor); 8] = [
    ("ANSI 60%", Standard::Ansi, FormFactor::Sixty),
    ("ANSI 65%", Standard::Ansi, FormFactor::SixtyFive),
    ("ANSI TKL", Standard::Ansi, FormFactor::Tkl),
    ("ANSI Full", Standard::Ansi, FormFactor::Full),
    ("ISO 60%", Standard::Iso, FormFactor::Sixty),
    ("ISO 65%", Standard::Iso, FormFactor::SixtyFive),
    ("ISO TKL", Standard::Iso, FormFactor::Tkl),
    ("ISO Full", Standard::Iso, FormFactor::Full),
];

/// Returns every unique [`OsCode`] referenced by any preset physical layout in deterministic order.
pub(super) fn preset_os_codes() -> Vec<OsCode> {
    let mut codes = Vec::new();
    for &(_, standard, form) in &PRESETS {
        for placement in layout_placements(standard, form) {
            if !codes.contains(&placement.code) {
                codes.push(placement.code);
            }
        }
    }
    codes
}

/// Builds the dense `1 × N` preset physical [`KeyboardDefinition`] for Kanata,
/// mapping each key's `col` to its position in `col_index`.
pub(super) fn build_keyboard_definition(col_index: &[OsCode]) -> KeyboardDefinition {
    let layouts = PRESETS
        .iter()
        .map(|&(name, standard, form)| {
            let keys = layout_placements(standard, form)
                .into_iter()
                .map(|p| {
                    let col = col_index
                        .iter()
                        .position(|&c| c == p.code)
                        .expect("preset OsCode must exist in col_index");
                    Key {
                        row: 0,
                        col,
                        x: p.x,
                        y: p.y,
                        w: p.w,
                        h: p.h,
                        r: 0.0,
                    }
                })
                .collect();
            KeyboardLayout {
                name: name.to_string(),
                keys,
            }
        })
        .collect();

    KeyboardDefinition {
        vid: 0,
        pid: 0,
        rows: 1,
        cols: col_index.len(),
        layouts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects_overlap(a: &Key, b: &Key) -> bool {
        let eps = 1e-4;
        a.x < b.x + b.w - eps
            && a.x + a.w > b.x + eps
            && a.y < b.y + b.h - eps
            && a.y + a.h > b.y + eps
    }

    #[test]
    fn all_presets_have_expected_key_counts_dimensions_and_no_overlaps() {
        let codes = preset_os_codes();
        let def = build_keyboard_definition(&codes);
        let expected = [
            ("ANSI 60%", 61, (15.0, 5.0)),
            ("ANSI 65%", 68, (16.0, 5.0)),
            ("ANSI TKL", 87, (18.25, 6.25)),
            ("ANSI Full", 104, (22.5, 6.25)),
            ("ISO 60%", 62, (15.0, 5.0)),
            ("ISO 65%", 69, (16.0, 5.0)),
            ("ISO TKL", 88, (18.25, 6.25)),
            ("ISO Full", 105, (22.5, 6.25)),
        ];

        assert_eq!(def.rows, 1);
        assert_eq!(def.cols, codes.len());
        assert!(
            def.cols < 120,
            "matrix should be dense, got {} cols",
            def.cols
        );
        assert_eq!(def.layouts.len(), expected.len());

        for (layout, (name, count, dims)) in def.layouts.iter().zip(expected) {
            assert_eq!(layout.name, name);
            assert_eq!(
                layout.keys.len(),
                count,
                "key count mismatch for {}",
                layout.name
            );
            assert_eq!(
                layout.get_dimensions(),
                dims,
                "dimensions mismatch for {}",
                layout.name
            );

            for (i, a) in layout.keys.iter().enumerate() {
                assert!(a.col < def.cols, "col out of bounds in {}", layout.name);
                for b in &layout.keys[i + 1..] {
                    assert!(
                        !rects_overlap(a, b),
                        "overlapping keys in {}: {:?} and {:?}",
                        layout.name,
                        a,
                        b
                    );
                }
            }
        }
    }

    #[test]
    fn preset_os_codes_cover_iso_and_ansi_keys() {
        let codes = preset_os_codes();
        assert!(codes.contains(&OsCode::KEY_GRAVE));
        assert!(codes.contains(&OsCode::KEY_BACKSLASH));
        assert!(codes.contains(&OsCode::KEY_102ND));
        assert!(codes.contains(&OsCode::KEY_KPENTER));
        assert!(codes.contains(&OsCode::KEY_F12));
    }
}
