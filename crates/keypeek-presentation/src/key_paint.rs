//! Shared key rendering engine for the overlay and keycode pickers.

use crate::settings::{LegendMode, Settings, ThemeColor, ThemeSettings};
use keypeek_core::{BorderStyle, Heatmap, KeySpec, KeycodeKind, Label, LayoutKey};
use std::sync::Arc;

/// Border color for invalid key selection in the keymap editor.
pub const INVALID_SELECTION_BORDER: egui::Color32 = egui::Color32::from_rgb(235, 190, 40);

/// Color palette for painting a key.
#[derive(Clone, Copy)]
pub struct KeyColors {
    pub fill: egui::Color32,
    pub border: egui::Color32,
    pub border_thickness: f32,
    pub font: egui::Color32,
    pub invalid: bool,
    pub pressed: bool,
}

impl KeyColors {
    /// Creates a color palette for a pressed key.
    pub fn pressed(bg: egui::Color32, font: egui::Color32, unit: f32) -> Self {
        Self {
            fill: bg.lerp_to_gamma(egui::Color32::WHITE, 0.2),
            border: bg.lerp_to_gamma(egui::Color32::WHITE, 0.7),
            border_thickness: 0.03 * unit,
            font: font.lerp_to_gamma(egui::Color32::WHITE, 0.4),
            invalid: false,
            pressed: true,
        }
    }

    /// Returns dimmed colors for transparent and unbound keys.
    pub fn ghosted(mut self) -> Self {
        self.fill = self.fill.gamma_multiply(0.25);
        if !self.pressed {
            self.border = self.fill;
            self.border_thickness = 1.0;
        }
        self
    }

    /// Returns ghosted colors if `condition` is true.
    pub fn ghosted_if(self, condition: bool) -> Self {
        if condition {
            self.ghosted()
        } else {
            self
        }
    }

    /// Configures colors and styling for an invalid key selection in the keymap editor.
    pub fn with_invalid_selection(mut self) -> Self {
        self.border = INVALID_SELECTION_BORDER;
        self.invalid = true;
        self
    }

    /// Returns the highlight border color for hover and selection outlines.
    pub fn highlight_border(&self) -> egui::Color32 {
        self.fill.lerp_to_gamma(egui::Color32::WHITE, 0.45)
    }

    /// Returns the font color for behavior/argument strips.
    pub fn strip_font(&self, pressed: bool) -> egui::Color32 {
        if self.invalid {
            self.border.lerp_to_gamma(egui::Color32::BLACK, 0.8)
        } else if pressed {
            self.fill.lerp_to_gamma(egui::Color32::BLACK, 0.7)
        } else {
            self.font.gamma_multiply(0.7)
        }
    }

    /// Resolves the border style and stroke for rendering a key.
    pub fn border_stroke(
        &self,
        border: BorderStyle,
        pressed: bool,
        hovered: bool,
        unit: f32,
    ) -> (BorderStyle, egui::Stroke) {
        let (style, width, color) = if pressed || border == BorderStyle::None {
            (BorderStyle::Solid, self.border_thickness, self.border)
        } else {
            (border, 0.02 * unit, self.highlight_border())
        };
        let color = if hovered && !pressed {
            self.highlight_border()
        } else {
            color
        };
        (style, egui::Stroke::new(width, color))
    }
}

/// Rendering style settings for keys.
pub struct KeyPaintStyle {
    /// Key unit size in pixels.
    pub unit: f32,
    /// Text size multiplier.
    pub font_scale: f32,
    /// Single-legend display mode.
    pub single_legend: bool,
    /// Dynamic legend update mode for held modifiers.
    pub live_legends: bool,
    /// Scale text down to fit before truncating.
    pub auto_fit_before_ellipsis: bool,
    /// Color theme settings.
    pub theme: ThemeSettings,
    /// Active heatmap overlay/picker data, if enabled.
    pub heatmap: Option<Arc<Heatmap>>,
}

impl KeyPaintStyle {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            unit: settings.size as f32,
            font_scale: settings.font_size_multiplier,
            single_legend: settings.legend_mode != LegendMode::Stacked,
            live_legends: settings.legend_mode == LegendMode::SingleLive,
            auto_fit_before_ellipsis: settings.auto_fit_before_ellipsis,
            theme: settings.theme.clone(),
            heatmap: None,
        }
    }

    /// Sets the key unit size in pixels.
    pub fn with_unit(mut self, unit: f32) -> Self {
        self.unit = unit;
        self
    }

    /// Attaches an active heatmap to color keys and augment tooltips.
    pub fn with_heatmap(mut self, heatmap: Option<Arc<Heatmap>>) -> Self {
        self.heatmap = heatmap;
        self
    }

    /// Calculates font size and height for behavior and argument strips.
    fn strip_metrics(&self) -> (f32, f32) {
        let font_size = 0.55 * 0.25 * self.unit * self.font_scale;
        let strip_height = font_size * 1.4;
        (font_size, strip_height)
    }

    /// Calculates colors for a key based on its layer, kind, and pressed state.
    pub fn colors_for(
        &self,
        layer: u8,
        kind: KeycodeKind,
        desaturate: bool,
        pressed: bool,
    ) -> KeyColors {
        const DESATURATE_FACTOR: f32 = 0.7;

        const BLACK: egui::Color32 = egui::Color32::BLACK;

        let unit = self.unit;
        let mut background_color: egui::Color32 = self.theme.layer_color(layer).into();
        let mut font_color: egui::Color32 = self.theme.font_color.into();

        if pressed {
            return KeyColors::pressed(background_color, font_color, unit);
        }

        if kind == KeycodeKind::Special {
            background_color = background_color.lerp_to_gamma(BLACK, 0.6);
        } else if kind == KeycodeKind::Modifier {
            background_color = background_color.lerp_to_gamma(BLACK, 0.3);
        }

        let mut border_color = background_color.lerp_to_gamma(BLACK, 0.2);
        if desaturate && layer != 0 {
            let layer0_color: egui::Color32 = self.theme.layer_colors[0].into();
            background_color = background_color.lerp_to_gamma(layer0_color, DESATURATE_FACTOR);
            border_color = border_color.lerp_to_gamma(layer0_color, DESATURATE_FACTOR);
            font_color = font_color.gamma_multiply(1.0 - DESATURATE_FACTOR);
        }

        KeyColors {
            fill: background_color,
            border: border_color,
            border_thickness: 1.0,
            font: font_color,
            invalid: false,
            pressed: false,
        }
    }

    /// Calculates heatmap colors for a key based on its press count relative to `max_count`.
    pub fn heatmap_colors_for(
        &self,
        count: Option<u64>,
        max_count: u64,
        selected: bool,
    ) -> KeyColors {
        let alpha = self.theme.layer_colors[0].a;
        let theme_font: egui::Color32 = self.theme.font_color.into();

        let (fill, font) = match count {
            None => (
                ThemeColor::new(48, 48, 52, alpha).into(),
                theme_font.gamma_multiply(0.55),
            ),
            Some(0) => (
                ThemeColor::new(72, 72, 76, alpha).into(),
                egui::Color32::WHITE,
            ),
            Some(c) => {
                let t = if max_count <= 1 {
                    1.0
                } else {
                    ((c as f32 + 1.0).ln() / (max_count as f32 + 1.0).ln()).clamp(0.0, 1.0)
                };
                const LOW: (u8, u8, u8) = (110, 68, 45);
                const MID: (u8, u8, u8) = (215, 105, 35);
                const HIGH: (u8, u8, u8) = (235, 55, 45);
                let (r, g, b) = if t < 0.5 {
                    lerp_rgb(LOW, MID, t * 2.0)
                } else {
                    lerp_rgb(MID, HIGH, (t - 0.5) * 2.0)
                };
                (ThemeColor::new(r, g, b, alpha).into(), egui::Color32::WHITE)
            }
        };

        if selected {
            KeyColors {
                fill,
                border: egui::Color32::WHITE,
                border_thickness: 0.035 * self.unit,
                font,
                invalid: false,
                pressed: true,
            }
        } else {
            KeyColors {
                fill,
                border: fill.lerp_to_gamma(egui::Color32::BLACK, 0.25),
                border_thickness: 1.0,
                font,
                invalid: false,
                pressed: false,
            }
        }
    }
}

fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let lerp = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
}

/// Formats an integer count with comma thousands separators (e.g. `12,480`).
pub fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Appends heatmap count and percentage (or exclusion note) as a second tooltip line.
pub fn format_heatmap_tooltip(
    base_tooltip: Option<String>,
    spec: &KeySpec,
    heatmap: &Heatmap,
) -> Option<String> {
    let line2 = match heatmap.count_for(spec) {
        Some(count) => {
            let (total, _) = heatmap.stats();
            let pct = if total > 0 {
                (count as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            let noun = if count == 1 { "press" } else { "presses" };
            if keypeek_core::is_dual_role_spec(spec) {
                format!("Tap: {} {} ({pct:.1}%)", format_count(count), noun)
            } else {
                format!("{} {} ({pct:.1}%)", format_count(count), noun)
            }
        }
        None => "Excluded from heatmap (modifier / layer)".to_string(),
    };

    match base_tooltip {
        Some(base) if !base.is_empty() => Some(format!("{base}\n{line2}")),
        _ => Some(line2),
    }
}

/// Display state for a single key.
pub struct KeyDisplay<'a> {
    pub key: &'a LayoutKey,
    pub colors: KeyColors,
    pub hovered: bool,
    /// Key is pressed.
    pub pressed: bool,
    pub shift_held: bool,
    pub ralt_held: bool,
}

/// Paints a key into the given rectangle with rotation.
pub fn paint(
    ui: &egui::Ui,
    rect: egui::Rect,
    angle: f32,
    display: &KeyDisplay<'_>,
    style: &KeyPaintStyle,
) {
    let unit = style.unit;
    let rect = rect.shrink(0.06 * unit);
    let center = rect.center();
    let corner_radius = 0.1 * unit;
    let key = display.key;

    // 1. Base key background fill
    ui.painter().add(
        egui::epaint::RectShape::filled(rect, corner_radius, display.colors.fill).with_angle(angle),
    );

    // 2. Diagonal warning hatching for invalid key selections
    if display.colors.invalid {
        paint_hatching(ui, rect, corner_radius, unit, center, angle);
    }

    if display.hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let font = egui::FontId::proportional(0.25 * unit * style.font_scale);
    let galleys = generate_label_galleys(ui, display, rect, font, style);

    // 3. Legend strips: behavior on top, argument on bottom
    let strip_height = style.strip_metrics().1;
    let has_behavior = key.behavior.is_some();
    let has_argument = key.argument.is_some();

    if has_behavior {
        let strip = egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.right(), rect.top() + strip_height),
        );
        paint_strip(
            ui,
            strip,
            galleys.behavior,
            true,
            unit,
            center,
            angle,
            &display.colors,
            display.pressed,
        );
    }

    if has_argument {
        let strip = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - strip_height),
            rect.max,
        );
        paint_strip(
            ui,
            strip,
            galleys.argument,
            false,
            unit,
            center,
            angle,
            &display.colors,
            display.pressed,
        );
    }

    // 4. Primary key label / symbol text
    let draw_text = |pos, galley| {
        ui.painter().add(rotated_text_shape(
            pos,
            galley,
            display.colors.font,
            center,
            angle,
        ));
    };
    match (galleys.symbol, galleys.text) {
        (Some(symbol_galley), Some(text_galley)) => {
            let gap = 0.06 * unit;
            let total_width = symbol_galley.rect.width() + gap + text_galley.rect.width();
            let start_x = center.x - total_width * 0.5;

            let text_pos_x = start_x + gap + symbol_galley.rect.width();
            let text_pos = egui::pos2(text_pos_x, center.y - text_galley.rect.center().y);
            let sym_pos = egui::pos2(start_x, center.y - symbol_galley.rect.center().y);
            draw_text(sym_pos, symbol_galley);
            draw_text(text_pos, text_galley);
        }
        (Some(symbol_galley), None) => {
            let sym_pos = center - symbol_galley.rect.center().to_vec2();
            draw_text(sym_pos, symbol_galley);
        }
        (None, Some(text_galley)) => {
            let label_pos = center - text_galley.rect.center().to_vec2();
            draw_text(label_pos, text_galley);
        }
        _ => {}
    }

    // 5. Border and hover outline (rendered on top so strips never occlude the perimeter)
    let (border_style, border_stroke) =
        display
            .colors
            .border_stroke(key.border, display.pressed, display.hovered, unit);
    paint_border(
        ui,
        rect,
        corner_radius,
        border_stroke,
        border_style,
        unit,
        center,
        angle,
    );
}

struct LabelGalleys {
    symbol: Option<std::sync::Arc<egui::Galley>>,
    text: Option<std::sync::Arc<egui::Galley>>,
    behavior: Option<std::sync::Arc<egui::Galley>>,
    argument: Option<std::sync::Arc<egui::Galley>>,
}

/// Generates text galleys for all key legends.
fn generate_label_galleys(
    ui: &egui::Ui,
    display: &KeyDisplay<'_>,
    rect: egui::Rect,
    font: egui::FontId,
    style: &KeyPaintStyle,
) -> LabelGalleys {
    let (symbol, text) = generate_tap_galleys(ui, display, rect, font, style);
    let strip_color = display.colors.strip_font(display.pressed);
    let behavior =
        generate_strip_galley(ui, display.key.behavior.as_ref(), rect, strip_color, style);
    let argument =
        generate_strip_galley(ui, display.key.argument.as_ref(), rect, strip_color, style);
    LabelGalleys {
        symbol,
        text,
        behavior,
        argument,
    }
}

/// Creates a horizontally-centered text galley.
fn centered_galley(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob {
        halign: egui::Align::Center,
        ..Default::default()
    };
    job.append(text, 0.0, egui::TextFormat::simple(font, color));
    painter.layout_job(job)
}

fn generate_tap_galleys(
    ui: &egui::Ui,
    display: &KeyDisplay<'_>,
    rect: egui::Rect,
    font: egui::FontId,
    style: &KeyPaintStyle,
) -> (
    Option<std::sync::Arc<egui::Galley>>,
    Option<std::sync::Arc<egui::Galley>>,
) {
    let key = display.key;
    let color = display.colors.font;
    let unit = style.unit;
    let font_scale = style.font_scale;
    let create_galley =
        |text: String, fid: egui::FontId| ui.painter().layout_no_wrap(text, fid, color);
    let max_width = rect.width() * 0.85;
    let single_legend = style.single_legend;

    // Display active modifier result in live-legend mode.
    if style.live_legends {
        let live = if display.shift_held && display.ralt_held {
            key.ralt_shifted.as_ref().or(key.shifted.as_ref())
        } else if display.shift_held {
            key.shifted.as_ref()
        } else if display.ralt_held {
            key.ralt.as_ref()
        } else {
            None
        };
        if let Some(text) = live {
            return (None, Some(create_galley(text.clone(), font)));
        }
    }

    // Stack shifted character above base character in dual-legend mode.
    if !single_legend {
        if let Some(shifted) = &key.shifted {
            let text = if key.tap.is_empty() {
                shifted.clone()
            } else {
                format!("{}\n{}", shifted, key.tap.full)
            };
            return (
                None,
                Some(centered_galley(ui.painter(), &text, font, color)),
            );
        }
    }

    if let Some(symbol) = &key.symbol {
        let symbol_font = egui::FontId::proportional(0.33 * unit * font_scale);
        let symbol_galley = create_galley(symbol.clone(), symbol_font);
        let gap = 0.06 * unit;

        let candidates = [
            (!key.tap.is_empty()).then(|| key.tap.full.clone()),
            key.tap.short.clone(),
        ];
        for text in candidates.into_iter().flatten() {
            let text_galley = create_galley(text, font.clone());
            let total_width = symbol_galley.rect.width() + gap + text_galley.rect.width();
            if total_width <= max_width {
                return (Some(symbol_galley), Some(text_galley));
            }
        }

        return (Some(symbol_galley), None);
    }

    (
        None,
        fit_text_galley(
            ui,
            &key.tap.full,
            key.tap.short.as_deref(),
            font,
            color,
            egui::vec2(max_width, rect.height() * 0.85),
            style,
        ),
    )
}

/// Generates a text galley for a behavior or argument strip.
fn generate_strip_galley(
    ui: &egui::Ui,
    label: Option<&Label>,
    rect: egui::Rect,
    color: egui::Color32,
    style: &KeyPaintStyle,
) -> Option<std::sync::Arc<egui::Galley>> {
    let label = label?;
    let max_width = rect.width() * 0.85;
    let (font_size, strip_height) = style.strip_metrics();
    let strip_font = egui::FontId::proportional(font_size);
    fit_text_galley(
        ui,
        &label.full,
        label.short.as_deref(),
        strip_font,
        color,
        egui::vec2(max_width, strip_height),
        style,
    )
}

/// Formats text into a galley fitted to the maximum dimensions.
fn fit_text_galley(
    ui: &egui::Ui,
    full: &str,
    short: Option<&str>,
    font: egui::FontId,
    color: egui::Color32,
    max: egui::Vec2,
    style: &KeyPaintStyle,
) -> Option<std::sync::Arc<egui::Galley>> {
    let (max_width, max_height) = (max.x, max.y);
    let create_galley =
        |text: &str, fid: egui::FontId| centered_galley(ui.painter(), text, fid, color);
    let fits = |galley: &std::sync::Arc<egui::Galley>| {
        galley.rect.width() <= max_width && galley.rect.height() <= max_height
    };

    let full_galley = create_galley(full, font.clone());
    if fits(&full_galley) {
        return Some(full_galley);
    }

    if !full.contains('\n') && full.matches(' ').count() == 1 {
        let wrapped = full.replacen(' ', "\n", 1);
        let wrapped_galley = create_galley(&wrapped, font.clone());
        if fits(&wrapped_galley) {
            return Some(wrapped_galley);
        }
    }

    let mut truncated = if let Some(short) = short {
        let short_galley = create_galley(short, font.clone());
        if fits(&short_galley) {
            return Some(short_galley);
        }
        short.to_string()
    } else {
        full.to_string()
    };

    if style.auto_fit_before_ellipsis {
        let fit_text = short.unwrap_or(full);
        let fit_galley = create_galley(fit_text, font.clone());
        let width_scale = if fit_galley.rect.width() > 0.0 {
            max_width / fit_galley.rect.width()
        } else {
            1.0
        };
        let height_scale = if fit_galley.rect.height() > 0.0 {
            max_height / fit_galley.rect.height()
        } else {
            1.0
        };
        let scale = width_scale.min(height_scale).min(1.0);
        return Some(create_galley(
            fit_text,
            egui::FontId::proportional(font.size * scale),
        ));
    }

    while truncated.len() > 1 {
        truncated.pop();
        let truncated_with_ellipsis = format!("{}...", truncated);
        let truncated_galley = create_galley(&truncated_with_ellipsis, font.clone());
        if fits(&truncated_galley) {
            return Some(truncated_galley);
        }
    }

    None
}

/// Rotates a point clockwise around an origin by the specified angle in radians.
pub fn rotate_point(point: egui::Pos2, origin: egui::Pos2, angle_rad: f32) -> egui::Pos2 {
    if angle_rad == 0.0 {
        return point;
    }
    let (sin_a, cos_a) = angle_rad.sin_cos();
    let dx = point.x - origin.x;
    let dy = point.y - origin.y;
    egui::pos2(
        origin.x + dx * cos_a - dy * sin_a,
        origin.y + dx * sin_a + dy * cos_a,
    )
}

/// Generates a rotated rounded rectangle outline path.
fn rounded_rect_outline(
    rect: egui::Rect,
    radius: f32,
    center: egui::Pos2,
    angle: f32,
) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);
    const SEG: usize = 4;
    let corners = [
        (
            egui::pos2(rect.right() - r, rect.top() + r),
            -FRAC_PI_2,
            0.0,
        ),
        (
            egui::pos2(rect.right() - r, rect.bottom() - r),
            0.0,
            FRAC_PI_2,
        ),
        (
            egui::pos2(rect.left() + r, rect.bottom() - r),
            FRAC_PI_2,
            PI,
        ),
        (
            egui::pos2(rect.left() + r, rect.top() + r),
            PI,
            PI + FRAC_PI_2,
        ),
    ];
    let mut points = Vec::with_capacity(corners.len() * (SEG + 1) + 1);
    for (arc_center, a0, a1) in corners {
        for i in 0..=SEG {
            let t = a0 + (a1 - a0) * (i as f32 / SEG as f32);
            let p = egui::pos2(arc_center.x + r * t.cos(), arc_center.y + r * t.sin());
            points.push(rotate_point(p, center, angle));
        }
    }
    if let Some(&first) = points.first() {
        points.push(first);
    }
    points
}

/// Creates a rotated text shape.
fn rotated_text_shape(
    pos: egui::Pos2,
    galley: std::sync::Arc<egui::Galley>,
    color: egui::Color32,
    center: egui::Pos2,
    angle: f32,
) -> egui::Shape {
    egui::Shape::Text(
        egui::epaint::TextShape::new(rotate_point(pos, center, angle), galley, color)
            .with_angle(angle),
    )
}

/// Paints a behavior or argument strip along a key edge.
#[allow(clippy::too_many_arguments)]
fn paint_strip(
    ui: &egui::Ui,
    strip: egui::Rect,
    galley: Option<std::sync::Arc<egui::Galley>>,
    top: bool,
    unit: f32,
    center: egui::Pos2,
    angle: f32,
    colors: &KeyColors,
    pressed: bool,
) {
    let strip_rect =
        egui::Rect::from_center_size(rotate_point(strip.center(), center, angle), strip.size());
    let radius = (0.08 * unit) as u8;
    let corners = if top {
        egui::CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        }
    } else {
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: radius,
            se: radius,
        }
    };
    ui.painter().add(
        egui::epaint::RectShape::new(
            strip_rect,
            corners,
            colors.border,
            egui::Stroke::NONE,
            egui::StrokeKind::Outside,
        )
        .with_angle(angle),
    );
    if let Some(galley) = galley {
        let pos = strip.center() - galley.rect.center().to_vec2();
        ui.painter().add(rotated_text_shape(
            pos,
            galley,
            colors.strip_font(pressed),
            center,
            angle,
        ));
    }
}

/// Paints diagonal hatching across a key for invalid selections.
fn paint_hatching(
    ui: &egui::Ui,
    rect: egui::Rect,
    corner_radius: f32,
    unit: f32,
    center: egui::Pos2,
    angle: f32,
) {
    let stroke_color = INVALID_SELECTION_BORDER.gamma_multiply(0.65);
    let stroke_width = (0.025 * unit).max(1.0);
    let stroke = egui::Stroke::new(stroke_width, stroke_color);

    let step = (0.16 * unit).max(6.0);
    let w = rect.width();
    let h = rect.height();
    let total = w + h;

    let cutoff = corner_radius * 0.586;
    let max_c = total - cutoff;
    let mut c = ((cutoff / step).ceil() * step).max(step);

    while c <= max_c {
        let x_start = (c - h).max(0.0);
        let y_start = c.min(h);
        let x_end = c.min(w);
        let y_end = (c - w).max(0.0);

        if x_start < x_end {
            let p1 = egui::pos2(rect.left() + x_start, rect.top() + y_start);
            let p2 = egui::pos2(rect.left() + x_end, rect.top() + y_end);

            let p1_rot = rotate_point(p1, center, angle);
            let p2_rot = rotate_point(p2, center, angle);

            ui.painter()
                .add(egui::Shape::line_segment([p1_rot, p2_rot], stroke));
        }
        c += step;
    }
}

/// Paints a key border with rotation.
#[allow(clippy::too_many_arguments)]
fn paint_border(
    ui: &egui::Ui,
    rect: egui::Rect,
    corner_radius: f32,
    stroke: egui::Stroke,
    style: BorderStyle,
    unit: f32,
    center: egui::Pos2,
    angle: f32,
) {
    match style {
        BorderStyle::None | BorderStyle::Solid => {
            ui.painter().add(
                egui::epaint::RectShape::stroke(
                    rect,
                    corner_radius,
                    stroke,
                    egui::StrokeKind::Outside,
                )
                .with_angle(angle),
            );
        }
        BorderStyle::Dashed => {
            let points = rounded_rect_outline(rect, corner_radius, center, angle);
            for shape in egui::Shape::dashed_line(&points, stroke, 0.09 * unit, 0.06 * unit) {
                ui.painter().add(shape);
            }
        }
    }
}

impl From<ThemeColor> for egui::Color32 {
    fn from(color: ThemeColor) -> Self {
        egui::Color32::from_rgba_premultiplied(color.r, color.g, color.b, color.a)
    }
}

impl From<egui::Color32> for ThemeColor {
    fn from(color: egui::Color32) -> Self {
        ThemeColor::new(color.r(), color.g(), color.b(), color.a())
    }
}

pub fn to_egui_color(color: ThemeColor) -> egui::Color32 {
    color.into()
}

pub fn from_egui_color(color: egui::Color32) -> ThemeColor {
    color.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpressed_ghosted_key_has_invisible_border() {
        let bg = egui::Color32::from_rgb(100, 100, 100);
        let font = egui::Color32::WHITE;
        let unpressed = KeyColors {
            fill: bg,
            border: bg.lerp_to_gamma(egui::Color32::BLACK, 0.2),
            border_thickness: 1.0,
            font,
            invalid: false,
            pressed: false,
        };
        let ghosted = unpressed.ghosted();
        assert_eq!(ghosted.fill, bg.gamma_multiply(0.25));
        assert_eq!(ghosted.border, ghosted.fill);
        assert_eq!(ghosted.border_thickness, 1.0);

        let (style, stroke) = ghosted.border_stroke(BorderStyle::None, false, false, 60.0);
        assert_eq!(style, BorderStyle::Solid);
        assert_eq!(stroke.color, ghosted.fill);
        assert_eq!(stroke.width, 1.0);
    }

    #[test]
    fn pressed_ghosted_key_retains_selection_border() {
        let bg = egui::Color32::from_rgb(100, 100, 100);
        let font = egui::Color32::WHITE;
        let unit = 60.0;
        let pressed = KeyColors::pressed(bg, font, unit);
        let expected_border = pressed.border;
        let expected_thickness = pressed.border_thickness;

        let ghosted = pressed.ghosted();
        assert_eq!(ghosted.fill, pressed.fill.gamma_multiply(0.25));
        assert_eq!(ghosted.border, expected_border);
        assert_eq!(ghosted.border_thickness, expected_thickness);
        assert_ne!(ghosted.border, ghosted.fill);

        let (style, stroke) = ghosted.border_stroke(BorderStyle::None, true, false, unit);
        assert_eq!(style, BorderStyle::Solid);
        assert_eq!(stroke.color, expected_border);
        assert_eq!(stroke.width, expected_thickness);
    }

    #[test]
    fn heatmap_colors_separate_states_and_increase_monotonically() {
        let style = KeyPaintStyle::from_settings(&Settings::default()).with_unit(60.0);

        let excluded = style.heatmap_colors_for(None, 100, false);
        let unused = style.heatmap_colors_for(Some(0), 100, false);
        let low = style.heatmap_colors_for(Some(1), 100, false);
        let mid = style.heatmap_colors_for(Some(10), 100, false);
        let high = style.heatmap_colors_for(Some(100), 100, false);

        assert_ne!(excluded.fill, unused.fill);
        assert_ne!(unused.fill, low.fill);
        assert_ne!(low.fill, mid.fill);
        assert_ne!(mid.fill, high.fill);

        // Red channel increases monotonically from low -> mid -> high
        assert!(low.fill.r() < mid.fill.r());
        assert!(mid.fill.r() < high.fill.r());

        // Excluded keys have dimmed font, active/unused keys use white font
        assert_eq!(unused.font, egui::Color32::WHITE);
        assert_eq!(high.font, egui::Color32::WHITE);
        assert!(excluded.font.a() < egui::Color32::WHITE.a());

        // Selected keeps fill unchanged and draws thick white border
        let selected = style.heatmap_colors_for(Some(10), 100, true);
        assert_eq!(selected.fill, mid.fill);
        assert_eq!(selected.border, egui::Color32::WHITE);
        assert!((selected.border_thickness - 0.035 * 60.0).abs() < 1e-4);
        assert!(selected.pressed);
    }

    #[test]
    fn format_count_and_tooltip_cover_regular_dual_role_and_excluded() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(42), "42");
        assert_eq!(format_count(1_000), "1,000");
        assert_eq!(format_count(12_480), "12,480");
        assert_eq!(format_count(1_234_567), "1,234,567");

        let hm = Heatmap::new();
        let a = KeySpec::KeyPress {
            key: keypeek_core::HidKey::keyboard(0x04),
            modifiers: keypeek_core::Modifiers::default(),
        };
        let b = KeySpec::KeyPress {
            key: keypeek_core::HidKey::keyboard(0x05),
            modifiers: keypeek_core::Modifiers::default(),
        };
        hm.record(a.clone());
        hm.record(b.clone());
        hm.record(b.clone());
        hm.record(b.clone());

        assert_eq!(
            format_heatmap_tooltip(Some("A".to_string()), &a, &hm),
            Some("A\n1 press (25.0%)".to_string())
        );

        let mt_b = KeySpec::ModTap {
            hold: keypeek_core::Modifiers {
                ctrl: true,
                ..Default::default()
            },
            tap: keypeek_core::HidKey::keyboard(0x05),
            tap_modifiers: keypeek_core::Modifiers::default(),
        };
        assert_eq!(
            format_heatmap_tooltip(Some("MT(Ctrl, B)".to_string()), &mt_b, &hm),
            Some("MT(Ctrl, B)\nTap: 3 presses (75.0%)".to_string())
        );

        let lshift = KeySpec::KeyPress {
            key: keypeek_core::HidKey::keyboard(0xE1),
            modifiers: keypeek_core::Modifiers::default(),
        };
        assert_eq!(
            format_heatmap_tooltip(Some("Left Shift".to_string()), &lshift, &hm),
            Some("Left Shift\nExcluded from heatmap (modifier / layer)".to_string())
        );
    }
}
