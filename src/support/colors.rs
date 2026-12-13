//! Accent colours made readable. Mirrored in resources/js/lib/colors.ts for the live preview;
//! a test there and one here pin the same outputs.

pub const PRESETS: [(&str, &str); 6] = [
    ("emerald", "#10b981"),
    ("sky", "#0ea5e9"),
    ("violet", "#7c3aed"),
    ("rose", "#e11d48"),
    ("amber", "#f59e0b"),
    ("zinc", "#a1a1aa"),
];

const WHITE: [f64; 3] = [1.0, 1.0, 1.0];
const INK_DARK: [f64; 3] = [24.0 / 255.0, 24.0 / 255.0, 27.0 / 255.0];
/// The darkest surface accent text sits on in each theme (surface-2).
const DARK_SURFACE: [f64; 3] = [27.0 / 255.0, 27.0 / 255.0, 31.0 / 255.0];
const LIGHT_SURFACE: [f64; 3] = [240.0 / 255.0, 240.0 / 255.0, 242.0 / 255.0];

/// Everything the panel derives from one accent.
#[derive(Debug, PartialEq)]
pub struct Accent {
    /// Fill for buttons and dots, nudged until its label reads at 4.5:1.
    pub fill: String,
    /// Label colour on the fill.
    pub label: String,
    /// Accent used as text or lines, per theme.
    pub ink_dark: String,
    pub ink_light: String,
}

pub fn hex_for(accent: &str) -> &str {
    PRESETS
        .iter()
        .find(|(name, _)| *name == accent)
        .map_or(accent, |(_, hex)| hex)
}

pub fn accent(accent: &str) -> Accent {
    let base = parse(hex_for(accent)).unwrap_or([16.0 / 255.0, 185.0 / 255.0, 129.0 / 255.0]);

    let mut fill = base;
    let label = loop {
        if contrast(fill, INK_DARK) >= 4.5 {
            break INK_DARK;
        }
        if contrast(fill, WHITE) >= 4.5 {
            break WHITE;
        }
        fill = mix(fill, [0.0, 0.0, 0.0], 0.06);
    };

    Accent {
        fill: format_hex(fill),
        label: format_hex(label),
        ink_dark: format_hex(readable(base, DARK_SURFACE, WHITE)),
        ink_light: format_hex(readable(base, LIGHT_SURFACE, [0.0, 0.0, 0.0])),
    }
}

fn readable(mut color: [f64; 3], surface: [f64; 3], toward: [f64; 3]) -> [f64; 3] {
    for _ in 0..40 {
        if contrast(color, surface) >= 4.5 {
            break;
        }
        color = mix(color, toward, 0.08);
    }
    color
}

fn parse(hex: &str) -> Option<[f64; 3]> {
    let hex = hex.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let channel = |i: usize| {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    };
    Some([channel(0)?, channel(2)?, channel(4)?])
}

fn format_hex(color: [f64; 3]) -> String {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(color[0]), byte(color[1]), byte(color[2]))
}

fn mix(a: [f64; 3], b: [f64; 3], amount: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * amount)
}

fn luminance(color: [f64; 3]) -> f64 {
    let linear = |c: f64| {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_derived_colour_reads_at_four_and_a_half_to_one() {
        for input in ["emerald", "violet", "rose", "#000000", "#ffff00", "#ffffff", "#808080"] {
            let a = accent(input);
            let get = |hex: &str| parse(hex).unwrap();
            assert!(contrast(get(&a.fill), get(&a.label)) >= 4.5, "{input} label");
            assert!(contrast(get(&a.ink_dark), DARK_SURFACE) >= 4.5, "{input} dark ink");
            assert!(contrast(get(&a.ink_light), LIGHT_SURFACE) >= 4.5, "{input} light ink");
        }
    }

    #[test]
    fn the_default_accent_gets_a_dark_label() {
        assert_eq!(
            accent("emerald"),
            Accent {
                fill: "#10b981".into(),
                label: "#18181b".into(),
                ink_dark: "#10b981".into(),
                ink_light: "#0b7a55".into(),
            }
        );
    }
}
