//! Six palettes. Each keeps to neutrals plus one accent, and the accent only
//! appears on the button that does something.

use crate::gfx::{hex, Rgb};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub bg: Rgb,
    /// Boxes and menus.
    pub panel: Rgb,
    pub hover: Rgb,
    pub select: Rgb,
    /// The pill on the sorted column, and what meters fill up.
    pub raised: Rgb,
    pub line: Rgb,
    pub edge: Rgb,
    pub text: Rgb,
    pub text2: Rgb,
    pub text3: Rgb,
    /// Chart lines and meters.
    pub ink: Rgb,
    /// Below a chart line.
    pub fill: Rgb,
    pub accent: Rgb,
    pub accent_hot: Rgb,
    pub on_accent: Rgb,
    /// Dims the window behind the setup panel.
    pub shade: Rgb,
}

pub struct Theme {
    pub name: &'static str,
    pub key: &'static str,
    pub light: bool,
    pub pal: Palette,
}

macro_rules! pal {
    ($($f:ident $v:literal),* $(,)?) => { Palette { $($f: hex($v)),* } };
}

pub const THEMES: [Theme; 6] = [
    Theme {
        name: "Brown Sugar",
        key: "brown-sugar",
        light: false,
        pal: pal! {
            bg 0x1B1511, panel 0x231B16, hover 0x2A211A, select 0x3B2E25, raised 0x35291F, line 0x3A2E26, edge 0x5A493C,
            text 0xF6F2EB, text2 0xBBAFA2, text3 0x978B7E, ink 0xE3D6C6, fill 0x34281F,
            accent 0xF0AE58, accent_hot 0xF7BF76, on_accent 0x1C1207, shade 0x0E0A08,
        },
    },
    Theme {
        name: "Black Sesame",
        key: "black-sesame",
        light: false,
        pal: pal! {
            bg 0x111111, panel 0x171717, hover 0x1F1F1F, select 0x2E2E2D, raised 0x292929, line 0x2B2B2B, edge 0x494948,
            text 0xF4F4F2, text2 0xABABA8, text3 0x888885, ink 0xD8D8D5, fill 0x252525,
            accent 0xF1F1EE, accent_hot 0xFFFFFF, on_accent 0x131313, shade 0x080808,
        },
    },
    Theme {
        name: "Matcha",
        key: "matcha",
        light: false,
        pal: pal! {
            bg 0x11150E, panel 0x181D14, hover 0x1D2418, select 0x2C3625, raised 0x283122, line 0x2B3325, edge 0x48543D,
            text 0xF1F4EA, text2 0xA8B19B, text3 0x858F79, ink 0xD2DBC3, fill 0x273020,
            accent 0xB5CE7C, accent_hot 0xC5DB92, on_accent 0x141A08, shade 0x090B08,
        },
    },
    Theme {
        name: "Strawberry",
        key: "strawberry",
        light: false,
        pal: pal! {
            bg 0x1C1214, panel 0x25181B, hover 0x2C1D20, select 0x3E2A2E, raised 0x372529, line 0x3C292D, edge 0x5F454B,
            text 0xF7F0EF, text2 0xBCABAC, text3 0x9B8A8C, ink 0xE8D5D4, fill 0x36252A,
            accent 0xF29A97, accent_hot 0xF8B0AC, on_accent 0x200C0C, shade 0x0E090A,
        },
    },
    Theme {
        name: "Butterfly Pea",
        key: "butterfly-pea",
        light: false,
        pal: pal! {
            bg 0x0F1419, panel 0x151D25, hover 0x19222B, select 0x263441, raised 0x22303B, line 0x26323D, edge 0x41525F,
            text 0xEEF2F5, text2 0xA3AFB9, text3 0x7E8B97, ink 0xCAD7E0, fill 0x1F2B36,
            accent 0x9CC3DC, accent_hot 0xB3D3E7, on_accent 0x08151E, shade 0x080A0D,
        },
    },
    Theme {
        name: "Milk Foam",
        key: "milk-foam",
        light: true,
        pal: pal! {
            bg 0xF9F9F8, panel 0xFFFFFF, hover 0xEEECE9, select 0xDDD7CF, raised 0xECE9E5, line 0xE3E0DB, edge 0xC4BFB7,
            text 0x1D1A17, text2 0x574F47, text3 0x6F685F, ink 0x4A423A, fill 0xEFEBE4,
            accent 0x7A4A1E, accent_hot 0x8C5827, on_accent 0xFFFBF5, shade 0x3A342D,
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Rgb) -> f32 {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
    }
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (a, b) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (a + 0.05) / (b + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        for t in &THEMES {
            let p = &t.pal;
            for (what, ink, on, min) in [
                ("text", p.text, p.select, 10.0),
                ("text2", p.text2, p.select, 5.0),
                ("text3 on bg", p.text3, p.bg, 4.6),
                ("text3 on panel", p.text3, p.panel, 4.5),
                ("text3 on hover", p.text3, p.hover, 4.5),
                ("button", p.on_accent, p.accent, 7.0),
                ("accent", p.accent, p.bg, 6.0),
                ("chart", p.ink, p.fill, 7.0),
                ("meter", p.ink, p.raised, 7.0),
                // Selected has to stand clear of merely pointed at.
                ("selected", p.select, p.hover, 1.18),
            ] {
                let c = contrast(ink, on);
                assert!(c >= min, "{} {what}: {c:.2} < {min}", t.name);
            }
        }
    }
}
