//! A small text renderer: outlines from the font, exact area coverage, and
//! light vertical fitting so small text stays sharp on ordinary monitors.
//! Scripts the bundled fonts don't have are left to Windows.

use crate::hash::{Fast, Map};
use std::cell::Cell;
use std::hash::Hasher;
use std::rc::Rc;
use ttf_parser::{Face as Font, GlyphId, OutlineBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Regular,
    Medium,
    SemiBold,
    Mono,
    MonoMedium,
}

#[derive(Clone, Copy)]
pub struct Style {
    pub face: Face,
    pub size: f32,
    /// Letter spacing in em.
    pub track: f32,
}

impl Style {
    pub const fn new(face: Face, size: f32, track: f32) -> Self {
        Style { face, size, track }
    }
}

/// Coverage of one glyph, positioned relative to the pen.
#[derive(Default)]
pub struct Mask {
    pub left: i32,
    pub top: i32,
    pub w: i32,
    pub h: i32,
    pub data: Box<[u8]>,
}

pub struct Placed {
    pub font: u8,
    pub id: GlyphId,
    pub x: f32,
}

impl Placed {
    /// Whether this is a single letter, which never gets very wide.
    pub fn letter(&self) -> bool {
        self.font != FOREIGN
    }
}

pub struct Run {
    pub glyphs: Box<[Placed]>,
    pub width: f32,
    /// Size of the letters in device pixels.
    pub px: f32,
    pub key: u64,
    used: Cell<u32>,
}

/// Marks a whole piece of text that Windows drew, instead of one letter.
const FOREIGN: u8 = 255;

/// Draws text at a size in pixels. Returns its coverage and width.
pub type Spell = fn(&str, f32) -> Option<(Mask, f32)>;

static KERN: &[u8] = include_bytes!("../assets/fonts/kern.bin");
/// Shared heights of the Geist family, in thousandths of the size.
const X_HEIGHT: f32 = 531.0;
const CAP_HEIGHT: f32 = 710.0;
const OVERSHOOT: f32 = 16.0;

pub struct TextEngine {
    fonts: Vec<Font<'static>>,
    spell: Option<Spell>,
    /// What `spell` has drawn so far, and which text and width each one is.
    pictures: Vec<Rc<Mask>>,
    drawn: Map<u64, (u16, f32)>,
    masks: Map<u64, Rc<Mask>>,
    runs: Map<u64, Rc<Run>>,
    frame: u32,
}

macro_rules! font {
    ($name:literal) => {
        Font::parse(include_bytes!(concat!("../assets/fonts/", $name)), 0).expect("bundled font")
    };
}

fn kern(l: char, r: char) -> f32 {
    if !l.is_ascii() || !r.is_ascii() {
        return 0.0;
    }
    let key = (l as u8, r as u8);
    let (mut lo, mut hi) = (0, KERN.len() / 3);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = &KERN[mid * 3..mid * 3 + 3];
        match (at[0], at[1]).cmp(&key) {
            std::cmp::Ordering::Equal => return at[2] as i8 as f32,
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
        }
    }
    0.0
}

/// Invisible joiners, direction marks and the like.
fn invisible(c: char) -> bool {
    c.is_control() || matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFE00..=0xFE0F | 0xFEFF)
}

fn right_to_left(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Length of the text at the start of `s` that `font` can't draw, up to the
/// next word it can.
fn foreign(s: &str, font: &Font) -> usize {
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if font.glyph_index(c).is_none() {
            end = i + c.len_utf8();
        } else if !c.is_whitespace() {
            break;
        }
    }
    end
}

impl TextEngine {
    /// `spell` is only asked for text that needs letters the bundled fonts lack.
    pub fn new(spell: Option<Spell>) -> Self {
        TextEngine {
            fonts: vec![
                font!("Geist-Regular.ttf"),
                font!("Geist-Medium.ttf"),
                font!("Geist-SemiBold.ttf"),
                font!("GeistMono-Regular.ttf"),
                font!("GeistMono-Medium.ttf"),
            ],
            spell,
            pictures: Vec::new(),
            drawn: Map::default(),
            masks: Map::default(),
            runs: Map::default(),
            frame: 0,
        }
    }

    /// Call once per frame. Forgets text that hasn't been on screen lately.
    pub fn tidy(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        if self.runs.len() > 500 {
            let now = self.frame;
            self.runs.retain(|_, r| now.wrapping_sub(r.used.get()) < 200);
        }
        if self.runs.len() > 1500 || self.pictures.len() > 300 {
            self.runs.clear();
            self.pictures.clear();
            self.drawn.clear();
        }
        if self.masks.len() > 1500 {
            self.masks.clear();
        }
    }

    /// Drops every cached shape. They come back on demand.
    pub fn forget(&mut self) {
        self.masks = Map::default();
        self.runs = Map::default();
        self.pictures = Vec::new();
        self.drawn = Map::default();
    }

    /// Has Windows draw a piece of text. Returns which picture it became and
    /// how wide it is.
    fn picture(&mut self, s: &str, px: f32) -> Option<(u16, f32)> {
        let mut h = Fast::default();
        h.write_u32(px.to_bits());
        h.write(s.as_bytes());
        let key = h.finish();
        if let Some(p) = self.drawn.get(&key) {
            return Some(*p);
        }
        let (mask, width) = self.spell?(s, px)?;
        let id = self.pictures.len() as u16;
        self.pictures.push(Rc::new(mask));
        self.drawn.insert(key, (id, width));
        Some((id, width))
    }

    pub fn run(&mut self, st: Style, px: f32, s: &str) -> Rc<Run> {
        let mut h = Fast::default();
        h.write_u32(px.to_bits() ^ (st.track.to_bits().rotate_left(7)));
        h.write_u8(st.face as u8);
        h.write(s.as_bytes());
        let key = h.finish();
        let frame = self.frame;
        if let Some(r) = self.runs.get(&key) {
            r.used.set(frame);
            return r.clone();
        }
        let mono = matches!(st.face, Face::Mono | Face::MonoMedium);
        let mut glyphs = Vec::with_capacity(s.len());
        let (mut x, mut last) = (0.0f32, '\0');
        // One letter of Arabic or Hebrew changes how the whole line runs.
        let whole = s.chars().any(right_to_left);
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            let f = &self.fonts[st.face as usize];
            let id = f.glyph_index(c).filter(|_| !whole);
            if id.is_none() && !invisible(c) {
                let end = if whole { rest.len() } else { foreign(rest, f) };
                if let Some((id, width)) = self.picture(&rest[..end], px) {
                    glyphs.push(Placed { font: FOREIGN, id: GlyphId(id), x });
                    x += width + st.track * px;
                    last = '\0';
                    rest = &rest[end..];
                    continue;
                }
            }
            rest = &rest[c.len_utf8()..];
            // Invisible joiners and direction marks have no shape of their own.
            if invisible(c) {
                continue;
            }
            let f = &self.fonts[st.face as usize];
            let id = id.unwrap_or(GlyphId(0));
            let em = px / f.units_per_em() as f32;
            if !mono {
                x += kern(last, c) * px / 1000.0;
            }
            glyphs.push(Placed { font: st.face as u8, id, x });
            x += f.glyph_hor_advance(id).unwrap_or(0) as f32 * em + st.track * px;
            last = c;
        }
        let run = Rc::new(Run {
            width: if glyphs.is_empty() { 0.0 } else { x - st.track * px },
            glyphs: glyphs.into_boxed_slice(),
            px,
            key,
            used: Cell::new(frame),
        });
        self.runs.insert(key, run.clone());
        run
    }

    /// `sub` is the pen's position inside its pixel, in quarters.
    pub fn mask(&mut self, font: u8, id: GlyphId, px: f32, sub: u8) -> Rc<Mask> {
        if font == FOREIGN {
            return self.pictures.get(id.0 as usize).cloned().unwrap_or_default();
        }
        let key = (px.to_bits() as u64) << 32 | (font as u64) << 24 | (sub as u64) << 16 | id.0 as u64;
        if let Some(m) = self.masks.get(&key) {
            return m.clone();
        }
        let m = Rc::new(rasterize(&self.fonts[font as usize], id, px, sub as f32 / 4.0));
        self.masks.insert(key, m.clone());
        m
    }

    pub fn width(&mut self, st: Style, s: &str, scale: f32) -> f32 {
        self.run(st, st.size * scale, s).width / scale
    }

    /// Shortens `s` with an ellipsis until it fits in `max` logical pixels.
    pub fn fit<'s>(&mut self, st: Style, s: &'s str, max: f32, scale: f32) -> std::borrow::Cow<'s, str> {
        // Nothing this long can fit, so don't measure all of it.
        let cap = (max.max(0.0) / st.size * 6.0) as usize + 8;
        let end = s.char_indices().nth(cap).map_or(s.len(), |(i, _)| i);
        if end == s.len() && self.width(st, s, scale) <= max {
            return s.into();
        }
        let ends: Vec<usize> = s[..end].char_indices().map(|(i, _)| i).chain(Some(end)).collect();
        let (mut lo, mut hi) = (0, ends.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.width(st, &format!("{}…", s[..ends[mid]].trim_end()), scale) <= max {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        format!("{}…", s[..ends[lo]].trim_end()).into()
    }
}

/// Moves outline heights so letters sit on whole pixels: the baseline, the
/// top of lowercase and the top of capitals.
struct Fit {
    em: f32,
    x: f32,
    cap: f32,
    flat: bool,
}

impl Fit {
    fn y(&self, y: f32) -> f32 {
        if !self.flat {
            return y * self.cap / CAP_HEIGHT;
        }
        let xo = X_HEIGHT + OVERSHOOT;
        if y < -OVERSHOOT {
            (y + OVERSHOOT) * self.em
        } else if y <= 0.0 {
            0.0
        } else if y < X_HEIGHT {
            y * self.x / X_HEIGHT
        } else if y <= xo {
            self.x
        } else if y < CAP_HEIGHT {
            self.x + (y - xo) * (self.cap - self.x) / (CAP_HEIGHT - xo)
        } else if y <= CAP_HEIGHT + OVERSHOOT {
            self.cap
        } else {
            self.cap + (y - CAP_HEIGHT - OVERSHOOT) * self.em
        }
    }
}

/// Outline flattened to line segments, y pointing down.
struct Pen {
    fit: Fit,
    dx: f32,
    start: (f32, f32),
    at: (f32, f32),
    lines: Vec<[f32; 4]>,
}

impl Pen {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.fit.em + self.dx, -self.fit.y(y))
    }
    fn to(&mut self, p: (f32, f32)) {
        self.lines.push([self.at.0, self.at.1, p.0, p.1]);
        self.at = p;
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = self.p(x, y);
        self.start = self.at;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at, self.p(x1, y1), self.p(x, y));
        let bend = (a.0 - 2.0 * b.0 + c.0).hypot(a.1 - 2.0 * b.1 + c.1);
        let n = (1.0 + (bend * 2.0).sqrt()).ceil().min(16.0) as i32;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let m = |p: f32, q: f32, r: f32| {
                let (u, v) = (p + (q - p) * t, q + (r - q) * t);
                u + (v - u) * t
            };
            self.to((m(a.0, b.0, c.0), m(a.1, b.1, c.1)));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.at, self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        let bend = (a.0 - b.0).hypot(a.1 - b.1) + (b.0 - c.0).hypot(b.1 - c.1) + (c.0 - d.0).hypot(c.1 - d.1);
        let n = (2.0 + bend.sqrt()).ceil().min(24.0) as i32;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let m = |p: f32, q: f32, r: f32, s: f32| {
                u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s
            };
            self.to((m(a.0, b.0, c.0, d.0), m(a.1, b.1, c.1, d.1)));
        }
    }
    fn close(&mut self) {
        self.to(self.start);
    }
}

fn rasterize(font: &Font, id: GlyphId, px: f32, sub: f32) -> Mask {
    let em = px / font.units_per_em() as f32;
    let fit = Fit {
        em,
        x: (X_HEIGHT * em).round().max(1.0),
        cap: (CAP_HEIGHT * em).round().max(1.0),
        flat: px < 30.0,
    };
    let mut pen = Pen { fit, dx: sub, start: (0.0, 0.0), at: (0.0, 0.0), lines: Vec::with_capacity(64) };
    // All fonts in here are of this kind. Asking for any kind would bring along
    // the code for the others.
    if let Some(shapes) = &font.tables().glyf {
        shapes.outline(id, &mut pen);
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for l in &pen.lines {
        x0 = x0.min(l[0]).min(l[2]);
        x1 = x1.max(l[0]).max(l[2]);
        y0 = y0.min(l[1]).min(l[3]);
        y1 = y1.max(l[1]).max(l[3]);
    }
    if pen.lines.is_empty() || x1 - x0 > 4096.0 || y1 - y0 > 4096.0 {
        return Mask::default();
    }
    let (left, top) = (x0.floor(), y0.floor());
    let (w, h) = ((x1.ceil() - left) as usize + 2, (y1.ceil() - top) as usize + 1);
    let mut acc = vec![0f32; w * h];
    for l in &pen.lines {
        edge(&mut acc, w, h, l[0] - left, l[1] - top, l[2] - left, l[3] - top);
    }
    let mut data = Vec::with_capacity(w * h);
    for row in acc.chunks_exact(w) {
        let mut sum = 0.0;
        for v in row {
            sum += v;
            data.push((sum.abs().min(1.0) * 255.0 + 0.5) as u8);
        }
    }
    Mask { left: left as i32, top: top as i32, w: w as i32, h: h as i32, data: data.into_boxed_slice() }
}

/// Adds the signed area one edge contributes to each pixel it crosses. Summed
/// along a row, that gives exact coverage.
fn edge(acc: &mut [f32], w: usize, h: usize, ax: f32, ay: f32, bx: f32, by: f32) {
    if ay == by {
        return;
    }
    let (dir, ax, ay, bx, by) = if ay < by { (1.0, ax, ay, bx, by) } else { (-1.0, bx, by, ax, ay) };
    let slope = (bx - ax) / (by - ay);
    let mut x = ax;
    for y in ay as usize..(by.ceil() as usize).min(h) {
        let row = &mut acc[y * w..(y + 1) * w];
        let dy = ((y + 1) as f32).min(by) - (y as f32).max(ay);
        let next = x + slope * dy;
        let d = dy * dir;
        let (lo, hi) = if x < next { (x, next) } else { (next, x) };
        let (first, last) = (lo.floor(), hi.ceil());
        let (i, j) = (first as usize, last as usize);
        if j <= i + 1 {
            let mid = 0.5 * (x + next) - first;
            row[i] += d * (1.0 - mid);
            row[i + 1] += d * mid;
        } else {
            let s = 1.0 / (hi - lo);
            let f = lo - first;
            let a0 = 0.5 * s * (1.0 - f) * (1.0 - f);
            let g = hi - last + 1.0;
            let am = 0.5 * s * g * g;
            row[i] += d * a0;
            if j == i + 2 {
                row[i + 1] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - f);
                row[i + 1] += d * (a1 - a0);
                for v in &mut row[i + 2..j - 1] {
                    *v += d * s;
                }
                let a2 = a1 + (j - i - 3) as f32 * s;
                row[j - 1] += d * (1.0 - a2 - am);
            }
            row[j] += d * am;
        }
        x = next;
    }
}
