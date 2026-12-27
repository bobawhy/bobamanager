//! Software drawing. The app never creates a GPU device or loads a graphics
//! driver of its own, and it keeps no copy of the window either.
//!
//! The interface code runs once per frame and only records shapes. Each shape
//! leaves a mark on the small cells of the window it covers. Cells whose marks
//! match the last frame are left alone, and the recorded shapes are then
//! painted into just the areas that differ.

use crate::hash;
use crate::text::{Placed, Run};
pub use crate::text::{Face, Style, TextEngine};
use crate::theme::{Palette, THEMES};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// The way Windows bitmaps store it.
    pub const fn px(self) -> u32 {
        (self.0 as u32) << 16 | (self.1 as u32) << 8 | self.2 as u32
    }
}

pub const fn hex(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0) + 0.5) as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// `a` runs from 0 to 256.
#[inline(always)]
fn blend(d: u32, s: u32, a: u32) -> u32 {
    let n = 256 - a;
    let rb = ((d & 0xFF00FF) * n + (s & 0xFF00FF) * a) >> 8;
    let g = ((d & 0x00FF00) * n + (s & 0x00FF00) * a) >> 8;
    (rb & 0xFF00FF) | (g & 0x00FF00)
}

fn strength(a: f32) -> u32 {
    (a.clamp(0.0, 1.0) * 256.0 + 0.5) as u32
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn mid(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn shift(&self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// Whole device pixels, right and bottom exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Px {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Px {
    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }
    pub fn empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn and(&self, o: &Px) -> Px {
        Px { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    fn or(&self, o: &Px) -> Px {
        Px { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn area(&self) -> i64 {
        self.w().max(0) as i64 * self.h().max(0) as i64
    }
}

/// What each cell of the window held last frame, and holds now.
#[derive(Default)]
struct Cells {
    w: i32,
    h: i32,
    cw: i32,
    ch: i32,
    nx: i32,
    now: Vec<u64>,
    old: Vec<u64>,
    all: bool,
}

impl Cells {
    /// Starts a frame. A new size redraws everything.
    fn begin(&mut self, w: i32, h: i32, scale: f32) {
        let (cw, ch) = (((48.0 * scale) as i32).max(8), ((16.0 * scale) as i32).max(4));
        if (w, h, cw, ch) != (self.w, self.h, self.cw, self.ch) {
            (self.w, self.h, self.cw, self.ch) = (w, h, cw, ch);
            self.nx = (w.max(1) + cw - 1) / cw;
            let n = (self.nx * ((h.max(1) + ch - 1) / ch)) as usize;
            self.now = vec![0; n];
            self.old = vec![0; n];
            self.all = true;
        }
        self.now.fill(0);
    }

    fn mark(&mut self, r: Px, key: u64) {
        for cy in r.y0 / self.ch..=(r.y1 - 1) / self.ch {
            let row = (cy * self.nx) as usize;
            for c in &mut self.now[row + (r.x0 / self.cw) as usize..=row + ((r.x1 - 1) / self.cw) as usize] {
                *c = (c.rotate_left(5) ^ key).wrapping_mul(hash::K);
            }
        }
    }

    /// Ends the frame and lists the areas that need painting.
    fn changed(&mut self) -> Vec<Px> {
        let whole = Px { x0: 0, y0: 0, x1: self.w, y1: self.h };
        let mut out: Vec<Px> = Vec::new();
        if std::mem::take(&mut self.all) {
            out.push(whole);
        } else {
            for (cy, (now, old)) in self.now.chunks(self.nx as usize).zip(self.old.chunks(self.nx as usize)).enumerate() {
                if now == old {
                    continue;
                }
                let mut cx = 0;
                while cx < now.len() {
                    if now[cx] == old[cx] {
                        cx += 1;
                        continue;
                    }
                    let from = cx;
                    while cx < now.len() && now[cx] != old[cx] {
                        cx += 1;
                    }
                    let (cy, x0, x1) = (cy as i32, from as i32 * self.cw, cx as i32 * self.cw);
                    let r = Px { x0, y0: cy * self.ch, x1, y1: (cy + 1) * self.ch };
                    // Extend a matching run from the row above.
                    match out.iter_mut().find(|p| p.y1 == r.y0 && p.x0 == r.x0 && p.x1 == r.x1) {
                        Some(p) => p.y1 = r.y1,
                        None => out.push(r),
                    }
                }
            }
            join(&mut out);
        }
        std::mem::swap(&mut self.now, &mut self.old);
        out.iter_mut().for_each(|r| *r = r.and(&whole));
        out.retain(|r| !r.empty());
        out
    }
}

/// The soft edge of a circle that grows across the window. The new look is
/// inside, the old one outside.
pub struct Edge {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub soft: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Old,
    New,
    Both,
}

impl Edge {
    pub fn side(&self, a: &Px) -> Side {
        let near = |v: f32, from: i32, to: i32| (from as f32 - v).max(v - to as f32).max(0.0);
        let far = |v: f32, from: i32, to: i32| (v - from as f32).abs().max((to as f32 - v).abs());
        if near(self.x, a.x0, a.x1).hypot(near(self.y, a.y0, a.y1)) >= self.r {
            Side::Old
        } else if far(self.x, a.x0, a.x1).hypot(far(self.y, a.y0, a.y1)) <= self.r - self.soft {
            Side::New
        } else {
            Side::Both
        }
    }

    /// Lets `old` show through `new` wherever the circle hasn't got to yet.
    pub fn blend(&self, a: Px, new: &mut [u32], old: &[u32]) {
        let w = a.w() as usize;
        for (y, (new, old)) in (a.y0..a.y1).zip(new.chunks_exact_mut(w).zip(old.chunks_exact(w))) {
            let dy = y as f32 + 0.5 - self.y;
            for (x, (n, o)) in (a.x0..a.x1).zip(new.iter_mut().zip(old)) {
                let dx = x as f32 + 0.5 - self.x;
                let t = ((self.r - (dx * dx + dy * dy).sqrt()) / self.soft).clamp(0.0, 1.0);
                *n = blend(*o, *n, (t * t * (3.0 - 2.0 * t) * 256.0) as u32);
            }
        }
    }
}

/// Joins areas that are close together. Handing one to Windows costs about as
/// much as painting this many pixels, so that's how much a join may waste.
fn join(areas: &mut Vec<Px>) {
    const HANDOVER: i64 = 7000;
    loop {
        let before = areas.len();
        let mut out: Vec<Px> = Vec::with_capacity(before);
        for r in areas.drain(..) {
            let waste = |o: &Px| o.or(&r).area() - o.area() - r.area();
            match out.iter_mut().map(|o| (waste(o), o)).min_by_key(|x| x.0) {
                Some((w, o)) if w < HANDOVER => *o = o.or(&r),
                _ => out.push(r),
            }
        }
        *areas = out;
        if areas.len() == before {
            return;
        }
    }
}

/// A square picture already reduced to its on-screen size: straight color
/// with coverage in the top byte.
pub struct Icon {
    pub size: u32,
    key: u64,
    px: Box<[u32]>,
}

impl Icon {
    /// Averages a square BGRA bitmap down to `to` pixels. A radius above zero
    /// rounds the corners.
    pub fn scaled(src: &[u8], from: u32, to: u32, radius: f32) -> Icon {
        let step = from as f32 / to.max(1) as f32;
        let half = to as f32 / 2.0;
        let mut px = Vec::with_capacity((to * to) as usize);
        let mut key = to as u64;
        for y in 0..to {
            for x in 0..to {
                let (x0, y0) = (x as f32 * step, y as f32 * step);
                let (x1, y1) = ((x0 + step).min(from as f32), (y0 + step).min(from as f32));
                let (mut c, mut alpha, mut area) = ([0f32; 3], 0f32, 0f32);
                for sy in y0 as u32..(y1.ceil() as u32).min(from) {
                    let hy = (y1.min(sy as f32 + 1.0) - y0.max(sy as f32)).max(0.0);
                    for sx in x0 as u32..(x1.ceil() as u32).min(from) {
                        let a = hy * (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)).max(0.0);
                        let i = ((sy * from + sx) * 4) as usize;
                        let pa = src[i + 3] as f32 / 255.0 * a;
                        area += a;
                        alpha += pa;
                        for k in 0..3 {
                            c[k] += src[i + k] as f32 * pa;
                        }
                    }
                }
                let mut cover = alpha / area.max(1e-6);
                if radius > 0.0 {
                    let q = |v: u32| (v as f32 + 0.5 - half).abs() - (half - radius);
                    cover *= corner(q(x), q(y), radius);
                }
                let ch = |k: usize| if alpha > 0.0 { (c[k] / alpha + 0.5) as u32 } else { 0 };
                let p = ((cover * 255.0 + 0.5) as u32) << 24 | ch(2) << 16 | ch(1) << 8 | ch(0);
                key = hash::of(&[key, p as u64]);
                px.push(p);
            }
        }
        Icon { size: to, key, px: px.into_boxed_slice() }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
}

/// Readings from 0 to 1, oldest first, drawn as a smooth line.
pub struct Curve<'a> {
    pub values: &'a [f32],
    /// Where the newest one goes, and how far apart they are.
    pub right: f32,
    pub step: f32,
    pub width: f32,
    pub ink: Rgb,
    pub fill: Rgb,
    /// Width of the soft start on the left, where old readings fade out.
    pub fade: f32,
    /// Strength of the whole thing.
    pub alpha: f32,
}

enum Op {
    Fill { c: u32, a: u32 },
    /// Filled when `border` is zero. Rows above `level` use the color `over`.
    Round { r: Px, rad: f32, border: i32, c: u32, a: u32, level: f32, over: u32 },
    /// Fades into `c` towards the bottom of `r`.
    Veil { r: Px, c: u32, a: u32 },
    /// Paints over what lies outside the rounded corners of `r`.
    Trim { r: Px, rad: f32, c: u32 },
    Circle { x: f32, y: f32, r: f32, c: u32, a: u32 },
    Stroke { pts: (u32, u32), half: f32, c: u32, a: u32 },
    /// `cols` holds one entry per column of pixels, starting at `x0`.
    Chart { cols: u32, x0: i32, c: u32, fill: u32 },
    /// `was` is what the text said before, and `k` how far the change is.
    Text { run: Rc<Run>, x: f32, was: Option<(Rc<Run>, f32)>, k: f32, y: i32, c: u32, a: u32 },
    Icon { icon: Rc<Icon>, x: i32, y: i32, a: u32 },
    /// Remembers what's under a layer, so the layer can be faded as one.
    Keep,
    Over { a: u32 },
}

struct Shape {
    at: Px,
    op: Op,
}

/// Slices per column of pixels, which keep steep parts of a line smooth.
const SLICES: usize = 4;

/// The columns of every chart in a frame. Kept apart because painting mostly
/// reads `low`, once per pixel.
#[derive(Default)]
struct Cols {
    /// Top and bottom of the line in each slice.
    line: Vec<[(f32, f32); SLICES]>,
    /// Rows above `top` have nothing to paint, rows from `low` on are all fill.
    top: Vec<i32>,
    low: Vec<i32>,
    /// Strength, up to 256.
    show: Vec<f32>,
}

impl Cols {
    fn clear(&mut self) {
        self.line.clear();
        self.top.clear();
        self.low.clear();
        self.show.clear();
    }
}

/// One frame's worth of shapes.
#[derive(Default)]
pub struct List {
    cells: Cells,
    shapes: Vec<Shape>,
    pts: Vec<(f32, f32)>,
    cols: Cols,
    layers: Vec<Px>,
}

impl List {
    pub fn begin(&mut self, w: i32, h: i32, scale: f32) {
        self.shapes.clear();
        self.pts.clear();
        self.cols.clear();
        self.layers.clear();
        self.cells.begin(w, h, scale);
    }

    /// Everything counts as changed this frame.
    pub fn touch_all(&mut self) {
        self.cells.all = true;
    }

    pub fn changed(&mut self) -> Vec<Px> {
        self.cells.changed()
    }

    /// Settles which cells count as changed while this look spreads over `old`.
    pub fn over(&mut self, old: &List, edge: &Edge) {
        let c = &mut self.cells;
        for (i, (now, was)) in c.now.iter_mut().zip(&old.cells.now).enumerate() {
            let (x0, y0) = (i as i32 % c.nx * c.cw, i as i32 / c.nx * c.ch);
            match edge.side(&Px { x0, y0, x1: x0 + c.cw, y1: y0 + c.ch }) {
                Side::New => {}
                Side::Old => *now = *was,
                Side::Both => *now = hash::of(&[*now, *was, bits(edge.r, 0.0)]),
            }
        }
    }

    fn push(&mut self, at: Px, key: u64, op: Op) {
        let at = at.and(&Px { x0: 0, y0: 0, x1: self.cells.w, y1: self.cells.h });
        if !at.empty() {
            self.cells.mark(at, key);
            self.shapes.push(Shape { at, op });
        }
    }

    /// Paints one area of the window into `buf`, which has no gaps between rows.
    pub fn paint(&self, area: Px, buf: &mut [u32], text: &mut TextEngine) {
        assert!(buf.len() as i64 >= area.area());
        let mut pg = Page { at: area, buf };
        let mut kept: Vec<(Px, Vec<u32>)> = Vec::new();
        for s in &self.shapes {
            let v = s.at.and(&area);
            if v.empty() {
                match s.op {
                    Op::Keep => kept.push((v, Vec::new())),
                    Op::Over { .. } => drop(kept.pop()),
                    _ => {}
                }
                continue;
            }
            match &s.op {
                Op::Fill { c, a } => {
                    for y in v.y0..v.y1 {
                        wash(pg.row(y, v.x0, v.x1), *c, *a);
                    }
                }
                Op::Round { r, rad, border, c, a, level, over } => round(&mut pg, v, *r, *rad, *border, *a, |y| {
                    // Share of this row that lies below the level.
                    let k = (y as f32 + 1.0 - level).clamp(0.0, 1.0);
                    if k >= 1.0 { *c } else { blend(*over, *c, (k * 256.0) as u32) }
                }),
                Op::Veil { r, c, a } => {
                    for y in v.y0..v.y1 {
                        let t = (y - r.y0) as f32 / r.h() as f32;
                        wash(pg.row(y, v.x0, v.x1), *c, (t * t * (3.0 - 2.0 * t) * *a as f32) as u32);
                    }
                }
                Op::Trim { r, rad, c } => {
                    for y in v.y0..v.y1 {
                        let dy = past(y, r.y0, r.y1, *rad);
                        for (x, p) in (v.x0..v.x1).zip(pg.row(y, v.x0, v.x1)) {
                            let out = 1.0 - corner(past(x, r.x0, r.x1, *rad), dy, *rad);
                            *p = blend(*p, *c, (out * 256.0) as u32);
                        }
                    }
                }
                Op::Circle { x: cx, y: cy, r, c, a } => {
                    for y in v.y0..v.y1 {
                        let dy = y as f32 + 0.5 - cy;
                        for (x, p) in (v.x0..v.x1).zip(pg.row(y, v.x0, v.x1)) {
                            let cover = (r - (x as f32 + 0.5 - cx).hypot(dy) + 0.5).clamp(0.0, 1.0);
                            if cover > 0.0 {
                                *p = blend(*p, *c, (cover * *a as f32) as u32);
                            }
                        }
                    }
                }
                Op::Stroke { pts, half, c, a } => stroke(&mut pg, v, &self.pts[pts.0 as usize..pts.1 as usize], *half, *c, *a),
                Op::Chart { cols, x0, c, fill } => {
                    let from = *cols as usize + (v.x0 - x0) as usize;
                    chart(&mut pg, v, &self.cols, from..from + v.w() as usize, *c, *fill)
                }
                Op::Text { run, x, was, k, y, c, a } => {
                    // While text changes, letters that stay put don't blink.
                    if let Some((old, ox)) = was {
                        for g in old.glyphs.iter().filter(|g| !has(run, *x, g, ox + g.x)) {
                            glyph(&mut pg, v, text, old.px, g, ox + g.x, *y, *c, (*a as f32 * (1.0 - k)) as u32);
                        }
                    }
                    for g in run.glyphs.iter() {
                        let new = was.as_ref().is_some_and(|(o, ox)| !has(o, *ox, g, x + g.x));
                        glyph(&mut pg, v, text, run.px, g, x + g.x, *y, *c, if new { (*a as f32 * k) as u32 } else { *a });
                    }
                }
                Op::Icon { icon, x, y: oy, a: fade } => {
                    let n = icon.size as i32;
                    for y in v.y0..v.y1 {
                        let src = &icon.px[((y - oy) * n + v.x0 - x) as usize..];
                        for (p, &s) in pg.row(y, v.x0, v.x1).iter_mut().zip(src) {
                            let a = s >> 24;
                            *p = blend(*p, s & 0xFF_FFFF, ((a + (a >> 7)) * fade) >> 8);
                        }
                    }
                }
                Op::Keep => {
                    let mut px = Vec::with_capacity(v.area() as usize);
                    for y in v.y0..v.y1 {
                        px.extend_from_slice(pg.row(y, v.x0, v.x1));
                    }
                    kept.push((v, px));
                }
                Op::Over { a } => {
                    let Some((at, px)) = kept.pop() else { continue };
                    if at.empty() {
                        continue;
                    }
                    for (y, src) in (at.y0..at.y1).zip(px.chunks_exact(at.w() as usize)) {
                        for (d, s) in pg.row(y, at.x0, at.x1).iter_mut().zip(src) {
                            *d = blend(*s, *d, *a);
                        }
                    }
                }
            }
        }
    }
}

/// The area being painted and its pixels.
struct Page<'a> {
    at: Px,
    buf: &'a mut [u32],
}

impl Page<'_> {
    /// One row of pixels, from `x0` to `x1` in window coordinates.
    #[inline]
    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u32] {
        let i = (y - self.at.y0) * self.at.w() - self.at.x0;
        &mut self.buf[(i + x0) as usize..(i + x1) as usize]
    }
}

/// Covers a run of pixels evenly.
#[inline]
fn wash(row: &mut [u32], c: u32, a: u32) {
    if a >= 256 {
        row.fill(c);
    } else if a > 0 {
        row.iter_mut().for_each(|p| *p = blend(*p, c, a));
    }
}

/// How far the middle of pixel `v` lies past the point where a corner of
/// radius `r` starts to curve.
#[inline]
fn past(v: i32, from: i32, to: i32, r: f32) -> f32 {
    let f = v as f32 + 0.5;
    (from as f32 + r - f).max(f - (to as f32 - r))
}

/// Coverage of a rounded corner at such distances.
#[inline]
fn corner(x: f32, y: f32, r: f32) -> f32 {
    (r - x.max(0.0).hypot(y.max(0.0)) + 0.5).clamp(0.0, 1.0)
}

fn round(pg: &mut Page, v: Px, r: Px, rad: f32, border: i32, a: u32, color: impl Fn(i32) -> u32) {
    let rad = rad.min(r.w().min(r.h()) as f32 / 2.0).max(0.0);
    let k = rad.ceil() as i32;
    let t = border as f32;
    for y in v.y0..v.y1 {
        let c = color(y);
        let edge = (y - r.y0).min(r.y1 - 1 - y);
        let row = pg.row(y, v.x0, v.x1);
        let mut flat = |x0: i32, x1: i32| {
            let (x0, x1) = (x0.max(v.x0), x1.min(v.x1));
            if x0 < x1 {
                wash(&mut row[(x0 - v.x0) as usize..(x1 - v.x0) as usize], c, a);
            }
        };
        // Rows between the corners have straight sides.
        let k = if edge < k { k } else { 0 };
        if border == 0 || edge < border {
            flat(r.x0 + k, r.x1 - k);
        } else if k == 0 {
            flat(r.x0, r.x0 + border);
            flat(r.x1 - border, r.x1);
        }
        let dy = past(y, r.y0, r.y1, rad);
        for (x0, x1) in [(r.x0, r.x0 + k), ((r.x1 - k).max(r.x0 + k), r.x1)] {
            for x in x0.max(v.x0)..x1.min(v.x1) {
                let dx = past(x, r.x0, r.x1, rad);
                let mut cover = corner(dx, dy, rad);
                if border > 0 {
                    // Take away the same shape, one border width smaller.
                    let inside = x >= r.x0 + border && x < r.x1 - border && y >= r.y0 + border && y < r.y1 - border;
                    if inside {
                        cover -= corner(dx, dy, (rad - t).max(0.0));
                    }
                }
                if cover > 0.0 {
                    let p = &mut row[(x - v.x0) as usize];
                    *p = blend(*p, c, (cover * a as f32) as u32);
                }
            }
        }
    }
}

/// A line through `pts` with round ends and joints.
fn stroke(pg: &mut Page, v: Px, pts: &[(f32, f32)], half: f32, c: u32, a: u32) {
    for y in v.y0..v.y1 {
        let fy = y as f32 + 0.5;
        for (x, p) in (v.x0..v.x1).zip(pg.row(y, v.x0, v.x1)) {
            let fx = x as f32 + 0.5;
            let mut near = f32::MAX;
            for w in pts.windows(2) {
                let ((ax, ay), (bx, by)) = (w[0], w[1]);
                let (ex, ey) = (bx - ax, by - ay);
                let t = (((fx - ax) * ex + (fy - ay) * ey) / (ex * ex + ey * ey).max(1e-6)).clamp(0.0, 1.0);
                near = near.min((fx - ax - ex * t).hypot(fy - ay - ey * t));
            }
            let cover = (half - near + 0.5).clamp(0.0, 1.0);
            if cover > 0.0 {
                *p = blend(*p, c, (cover * a as f32) as u32);
            }
        }
    }
}

/// Works out one chart line for every column from `from` on. `pts` are heights
/// and slopes at each reading, `step` pixels apart, the first one at `first`.
/// The curve stays between `lo` and `hi`.
#[allow(clippy::too_many_arguments)]
fn columns(pts: &[(f32, f32)], first: f32, step: f32, half: f32, (lo, hi): (f32, f32), from: i32, n: i32, out: &mut Cols) {
    const N: usize = SLICES;
    let last = pts.len() - 2;
    let flat = 1.0 / step;
    for x in from..from + n {
        // All slices of a column share a segment, except where one ends.
        let u: [f32; N] = std::array::from_fn(|i| ((x as f32 + (i as f32 + 0.5) / N as f32 - first) * flat).max(0.0));
        let seg = |u: f32| (u as usize).min(last);
        let mut y = [0f32; N];
        let mut slope = [0f32; N];
        let i = seg(u[0]);
        if seg(u[N - 1]) == i {
            let ((y0, m0), (y1, m1)) = (pts[i], pts[i + 1]);
            let (a, b) = (m0 + m1 - 2.0 * (y1 - y0), 3.0 * (y1 - y0) - 2.0 * m0 - m1);
            for k in 0..N {
                let t = (u[k] - i as f32).min(1.0);
                y[k] = ((a * t + b) * t + m0) * t + y0;
                slope[k] = ((3.0 * a * t + 2.0 * b) * t + m0) * flat;
            }
        } else {
            for k in 0..N {
                let i = seg(u[k]);
                let ((y0, m0), (y1, m1)) = (pts[i], pts[i + 1]);
                let (a, b) = (m0 + m1 - 2.0 * (y1 - y0), 3.0 * (y1 - y0) - 2.0 * m0 - m1);
                let t = (u[k] - i as f32).min(1.0);
                y[k] = ((a * t + b) * t + m0) * t + y0;
                slope[k] = ((3.0 * a * t + 2.0 * b) * t + m0) * flat;
            }
        }
        let (mut top, mut low) = (f32::MAX, f32::MIN);
        let mut line = [(0.0, 0.0); N];
        for k in 0..N {
            y[k] = y[k].clamp(lo, hi);
            // A slanted line covers more height than its thickness.
            let t = half * (1.0 + slope[k] * slope[k]).sqrt();
            line[k] = (y[k] - t, y[k] + t);
            (top, low) = (top.min(y[k] - t), low.max(y[k] + t));
        }
        out.line.push(line);
        out.top.push(top.floor() as i32);
        out.low.push(low.ceil() as i32);
    }
}

fn chart(pg: &mut Page, v: Px, cols: &Cols, at: std::ops::Range<usize>, c: u32, fill: u32) {
    let (top, low, show, line) = (&cols.top[at.clone()], &cols.low[at.clone()], &cols.show[at.clone()], &cols.line[at]);
    // Everything below the line. The faint start comes first, if it's here.
    let faint = show.iter().take_while(|s| **s < 256.0).count();
    for y in v.y0.max(low.iter().copied().min().unwrap_or(v.y1))..v.y1 {
        let row = pg.row(y, v.x0, v.x1);
        for ((p, l), s) in row[..faint].iter_mut().zip(low).zip(show) {
            if y >= *l {
                *p = blend(*p, fill, *s as u32);
            }
        }
        for (p, l) in row[faint..].iter_mut().zip(&low[faint..]) {
            *p = if y >= *l { fill } else { *p };
        }
    }
    // Then the line and its soft edge, a few pixels per column.
    for (i, slices) in line.iter().enumerate() {
        let k = show[i] / SLICES as f32;
        for y in top[i].max(v.y0)..low[i].min(v.y1) {
            let (a, b) = (y as f32, y as f32 + 1.0);
            let (mut on, mut under) = (0.0f32, 0.0f32);
            for &(t, u) in slices {
                on += (b.min(u) - a.max(t)).clamp(0.0, 1.0);
                under += (b - (t + u) / 2.0).clamp(0.0, 1.0);
            }
            let p = &mut pg.row(y, v.x0 + i as i32, v.x0 + i as i32 + 1)[0];
            *p = blend(blend(*p, fill, (under * k) as u32), c, (on * k) as u32);
        }
    }
}

/// Whether `run`, drawn at `x`, has this very letter at `gx`.
fn has(run: &Run, x: f32, g: &Placed, gx: f32) -> bool {
    run.glyphs.iter().any(|h| h.id == g.id && h.font == g.font && (x + h.x - gx).abs() < 0.13)
}

#[allow(clippy::too_many_arguments)]
fn glyph(pg: &mut Page, v: Px, text: &mut TextEngine, px: f32, g: &Placed, x: f32, y: i32, c: u32, a: u32) {
    let q = (x * 4.0).round() as i32;
    let (gx, sub) = (q.div_euclid(4), q.rem_euclid(4) as u8);
    if a == 0 || gx > v.x1 + 2 || (g.letter() && gx + (px * 2.0) as i32 + 2 < v.x0) {
        return;
    }
    let m = text.mask(g.font, g.id, px, sub);
    let (ox, oy) = (gx + m.left, y + m.top);
    let vis = Px { x0: ox, y0: oy, x1: ox + m.w, y1: oy + m.h }.and(&v);
    if vis.empty() {
        return;
    }
    for y in vis.y0..vis.y1 {
        let src = &m.data[((y - oy) * m.w + vis.x0 - ox) as usize..];
        for (p, &cov) in pg.row(y, vis.x0, vis.x1).iter_mut().zip(src) {
            if cov > 0 {
                *p = blend(*p, c, ((cov as u32 + (cov as u32 >> 7)) * a) >> 8);
            }
        }
    }
}

/// Where the interface code draws to.
pub struct Canvas<'a> {
    list: &'a mut List,
    pub scale: f32,
    pub text: &'a mut TextEngine,
    pub pal: Palette,
    /// Multiplies the strength of everything drawn.
    pub alpha: f32,
}

impl<'a> Canvas<'a> {
    pub fn new(list: &'a mut List, scale: f32, text: &'a mut TextEngine) -> Self {
        Canvas { list, scale, text, pal: THEMES[0].pal, alpha: 1.0 }
    }

    pub fn width(&self) -> f32 {
        self.list.cells.w as f32 / self.scale
    }
    pub fn height(&self) -> f32 {
        self.list.cells.h as f32 / self.scale
    }

    /// Rounds a logical coordinate to the device pixel grid.
    pub fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// One crisp line, whole device pixels at any scale.
    pub fn hair(&self) -> f32 {
        self.scale.floor().max(1.0) / self.scale
    }

    fn device(&self, r: Rect) -> Px {
        let s = self.scale;
        Px {
            x0: (r.x * s).round() as i32,
            y0: (r.y * s).round() as i32,
            x1: (r.right() * s).round() as i32,
            y1: (r.bottom() * s).round() as i32,
        }
    }

    /// Axis-aligned fill snapped to whole pixels.
    pub fn rect(&mut self, r: Rect, c: Rgb, a: f32) {
        let (r, a) = (self.device(r), strength(a * self.alpha));
        if a > 0 {
            self.list.push(r, hash::of(&[1, pack(r), c.px() as u64 | (a as u64) << 32]), Op::Fill { c: c.px(), a });
        }
    }

    pub fn clear(&mut self, c: Rgb) {
        let all = Rect::new(0.0, 0.0, self.width(), self.height());
        self.rect(all, c, 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn round(&mut self, r: Rect, radius: f32, border: i32, c: Rgb, a: f32, level: f32, over: Rgb) {
        let (r, a, rad) = (self.device(r), strength(a * self.alpha), radius * self.scale);
        if a > 0 {
            let key = hash::of(&[2, pack(r), bits(rad, level), c.px() as u64 | (a as u64) << 32, over.px() as u64 | (border as u64) << 32]);
            self.list.push(r, key, Op::Round { r, rad, border, c: c.px(), a, level, over: over.px() });
        }
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, c: Rgb, a: f32) {
        self.round(r, radius, 0, c, a, f32::MIN, c);
    }

    pub fn round_border(&mut self, r: Rect, radius: f32, c: Rgb) {
        let t = self.scale.floor().max(1.0) as i32;
        self.round(r, radius, t, c, 1.0, f32::MIN, c);
    }

    /// An upright tube, filled from the bottom to `level`, which runs 0 to 1.
    pub fn tube(&mut self, r: Rect, radius: f32, level: f32, ink: Rgb, empty: Rgb) {
        let y = r.bottom() - r.h * level.clamp(0.0, 1.0);
        self.round(r, radius, 0, ink, 1.0, y * self.scale, empty);
    }

    /// Lets what's in `r` fade into `c` towards the bottom.
    pub fn veil(&mut self, r: Rect, c: Rgb, a: f32) {
        let (r, a) = (self.device(r), strength(a * self.alpha));
        if a > 0 {
            self.list.push(r, hash::of(&[11, pack(r), c.px() as u64 | (a as u64) << 32]), Op::Veil { r, c: c.px(), a });
        }
    }

    /// Paints over everything outside the rounded corners of `r`.
    pub fn trim_corners(&mut self, r: Rect, radius: f32, c: Rgb) {
        let r = self.device(r);
        let rad = radius * self.scale;
        let k = rad.ceil() as i32;
        let key = hash::of(&[3, pack(r), rad.to_bits() as u64, c.px() as u64]);
        for (x0, y0) in [(r.x0, r.y0), (r.x1 - k, r.y0), (r.x0, r.y1 - k), (r.x1 - k, r.y1 - k)] {
            self.list.push(Px { x0, y0, x1: x0 + k, y1: y0 + k }, key, Op::Trim { r, rad, c: c.px() });
        }
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, c: Rgb, a: f32) {
        let s = self.scale;
        let (x, y, r, a) = (x * s, y * s, r * s, strength(a * self.alpha));
        let b = Px {
            x0: (x - r).floor() as i32,
            y0: (y - r).floor() as i32,
            x1: (x + r).ceil() as i32,
            y1: (y + r).ceil() as i32,
        };
        if a > 0 {
            let key = hash::of(&[4, bits(x, y), r.to_bits() as u64, c.px() as u64 | (a as u64) << 32]);
            self.list.push(b, key, Op::Circle { x, y, r, c: c.px(), a });
        }
    }

    /// Short strokes with round ends, for the few drawn symbols.
    pub fn stroke(&mut self, pts: &[(f32, f32)], width: f32, c: Rgb) {
        let s = self.scale;
        let half = width * s / 2.0;
        let from = self.list.pts.len() as u32;
        let mut b = Px { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
        let a = strength(self.alpha);
        let mut key = hash::of(&[5, half.to_bits() as u64, c.px() as u64 | (a as u64) << 32]);
        for &(x, y) in pts {
            let (x, y) = (x * s, y * s);
            b = b.or(&Px {
                x0: (x - half - 1.0).floor() as i32,
                y0: (y - half - 1.0).floor() as i32,
                x1: (x + half + 1.0).ceil() as i32,
                y1: (y + half + 1.0).ceil() as i32,
            });
            key = hash::of(&[key, bits(x, y)]);
            self.list.pts.push((x, y));
        }
        let to = self.list.pts.len() as u32;
        self.list.push(b, key, Op::Stroke { pts: (from, to), half, c: c.px(), a });
    }

    pub fn chart(&mut self, r: Rect, k: &Curve) {
        let n = k.values.len();
        if n < 2 {
            return;
        }
        let s = self.scale;
        let d = self.device(r);
        let half = k.width * s / 2.0;
        let from = self.list.pts.len();
        let h = d.h() as f32 - 2.0 * half;
        let y = |v: f32| d.y1 as f32 - half - v.clamp(0.0, 1.0) * h;
        // Slopes that keep the curve within a hair of the readings around it.
        for i in 0..n {
            let here = y(k.values[i]);
            let m = if i == 0 || i == n - 1 {
                0.0
            } else {
                let (a, b) = (here - y(k.values[i - 1]), y(k.values[i + 1]) - here);
                let give = 0.25 * a.abs().max(b.abs());
                let most = give + if a * b > 0.0 { 3.0 * a.abs().min(b.abs()) } else { 0.0 };
                ((a + b) / 2.0).clamp(-most, most)
            };
            self.list.pts.push((here, m));
        }
        let step = k.step * s;
        let first = k.right * s - (n - 1) as f32 * step;
        // A history that doesn't fill the space yet starts softly too.
        let start = first.max(d.x0 as f32);
        let fade = if first > d.x0 as f32 { (56.0 * s).min((k.right * s - start) * 0.6) } else { k.fade * s };
        let a = k.alpha * self.alpha * 256.0;
        let cols = self.list.cols.low.len() as u32;
        let all = Px { x0: d.x0.max(0), x1: d.x1.min(self.list.cells.w), y0: d.y0.max(0), y1: d.y1.min(self.list.cells.h) };
        if all.empty() {
            return;
        }
        let range = (y(1.0), y(0.0));
        columns(&self.list.pts[from..], first, step, half, range, all.x0, all.w(), &mut self.list.cols);
        let mine = &mut self.list.cols;
        for (i, x) in (all.x0..all.x1).enumerate() {
            let t = if fade > 0.0 { ((x as f32 + 0.5 - start) / fade).clamp(0.0, 1.0) } else { 1.0 };
            let show = t * t * (3.0 - 2.0 * t) * a;
            mine.show.push(show);
            // Too faint to see counts as not there.
            if show < 1.0 {
                (mine.top[cols as usize + i], mine.low[cols as usize + i]) = (i32::MAX, i32::MAX);
            }
        }
        // Sliding along only changes the cells the line runs through. Those
        // below it keep the same fill.
        let ink = k.ink.px() as u64 | (k.fill.px() as u64) << 32;
        let mut line = hash::of(&[6, pack(d), bits(first, step), ink, bits(half, a)]);
        for p in &self.list.pts[from..] {
            line = hash::of(&[line, bits(p.0, p.1)]);
        }
        let still = hash::of(&[12, d.x0 as u64, bits(start, fade), k.fill.px() as u64, a.to_bits() as u64]);
        let cw = self.list.cells.cw;
        let mut x0 = all.x0;
        while x0 < all.x1 {
            let x1 = ((x0 / cw + 1) * cw).min(all.x1);
            let part = cols as usize + (x0 - all.x0) as usize..cols as usize + (x1 - all.x0) as usize;
            let (tops, lows) = (&self.list.cols.top[part.clone()], &self.list.cols.low[part]);
            let top = tops.iter().copied().min().unwrap_or(all.y1).max(all.y0);
            // Columns too faint to paint don't reach down anywhere.
            let low = lows.iter().copied().filter(|l| *l != i32::MAX).max().unwrap_or(all.y1).max(all.y0);
            for (y0, y1, key) in [(top, low, line), (low, all.y1, still)] {
                let r = Px { x0, y0, x1, y1: y1.min(all.y1) };
                if !r.empty() {
                    self.list.cells.mark(r, key);
                }
            }
            x0 = x1;
        }
        self.list.shapes.push(Shape { at: all, op: Op::Chart { cols, x0: all.x0, c: k.ink.px(), fill: k.fill.px() } });
    }

    /// Draws one line of text on a baseline and returns its width.
    pub fn text(&mut self, x: f32, y: f32, align: Align, st: Style, c: Rgb, s: &str) -> f32 {
        self.swap(x, y, align, st, c, "", s, 1.0)
    }

    /// Text on its way from saying `old` to saying `new`. Letters that don't
    /// change stay put while the others trade places.
    #[allow(clippy::too_many_arguments)]
    pub fn swap(&mut self, x: f32, y: f32, align: Align, st: Style, c: Rgb, old: &str, new: &str, k: f32) -> f32 {
        let sc = self.scale;
        let px = st.size * sc;
        let place = |w: f32| {
            x * sc
                - match align {
                    Align::Left => 0.0,
                    Align::Right => w,
                    Align::Center => w / 2.0,
                }
        };
        let run = self.text.run(st, px, new);
        let width = run.width;
        let start = place(width);
        let was = (k < 1.0 && old != new).then(|| {
            let r = self.text.run(st, px, old);
            let at = place(r.width);
            (r, at)
        });
        let by = (y * sc).round() as i32;
        let (mut x0, mut x1) = (start, start + width);
        if let Some((r, at)) = &was {
            (x0, x1) = (x0.min(*at), x1.max(at + r.width));
        }
        let b = Px {
            x0: (x0 - px * 0.3).floor() as i32,
            y0: by - (px * 1.1).ceil() as i32,
            x1: (x1 + px * 0.3).ceil() as i32,
            y1: by + (px * 0.4).ceil() as i32,
        };
        let a = strength(self.alpha);
        if a > 0 && x1 > x0 {
            let old = was.as_ref().map_or(0, |(r, at)| hash::of(&[r.key, bits(*at, k)]));
            let key = hash::of(&[7, run.key, bits(start, by as f32), c.px() as u64 | (a as u64) << 32, old]);
            self.list.push(b, key, Op::Text { run, x: start, was, k, y: by, c: c.px(), a });
        }
        width / sc
    }

    pub fn measure(&mut self, st: Style, s: &str) -> f32 {
        self.text.width(st, s, self.scale)
    }

    pub fn icon(&mut self, x: f32, y: f32, icon: &Rc<Icon>, a: f32) {
        let a = strength(a * self.alpha);
        let (x, y) = ((x * self.scale).round() as i32, (y * self.scale).round() as i32);
        let n = icon.size as i32;
        let b = Px { x0: x, y0: y, x1: x + n, y1: y + n };
        if a > 0 {
            self.list.push(b, hash::of(&[8, pack(b), icon.key, a as u64]), Op::Icon { icon: icon.clone(), x, y, a });
        }
    }

    /// Starts a layer: what's drawn next can be faded as one with `fade`.
    pub fn layer(&mut self, r: Rect) {
        let r = self.device(r);
        self.list.push(r, hash::of(&[9, pack(r)]), Op::Keep);
        self.list.layers.push(r);
    }

    /// Ends the layer. 0 shows only what was there before it.
    pub fn fade(&mut self, k: f32) {
        let Some(r) = self.list.layers.pop() else { return };
        let a = strength(k);
        self.list.push(r, hash::of(&[10, pack(r), a as u64]), Op::Over { a });
    }
}

fn pack(r: Px) -> u64 {
    (r.x0 as u16 as u64) << 48 | (r.y0 as u16 as u64) << 32 | (r.x1 as u16 as u64) << 16 | r.y1 as u16 as u64
}

fn bits(a: f32, b: f32) -> u64 {
    (a.to_bits() as u64) << 32 | b.to_bits() as u64
}

#[cfg(test)]
impl List {
    /// Where every piece of text sits, from the baseline to the top of its
    /// capitals, as far as nothing solid covers it.
    pub fn texts(&self) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for s in &self.shapes {
            match &s.op {
                Op::Text { run, x, y, a, .. } if *a > 20 => out.push(Rect::new(*x, *y as f32 - 0.7 * run.px, run.width, 0.7 * run.px)),
                Op::Fill { a: 256, .. } | Op::Round { border: 0, a: 256, .. } => {
                    let (y0, y1) = (s.at.y0 as f32, s.at.y1 as f32);
                    for t in out.iter_mut().filter(|t| s.at.x0 as f32 <= t.x && s.at.x1 as f32 >= t.right()) {
                        if y0 <= t.y {
                            *t = Rect::new(t.x, t.y.max(y1), t.w, t.bottom() - t.y.max(y1));
                        } else if y1 >= t.bottom() {
                            t.h = t.h.min(y0 - t.y);
                        }
                    }
                    out.retain(|t| t.h > 0.0);
                }
                _ => {}
            }
        }
        out
    }

    pub fn dump(&self) -> Vec<String> {
        self.shapes
            .iter()
            .map(|s| {
                let what = match &s.op {
                    Op::Fill { c, a } => format!("fill {c:x} {a}"),
                    Op::Round { border, c, a, level, .. } => format!("round {border} {c:x} {a} {level}"),
                    Op::Veil { a, .. } => format!("veil {a}"),
                    Op::Trim { .. } => "trim".into(),
                    Op::Circle { r, c, a, .. } => format!("circle {r} {c:x} {a}"),
                    Op::Stroke { half, c, a, .. } => format!("stroke {half} {c:x} {a}"),
                    Op::Chart { cols, .. } => format!("chart {:?}", &self.cols.top[*cols as usize..].iter().take(40).collect::<Vec<_>>()),
                    Op::Text { run, x, was, k, c, a, .. } => format!("text {} glyphs at {x} {c:x} {a} was {:?} k {k}", run.glyphs.len(), was.as_ref().map(|w| w.0.glyphs.len())),
                    Op::Icon { a, .. } => format!("icon {a}"),
                    Op::Keep => "keep".into(),
                    Op::Over { a } => format!("over {a}"),
                };
                format!("{:?} {what}", s.at)
            })
            .collect()
    }
}
