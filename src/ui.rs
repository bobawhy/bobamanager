//! Layout and drawing.

use crate::app::*;
use crate::gfx::{mix, Align, Canvas, Curve, Face, Rect, Rgb, Style};
use crate::motion::{Key, EASY, FAST};
use crate::theme::{Palette, Theme, THEMES};

/// For things that should be there, or gone, before anyone notices a fade.
const QUICK: f32 = 0.1;

const MARK: Style = Style::new(Face::SemiBold, 16.0, -0.01);
const LABEL: Style = Style::new(Face::Medium, 13.0, 0.0);
const SMALL: Style = Style::new(Face::Regular, 12.5, 0.0);
const SMALL_ON: Style = Style::new(Face::Medium, 12.5, 0.0);
const TINY_UP: Style = Style::new(Face::Regular, 12.0, 0.0);
const LETTER: Style = Style::new(Face::SemiBold, 11.0, 0.0);
const TINY_ON: Style = Style::new(Face::Medium, 11.5, 0.0);
const HEADING: Style = Style::new(Face::SemiBold, 20.0, -0.02);
const DATA: Style = Style::new(Face::Mono, 12.5, -0.01);
const DATA_ON: Style = Style::new(Face::MonoMedium, 12.5, -0.01);

pub const CAPTION: f32 = 44.0;
pub const MIN_SIZE: (f32, f32) = (520.0, 330.0);
pub const START_SIZE: (f32, f32) = (940.0, 784.0);
const CAP_BUTTON: f32 = 46.0;
const CAP_LINE: f32 = 22.0;
const PAD: f32 = 20.0;
const FOOTER: f32 = 56.0;
const ROW: f32 = 36.0;
const HEAD: f32 = 42.0;
/// Roughly how many pixels are between two readings on a chart.
const STEP: f32 = 8.0;
/// Space between the sensors and the list when they sit side by side.
const SPLIT: f32 = 36.0;
/// Top and height of what surrounds the picked column's name.
const PILL: (f32, f32) = (7.0, 27.0);

/// How large everything in the sensor boxes is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    /// One slim box for all three.
    Strip,
    Small,
    Normal,
    Tall,
    /// For a maximized window.
    Large,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub size: Size,
    /// The full layout: the sensors beside the tasks.
    pub beside: bool,
    pub gpu: Rect,
    pub cpu: Rect,
    pub ram: Rect,
    pub gpu_chart: Option<Rect>,
    pub cpu_chart: Option<Rect>,
    /// Only when RAM gets as much room as the other two. Otherwise it has a
    /// meter.
    pub ram_chart: Option<Rect>,
    /// How many readings the charts go back, and the pixels between two.
    pub back: usize,
    pub step: f32,
    /// The box of the threads, unless they're inside the CPU's, and the space
    /// that's for them.
    pub threads_box: Option<Rect>,
    pub threads: Option<Rect>,
    pub list: Rect,
    pub foot: Rect,
    /// Boxes with the load at the top and degrees at the bottom, instead of
    /// both in a row.
    pub columns: bool,
    /// How far a row of figures moves down to sit in the middle of its box.
    pub drop: f32,
}

/// Measurements inside a sensor box, from its top left corner.
struct Kit {
    pad: f32,
    radius: f32,
    label: f32,
    base: f32,
    figure: f32,
    unit: f32,
    temp: f32,
    /// Where degrees end, and charts begin.
    temp_x: f32,
    chart_x: f32,
    /// Where charts begin beside a column of figures.
    col: f32,
    /// From the last line of such a column to the bottom, and to the one above.
    foot: f32,
    below: f32,
    /// From the figure to the line below it.
    sub: f32,
    /// Height of a box that fits its contents in a row.
    h: f32,
}

const fn kit(size: Size) -> Kit {
    match size {
        Size::Strip => Kit { pad: 16.0, radius: 12.0, label: 23.0, base: 47.0, figure: 24.0, unit: 14.0, temp: 15.0, temp_x: 200.0, chart_x: 0.0, col: 0.0, foot: 0.0, below: 0.0, sub: 0.0, h: 60.0 },
        Size::Small => Kit { pad: 16.0, radius: 12.0, label: 25.0, base: 54.0, figure: 30.0, unit: 16.0, temp: 17.0, temp_x: 196.0, chart_x: 212.0, col: 0.0, foot: 0.0, below: 16.0, sub: 16.0, h: 86.0 },
        Size::Normal => Kit { pad: 20.0, radius: 14.0, label: 29.0, base: 82.0, figure: 46.0, unit: 22.0, temp: 22.0, temp_x: 206.0, chart_x: 224.0, col: 256.0, foot: 20.0, below: 20.0, sub: 20.0, h: 122.0 },
        Size::Tall => Kit { pad: 24.0, radius: 14.0, label: 34.0, base: 100.0, figure: 62.0, unit: 29.0, temp: 29.0, temp_x: 0.0, chart_x: 0.0, col: 300.0, foot: 24.0, below: 20.0, sub: 23.0, h: 0.0 },
        Size::Large => Kit { pad: 28.0, radius: 16.0, label: 38.0, base: 124.0, figure: 84.0, unit: 38.0, temp: 38.0, temp_x: 0.0, chart_x: 0.0, col: 380.0, foot: 28.0, below: 24.0, sub: 29.0, h: 0.0 },
    }
}

/// The least that the sensors and the tasks each take when side by side.
const BESIDE: (f32, f32) = (284.0, 480.0);

/// Places everything for a window of this size, in the layout that was picked.
/// The window's size only decides how large things are.
pub fn layout(w: f32, h: f32, full: bool) -> Layout {
    let foot = Rect::new(0.0, h - FOOTER, w, FOOTER);
    let top = CAPTION + 6.0;
    let inner = w - 2.0 * PAD;
    let chart = |b: Rect, x: f32| Rect::new(b.x + x, b.y, b.w - x, b.h);

    // The full layout puts the tasks beside the sensors. All three then get a
    // chart, one below the other, so a moment lines up through all of them. A
    // window too small to hold that shows the compact one until it grows.
    let room = foot.y - PAD - top;
    let split = if w >= 1200.0 { SPLIT } else { 16.0 };
    let both = inner - split;
    if full && both >= BESIDE.0 + BESIDE.1 && room >= 256.0 {
        let lw = (both * 0.56).min(1000.0).max(both * 0.47).max(BESIDE.1).min(both - BESIDE.0).round();
        let sw = both - lw;
        let gap = if room >= 360.0 { 12.0 } else { 8.0 };
        let each = ((room - 2.0 * gap) / 3.0).floor();
        // A column of figures needs its chart beside it, so narrow boxes keep
        // to a row.
        let fits = |s: Size| sw - kit(s).col >= 90.0;
        let size = match each {
            e if e >= 380.0 && fits(Size::Large) => Size::Large,
            e if e >= 240.0 && fits(Size::Tall) => Size::Tall,
            e if e >= 122.0 => Size::Normal,
            _ => Size::Small,
        };
        let k = kit(size);
        let gpu = Rect::new(PAD, top, sw, each);
        let cpu = gpu.shift(0.0, each + gap);
        let ram = cpu.shift(0.0, each + gap);
        let columns = each >= 180.0 && fits(size);
        let x = if columns { k.col } else { k.chart_x };
        let (back, step) = pace(sw - x);
        // Beside the degrees, or the button that's there without them, and as
        // tall: their name starts where the digits do, and they end on the line
        // below those.
        let threads = columns.then(|| {
            let (x, bottom) = (k.pad + (k.temp * 3.4).max(97.0), each - k.foot);
            let y = bottom - k.below - (k.temp * 0.72).round() + 9.0;
            Rect::new(cpu.x + x, cpu.y + y, k.col - k.pad - x, bottom - y)
        });
        return Layout {
            size,
            beside: true,
            gpu,
            cpu,
            ram,
            gpu_chart: Some(chart(gpu, x)),
            cpu_chart: Some(chart(cpu, x)),
            ram_chart: Some(chart(ram, x)),
            back,
            step,
            threads_box: None,
            threads,
            // The column names start where the boxes do.
            list: Rect::new(PAD + sw + split, top - PILL.0, lw, foot.y - top + PILL.0),
            foot,
            columns,
            drop: if columns { 0.0 } else { ((each - k.h) / 2.0).round() },
        };
    }

    if h < 460.0 {
        let each = (inner / 3.0).round();
        let gpu = Rect::new(PAD, top, each, 60.0);
        let cpu = gpu.shift(each, 0.0);
        let ram = Rect { w: inner - 2.0 * each, ..cpu.shift(each, 0.0) };
        let y = gpu.bottom() + 12.0;
        let list = Rect::new(PAD, y, inner, foot.y - y);
        return Layout { size: Size::Strip, beside: false, gpu, cpu, ram, gpu_chart: None, cpu_chart: None, ram_chart: None, back: 0, step: STEP, threads_box: None, threads: None, list, foot, columns: false, drop: 0.0 };
    }

    // Four boxes: GPU and RAM, and below them CPU and its threads. Both charts
    // start and end at the same x here too.
    let small = h < 640.0;
    let size = if small { Size::Small } else { Size::Normal };
    let k = kit(size);
    let (gap, rw) = if small { (8.0, (w * 0.233).clamp(148.0, 184.0).round()) } else { (12.0, (w * 0.217).clamp(168.0, 264.0).round()) };
    let gpu = Rect::new(PAD, top, inner - gap - rw, k.h);
    let ram = Rect::new(gpu.right() + gap, top, rw, k.h);
    let (cpu, bars) = (gpu.shift(0.0, k.h + gap), ram.shift(0.0, k.h + gap));
    let y = cpu.bottom() + if small { 12.0 } else { 20.0 };
    let (back, step) = pace(gpu.w - k.chart_x);
    Layout {
        size,
        beside: false,
        gpu,
        cpu,
        ram,
        gpu_chart: Some(chart(gpu, k.chart_x)),
        cpu_chart: Some(chart(cpu, k.chart_x)),
        ram_chart: None,
        back,
        step,
        threads_box: Some(bars),
        threads: Some(Rect::new(bars.x + k.pad, bars.y + k.label, rw - 2.0 * k.pad, k.h - k.label - k.pad)),
        list: Rect::new(PAD, y, inner, foot.y - y),
        foot,
        columns: false,
        drop: 0.0,
    }
}

/// How many readings go into a chart of this width, and the pixels between two
/// of them. It's always a number that makes for a round stretch of time.
fn pace(w: f32) -> (usize, f32) {
    let off = |n: usize| (w / STEP / n as f32).ln().abs();
    let n = [30, 60, 120, 180, 240, 300, 360, 420, 480].into_iter().min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(60);
    if w < 200.0 { ((w / STEP) as usize, STEP) } else { (n, w / n as f32) }
}

/// Draws the whole window in one of the themes. That doesn't change anything
/// about the app except where its buttons are.
pub fn draw(app: &mut App, c: &mut Canvas, theme: usize) {
    app.motion.still = !app.watched();
    let theme = &THEMES[theme];
    c.pal = theme.pal;
    app.hits.clear();
    c.clear(c.pal.bg);
    let (w, h) = (c.width(), c.height());
    let l = layout(w, h, app.full);
    // A newly picked layout fades in.
    let shown = app.motion.to(Key::Reflow, 1.0, EASY).clamp(0.0, 1.0);
    if shown < 1.0 {
        c.layer(Rect::new(0.0, CAPTION, w, h - CAPTION));
    }
    tasks(app, c, l.list);
    sensors(app, c, &l);
    footer(app, c, l.foot);
    if shown < 1.0 {
        c.fade(shown);
    }
    caption(app, c, w, theme);
    tip(app, c, w, h);
    sheet(app, c, w, h);
    menu(app, c, w, h);
}

/// Where a new theme starts to spread from.
pub fn theme_spot(app: &App) -> Option<(f32, f32)> {
    app.hits.iter().find(|h| h.1 == Hit::Open(Menu::Theme)).map(|h| h.0.mid())
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far numbers have changed over to the latest reading, 0 to 1.
fn turned(app: &mut App) -> f32 {
    if app.eased() >= 1.0 {
        1.0
    } else {
        smooth(((app.motion.now - app.tick_at) / 90.0) as f32)
    }
}

// ---------------------------------------------------------------- title bar

fn caption(app: &mut App, c: &mut Canvas, w: f32, theme: &Theme) {
    let p = c.pal;
    // The logo is lettering in the theme's own colours.
    let ink = if app.active { p.text } else { p.text3 };
    let brace = if app.active { p.accent } else { p.text3 };
    let mut x = PAD;
    for (part, color) in [("{", brace), ("bm", ink), ("}", brace)] {
        x += c.text(x, CAP_LINE + 5.0, Align::Left, MARK, color, part);
    }

    let t = c.hair();
    for (i, hit) in [Hit::Close, Hit::Maximize, Hit::Minimize].into_iter().enumerate() {
        let r = Rect::new(w - CAP_BUTTON * (i as f32 + 1.0), 0.0, CAP_BUTTON, CAPTION);
        app.hits.push((r, hit));
        let hot = app.motion.on(Key::Hover(hit), app.hover == Some(hit), FAST);
        let down = app.motion.on(Key::Press(hit), app.press == Some(hit), FAST);
        c.rect(r, mix(p.raised, p.edge, down * 0.6), hot);
        let ink = mix(p.text2, p.text, hot);
        let (cx, cy) = (c.snap(r.x + r.w / 2.0), c.snap(CAP_LINE));
        match hit {
            Hit::Minimize => c.rect(Rect::new(cx - 5.0, cy, 10.0, t), ink, 1.0),
            Hit::Maximize if app.maximized => {
                c.round_border(Rect::new(cx - 5.0, cy - 3.0, 8.0, 8.0), 1.5, ink);
                c.stroke(&[(cx - 2.5, cy - 4.5), (cx + 3.0, cy - 4.5), (cx + 4.5, cy - 3.0), (cx + 4.5, cy + 2.5)], t, ink);
            }
            Hit::Maximize => c.round_border(Rect::new(cx - 5.0, cy - 5.0, 10.0, 10.0), 1.5, ink),
            _ => {
                c.stroke(&[(cx - 4.5, cy - 4.5), (cx + 4.5, cy + 4.5)], t, ink);
                c.stroke(&[(cx + 4.5, cy - 4.5), (cx - 4.5, cy + 4.5)], t, ink);
            }
        }
    }

    // Theme picker, right beside the window buttons, and the layout picker
    // beside that. Each is as wide as its longest word, so neither ever moves.
    // They go by what they're for, and say what's picked while they're open.
    let widest = THEMES.iter().map(|t| c.measure(LABEL, t.name)).fold(0.0, f32::max);
    let theme_at = dropdown(w - 3.0 * CAP_BUTTON - 12.0, widest);
    let widest = LAYOUTS.iter().chain(&["Layout"]).map(|s| c.measure(LABEL, s)).fold(0.0, f32::max);
    let layout_at = dropdown(theme_at.x - 8.0, widest);
    let view = LAYOUTS[app.full as usize];
    for (r, menu, word, picked) in [(layout_at, Menu::Layout, "Layout", view), (theme_at, Menu::Theme, "Theme", theme.name)] {
        let hit = Hit::Open(menu);
        let (hot, open) = opener(app, c, r, hit, menu, 1.0);
        let k = app.motion.on(Key::Label(menu), app.menu == Some(menu), EASY);
        if menu == Menu::Theme {
            swatch(c, r.x + 19.0, CAP_LINE, 6.0, p.accent, p.bg, p.edge);
        } else {
            frame_glyph(c, r.x + 19.0, CAP_LINE, app.full, mix(p.text2, p.text, hot));
        }
        c.swap(r.x + 34.0, CAP_LINE + 4.5, Align::Left, LABEL, mix(p.text2, p.text, hot), word, picked, k);
        chevron(c, r.right() - 15.5, CAP_LINE, 1.0 - 2.0 * open, mix(p.text3, p.text, hot));
    }
}

/// A little window, split the way its layout is.
fn frame_glyph(c: &mut Canvas, x: f32, y: f32, full: bool, ink: Rgb) {
    let (x, y, t) = (c.snap(x - 6.5), c.snap(y - 5.5), c.hair());
    c.round_border(Rect::new(x, y, 13.0, 11.0), 2.5, ink);
    if full {
        c.rect(Rect::new(c.snap(x + 5.0), y + 1.0, t, 9.0), ink, 1.0);
    } else {
        c.rect(Rect::new(x + 1.0, c.snap(y + 4.0), 11.0, t), ink, 1.0);
    }
}

fn dropdown(right: f32, widest: f32) -> Rect {
    let tw = widest.ceil() + 62.0;
    Rect::new(right - tw, CAP_LINE - 14.0, tw, 28.0)
}

/// The body of a button that opens a menu. Returns how lit it is and how far
/// its menu is open. `line` is how visible its outline is at rest.
fn opener(app: &mut App, c: &mut Canvas, r: Rect, hit: Hit, menu: Menu, line: f32) -> (f32, f32) {
    let p = c.pal;
    let open = app.motion.on(Key::Menu, app.menu.is_some(), EASY) * (app.menu_shown == menu) as u8 as f32;
    let hot = app.motion.on(Key::Hover(hit), app.hover == Some(hit), FAST).max(open);
    let down = app.motion.on(Key::Press(hit), app.press == Some(hit), FAST);
    let b = r.inset(down * 0.75);
    c.round_rect(b, 9.0, p.raised, hot);
    if line > 0.0 {
        c.round_border(b, 9.0, mix(p.line, p.edge, hot));
    }
    focus_ring(app, c, r, hit);
    app.hits.push((r, hit));
    (hot, open)
}

/// Points down at 1 and up at -1.
fn chevron(c: &mut Canvas, x: f32, y: f32, k: f32, ink: Rgb) {
    c.stroke(&[(x - 3.5, y - 1.75 * k), (x, y + 1.75 * k), (x + 3.5, y - 1.75 * k)], 1.3, ink);
}

/// A theme as a little glass, half full of its accent.
fn swatch(c: &mut Canvas, x: f32, y: f32, r: f32, drink: Rgb, empty: Rgb, rim: Rgb) {
    c.circle(x, y, r + 1.0, rim, 1.0);
    c.tube(Rect::new(x - r, y - r, 2.0 * r, 2.0 * r), r, 0.5, drink, empty);
}

fn menu(app: &mut App, c: &mut Canvas, w: f32, h: f32) {
    let open = app.motion.on(Key::Menu, app.menu.is_some(), EASY);
    let fade = app.motion.on(Key::MenuFade, app.menu.is_some(), QUICK);
    if fade <= 0.0 {
        return;
    }
    let p = c.pal;
    const LINE_H: f32 = 34.0;
    /// From the side of the menu to what's in it.
    const EDGE: f32 = 18.0;
    let which = app.menu_shown;
    let n = app.lines(which);
    let mh = 12.0 + LINE_H * n as f32;
    let anchor = app.hits.iter().find(|h| h.1 == Hit::Open(which)).map(|h| h.0).unwrap_or_default();
    let (rest, from) = match which {
        Menu::Layout => (Rect::new(anchor.right() - 148.0, anchor.bottom() + 6.0, 148.0, mh), -8.0),
        Menu::Theme => (Rect::new(anchor.right() - 188.0, anchor.bottom() + 6.0, 188.0, mh), -8.0),
        Menu::Rate => (Rect::new(anchor.x, anchor.y - 6.0 - mh, 148.0, mh), 8.0),
        Menu::Task => {
            let mw = app.acts.iter().map(|a| c.measure(LABEL, a.1)).fold(0.0, f32::max).ceil() + 2.0 * EDGE;
            let (x, y) = app.menu_spot;
            let x = x.min(w - mw - 8.0).max(8.0);
            // Below the pointer, or above it where there's no room.
            if y + mh + 8.0 <= h { (Rect::new(x, y, mw, mh), -8.0) } else { (Rect::new(x, (y - mh).max(8.0), mw, mh), 8.0) }
        }
    };
    let r = rest.shift(0.0, (1.0 - open) * from);
    c.layer(r.inset(-1.0));
    c.round_rect(r, 12.0, p.panel, 1.0);

    let picked = match which {
        Menu::Theme => app.theme,
        Menu::Rate => app.rate,
        Menu::Layout => app.full as usize,
        Menu::Task => n,
    };
    for i in 0..n {
        let cy = r.y + 6.0 + (i as f32 + 0.5) * LINE_H;
        let works = app.works(i);
        let lit = app.motion.on(Key::Hover(Hit::Item(i)), works && app.menu_at == i, FAST);
        c.round_rect(Rect::new(r.x + 6.0, cy - LINE_H / 2.0, r.w - 12.0, LINE_H), 7.0, p.raised, lit);
        let ink = if works { mix(p.text2, p.text, lit) } else { p.text3 };
        let x = r.x + EDGE;
        match which {
            Menu::Layout => {
                frame_glyph(c, x + 6.5, cy, i == 1, ink);
                c.text(x + 23.0, cy + 4.5, Align::Left, LABEL, ink, LAYOUTS[i]);
            }
            Menu::Theme => {
                let t = &THEMES[i];
                swatch(c, x + 6.5, cy, 6.5, t.pal.accent, t.pal.bg, t.pal.edge);
                c.text(x + 23.0, cy + 4.5, Align::Left, LABEL, ink, t.name);
            }
            Menu::Rate => {
                c.text(x, cy + 4.5, Align::Left, LABEL, ink, &format!("Every {}", rate_text(RATES[i])));
            }
            Menu::Task => {
                c.text(x, cy + 4.5, Align::Left, LABEL, ink, app.acts[i].1);
            }
        }
        if i == picked {
            let x = r.right() - EDGE - 4.4;
            c.stroke(&[(x - 4.0, cy + 0.2), (x - 1.2, cy + 3.0), (x + 4.4, cy - 3.2)], 1.5, p.text);
        }
    }
    c.round_border(r, 12.0, p.edge);
    // Solid well before it stops moving, so text never doubles up for long.
    c.fade(fade);

    if app.menu.is_some() {
        app.hits.retain(|h| matches!(h.1, Hit::Close | Hit::Maximize | Hit::Minimize) || h.1 == Hit::Open(which));
        app.hits.insert(0, (Rect::new(0.0, 0.0, w, h), Hit::Away));
        app.hits.push((rest, Hit::MenuBox));
        for i in 0..n {
            app.hits.push((Rect::new(rest.x, rest.y + 6.0 + i as f32 * LINE_H, rest.w, LINE_H), Hit::Item(i)));
        }
    }
}

/// A few words next to whatever the pointer rests on.
fn tip(app: &mut App, c: &mut Canvas, w: f32, h: f32) {
    let Some((words, at, k)) = app.hint() else { return };
    let p = c.pal;
    let tw = c.measure(SMALL, words) + 22.0;
    // A column's goes above its name, off the numbers, unless the window
    // buttons are there.
    let name = at.y - 26.0;
    let y = if matches!(app.hover, Some(Hit::Sort(_))) && name >= CAPTION {
        name
    } else if at.bottom() + 7.0 + 28.0 < h - FOOTER {
        at.bottom() + 7.0
    } else {
        at.y - 7.0 - 28.0
    };
    let x = (at.right() - tw).min(w - 12.0 - tw).max(12.0);
    let r = Rect::new(c.snap(x), c.snap(y), tw, 28.0);
    c.layer(r.inset(-1.0));
    c.round_rect(r, 8.0, p.raised, 1.0);
    c.round_border(r, 8.0, p.edge);
    c.text(r.x + 11.0, r.y + 18.5, Align::Left, SMALL, p.text, words);
    c.fade(k);
}

// ------------------------------------------------------------------ sensors

fn sensors(app: &mut App, c: &mut Canvas, l: &Layout) {
    let k = kit(l.size);
    let p = c.pal;
    let (ease, turn) = (app.eased(), turned(app));
    let n = app.history.len();
    let strip = l.size == Size::Strip;

    // Pointing at a chart shows that moment instead of the present one.
    let right = l.gpu_chart.map_or(0.0, |r| r.right()) + (1.0 - ease) * l.step;
    let back = ((right - app.pointer.0) / l.step).round().max(0.0) as usize;
    let over = app.hover == Some(Hit::Chart) && l.gpu_chart.is_some() && n > 1 && back < n;
    let past = app.scrubs(over).then(|| app.history[n - 1 - back]);

    if strip {
        let all = Rect { w: l.ram.right() - l.gpu.x, ..l.gpu };
        c.round_rect(all, k.radius, p.panel, 1.0);
        for r in [l.cpu, l.ram] {
            c.rect(Rect::new(c.snap(r.x), r.y, c.hair(), r.h), p.line, 1.0);
        }
        c.round_border(all, k.radius, p.line);
    } else {
        let boxes = || [Some(l.gpu), Some(l.cpu), Some(l.ram), l.threads_box].into_iter().flatten();
        for r in boxes() {
            c.round_rect(r, k.radius, p.panel, 1.0);
        }
        // The space between two charts counts as chart, or the past would
        // flicker on the way from one to the other.
        let ends = [l.cpu_chart, l.ram_chart, None].map(|r| r.map(|r| r.y));
        let charts: [(Option<Rect>, fn(&Moment) -> f32, bool); 3] =
            [(l.gpu_chart, |m| m.gpu, app.has_gpu()), (l.cpu_chart, |m| m.cpu, true), (l.ram_chart, |m| m.ram, true)];
        for ((at, pick, on), end) in charts.into_iter().zip(ends) {
            if let Some(at) = at.filter(|r| on && r.w >= 60.0) {
                app.hits.push((Rect { h: end.map_or(at.h, |y| y - at.y), ..at }, Hit::Chart));
                chart(app, c, l, at, pick, right, past);
            }
        }
        for r in boxes() {
            c.trim_corners(r, k.radius, p.bg);
            c.round_border(r, k.radius, p.line);
        }
    }

    // What goes below the figures: graphics memory and processes.
    let now = app.vitals.as_ref();
    let vram = now.filter(|v| v.vram_total > 0).map(|v| of(past.map_or(v.vram_used, |m| m.vram as u64), v.vram_total));
    let count = app.rows.iter().filter(|t| t.of.is_none()).map(|t| t.count).sum::<u32>();
    let count = (past.is_none() && count > 0).then(|| format!("{count} processes"));
    let hot = now.map_or((false, false), |v| (v.gpu_temp.is_some_and(|t| t >= v.gpu_hot), v.cpu_temp.degrees().is_some_and(|t| t >= app.machine.cpu_hot)));
    let no_card = now.is_some_and(|v| v.gpu.is_none());

    // ---- names
    let latest = app.history.last().map_or(0, |m| m.at);
    let when = past.map(|m| ago(latest.saturating_sub(m.at)));
    let beside = |device: &str| match &when {
        Some(ago) => Some((ago.clone(), p.text2)),
        None if strip => None,
        None => Some((device.to_owned(), p.text3)),
    };
    let room = if l.columns { k.col } else { k.temp_x } - k.pad;
    let named = [
        (Some(l.gpu), "GPU", beside(&app.machine.gpu).filter(|_| !no_card), room),
        (Some(l.cpu), "CPU", beside(&app.machine.cpu), room),
        (Some(l.ram), "RAM", when.clone().map(|w| (w, p.text2)), if l.ram_chart.is_some() { room } else { l.ram.w - 2.0 * k.pad }),
        (l.threads_box, "Threads", None, 0.0),
    ];
    for (r, name, says, w) in named {
        let Some(r) = r else { continue };
        let (x, y) = (r.x + k.pad, r.y + k.label + l.drop);
        let used = c.text(x, y, Align::Left, LABEL, p.text, name);
        if let Some((s, ink)) = says {
            let sc = c.scale;
            let s = c.text.fit(SMALL, &s, w - used - 8.0, sc);
            c.text(x + used + 8.0, y, Align::Left, SMALL, ink, &s);
        }
    }
    let Some(v) = app.vitals.clone() else { return };
    let was = app.before.clone();
    // The very first readings fade in.
    let arrive = app.arrived();
    c.alpha = arrive;

    let mut peaks = [None; 2];

    // ---- GPU
    if no_card {
        let (x, y) = (l.gpu.x + k.pad, l.gpu.y + k.base + l.drop);
        let sc = c.scale;
        let lines: &[&str] = match l.size {
            Size::Strip => &["No readings"],
            _ => &["No readings from a graphics card.", "They show up here once its driver is running."],
        };
        for (i, s) in lines.iter().enumerate() {
            let s = c.text.fit(SMALL, s, l.gpu.w - 2.0 * k.pad, sc);
            // The last one goes where the others have theirs below the figure.
            let up = if strip { 2.0 } else { 20.0 - k.sub };
            c.text(x, y - up + i as f32 * 20.0, Align::Left, SMALL, if i == 0 { p.text2 } else { p.text }, &s);
        }
    } else {
        let (now, old) = past.map_or((v.gpu.unwrap_or(0.0), was.gpu.unwrap_or(0.0)), |m| (m.gpu, m.gpu));
        figure(app, c, 0, l, l.gpu, now, old, turn);
        below(c, l, l.gpu, hot.0, vram.as_deref(), "VRAM ");
        let (now, old) = past.map_or((v.gpu_temp, was.gpu_temp), |m| (warm(m.gpu_temp), warm(m.gpu_temp)));
        peaks[0] = temperature(c, l, l.gpu, now, old, v.gpu_hot, app.peak.1, past.is_some(), turn);
    }

    // ---- CPU
    let (now, old) = past.map_or((v.cpu, was.cpu), |m| (m.cpu, m.cpu));
    let end = figure(app, c, 1, l, l.cpu, now, old, turn);
    let setup = past.is_none() && matches!(v.cpu_temp, Temp::NeedsDriver | Temp::NeedsAdmin);
    below(c, l, l.cpu, hot.1 || setup && l.size == Size::Small, count.as_deref(), "");
    match v.cpu_temp {
        _ if setup => {
            let label = if strip { "Temp" } else { "Show temp" };
            // A low box has it end with the line below the figure.
            let (h, sink) = match l.size {
                Size::Strip => (24.0, 6.0),
                Size::Small => (28.0, k.sub),
                _ => (28.0, 2.0),
            };
            let w = c.measure(LABEL, label) + 20.0;
            // At full load the figure needs some of this space.
            let (x, y, _) = spot(l, l.cpu);
            let r = if l.columns { Rect::new(x, y + k.below - h + 4.0, w, h) } else { Rect::new((x - w).max(end + 10.0), y - h + sink, w, h) };
            c.round_rect(r, 9.0, p.panel, 1.0);
            button(app, c, r, Hit::SetupTemp, label, "", 1.0, 0.0, 1.0);
        }
        t => {
            let (now, old) = past.map_or((t.degrees(), was.cpu_temp.degrees()), |m| (warm(m.cpu_temp), warm(m.cpu_temp)));
            peaks[1] = temperature(c, l, l.cpu, now, old, app.machine.cpu_hot, app.peak.0, past.is_some(), turn);
        }
    }
    let hints = [Hint::GpuPeak, Hint::CpuPeak];
    app.hits.extend(peaks.into_iter().zip(hints).filter_map(|(r, h)| Some((r?, Hit::Hint(h)))));
    if let Some(mut r) = l.threads {
        if l.columns && v.cpu_temp == Temp::Missing {
            // Nothing beside them, so they start where everything else does,
            // below the line that's there.
            let y = r.y.max(l.cpu.y + k.base + k.sub + 22.0);
            r = Rect { x: l.cpu.x + k.pad, y, w: r.right() - l.cpu.x - k.pad, h: r.bottom() - y };
        }
        // These have no history, so they step back while the past is shown.
        let k = app.motion.on(Key::Scrub, past.is_some(), FAST);
        c.alpha *= 1.0 - 0.7 * k;
        threads(c, r, &v.threads, &was.threads, ease, turn, l);
        c.alpha = arrive;
    }

    // ---- RAM
    let (now, old) = past.map_or((v.ram(), was.ram()), |m| (m.ram, m.ram));
    figure(app, c, 2, l, l.ram, now, old, turn);
    let used = past.map_or(v.ram_used, |m| (m.ram as f64 / 100.0 * v.ram_total as f64) as u64);
    let old = if past.is_some() { used } else { was.ram_used };
    if strip {
        second(c, l, l.ram, Face::Regular, "GB", 0.2, &gigabytes(old), &gigabytes(used), turn);
    } else if l.ram_chart.is_some() {
        // The same three lines as the other two: how much, and what's left
        // where they have degrees.
        below(c, l, l.ram, false, Some(&of(used, v.ram_total)), "");
        let left = |used: u64| gigabytes(v.ram_total.saturating_sub(used));
        second(c, l, l.ram, Face::Regular, "GB", 0.2, &left(old), &left(used), turn);
        let (x, y, side) = spot(l, l.ram);
        c.text(x, y + k.below, side, TINY_UP, p.text2, "free");
    } else {
        let slim = l.ram.w - 2.0 * k.pad;
        let taken = c.measure(LABEL, "RAM") + when.as_ref().map_or(0.0, |s| c.measure(SMALL, s) + 8.0);
        let fits = past.is_none() && c.measure(SMALL, &of(used, v.ram_total)) <= slim - taken - 10.0;
        let text = |b: u64| if fits { of(b, v.ram_total) } else { format!("{} GB", gigabytes(b)) };
        if fits || c.measure(SMALL, &text(used)) <= slim - taken - 8.0 {
            c.swap(l.ram.right() - k.pad, l.ram.y + k.label, Align::Right, SMALL, p.text2, &text(old), &text(used), turn);
        }
        let level = past.map_or(was.ram() + (v.ram() - was.ram()) * ease, |m| m.ram) / 100.0;
        let m = Rect::new(l.ram.x + k.pad, c.snap(l.ram.bottom() - k.pad - 4.0), slim, 4.0);
        c.round_rect(m, 2.0, track(p), 1.0);
        c.round_rect(Rect { w: (m.w * level.clamp(0.0, 1.0)).max(4.0), ..m }, 2.0, p.ink, 1.0);
    }
    c.alpha = 1.0;
}

/// Part of some memory, like "6.2 of 12 GB".
fn of(used: u64, total: u64) -> String {
    let all = total as f64 / 1073741824.0;
    // Cards have a few MB less than they say.
    if (all - all.round()).abs() < 0.06 { format!("{} of {all:.0} GB", gigabytes(used)) } else { format!("{} of {} GB", gigabytes(used), gigabytes(total)) }
}

/// The line below a figure. `lead` only goes in front if there's room.
fn below(c: &mut Canvas, l: &Layout, r: Rect, hot: bool, says: Option<&str>, lead: &str) {
    let k = kit(l.size);
    let Some(says) = says.filter(|_| k.sub > 0.0) else { return };
    // Beside it goes the peak, or a warning in an outline.
    let room = if l.columns { k.col } else { k.temp_x - if hot { 92.0 } else { 56.0 } } - k.pad;
    let long = format!("{lead}{says}");
    let s = if c.measure(TINY_UP, &long) <= room { &long } else { says };
    let sc = c.scale;
    let s = c.text.fit(TINY_UP, s, room, sc);
    c.text(r.x + k.pad, r.y + k.base + k.sub + l.drop, Align::Left, TINY_UP, c.pal.text2, &s);
}

/// The empty part of a meter.
fn track(p: Palette) -> Rgb {
    mix(p.raised, p.edge, 0.4)
}

/// Where degrees go inside a box, and which side of them that is.
fn spot(l: &Layout, r: Rect) -> (f32, f32, Align) {
    let k = kit(l.size);
    if l.columns {
        return (r.x + k.pad, r.bottom() - k.foot - k.below, Align::Left);
    }
    let x = if l.size == Size::Strip { k.temp_x.min(r.w - k.pad) } else { k.temp_x };
    (r.x + x, r.y + k.base + l.drop, Align::Right)
}

/// The second number of a box and its unit, in the same place in all of them.
#[allow(clippy::too_many_arguments)]
fn second(c: &mut Canvas, l: &Layout, r: Rect, face: Face, unit: &str, space: f32, old: &str, now: &str, turn: f32) {
    let (p, k) = (c.pal, kit(l.size));
    let (x, y, side) = spot(l, r);
    let (st, small) = (Style::new(face, k.temp, -0.02), Style::new(Face::Regular, k.temp, -0.02));
    let gap = k.temp * space;
    if side == Align::Left {
        let w = c.swap(x, y, side, st, p.text, old, now, turn);
        c.text(x + w + gap, y, side, small, p.text2, unit);
    } else {
        let w = c.text(x, y, side, small, p.text2, unit);
        c.swap(x - w - gap, y, side, st, p.text, old, now, turn);
    }
}

/// Zero stands for no reading in the history.
fn warm(t: f32) -> Option<f32> {
    (t > 0.0).then_some(t)
}

fn ago(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    match (s / 60, s % 60) {
        (0, 0) => "now".into(),
        (0, s) => format!("{s} s ago"),
        (m, 0) => format!("{m} min ago"),
        (m, s) => format!("{m} min {s} s ago"),
    }
}

/// A percentage in large type. Digits that change trade places softly.
/// Returns where it ends.
#[allow(clippy::too_many_arguments)]
fn figure(app: &mut App, c: &mut Canvas, slot: u8, l: &Layout, r: Rect, now: f32, old: f32, turn: f32) -> f32 {
    let (p, k) = (c.pal, kit(l.size));
    let st = Style::new(Face::SemiBold, k.figure, -0.02);
    let text = |v: f32| format!("{:.0}", v.clamp(0.0, 100.0));
    let (x, y) = (r.x + k.pad - k.figure * 0.035, r.y + k.base + l.drop);
    let w = c.swap(x, y, Align::Left, st, p.text, &text(old), &text(now), turn);
    let w = app.motion.to(Key::Unit(slot + 4 * l.size as u8), w, EASY);
    let x = x + w + k.figure * 0.05;
    x + c.text(x, y, Align::Left, Style::new(Face::Medium, k.unit, -0.02), p.text2, "%")
}

/// A few words in an outline, for what shouldn't be overlooked. `x` is its left
/// edge and `y` the baseline. Returns its width.
fn tag(c: &mut Canvas, x: f32, y: f32, words: &str) -> f32 {
    let p = c.pal;
    let w = c.text(x + 7.0, y, Align::Left, TINY_ON, p.text, words) + 14.0;
    c.round_border(Rect::new(x, y - 13.5, w, 19.0), 5.5, p.text3);
    w
}

/// Degrees. They stay plain until the chip gets close to its limit. Returns
/// where it says what the peak was.
#[allow(clippy::too_many_arguments)]
fn temperature(c: &mut Canvas, l: &Layout, r: Rect, now: Option<f32>, old: Option<f32>, limit: f32, peak: f32, past: bool, turn: f32) -> Option<Rect> {
    let now = now?;
    let (p, k) = (c.pal, kit(l.size));
    let hot = now >= limit;
    let text = |v: f32| format!("{v:.0}");
    let face = if hot { Face::SemiBold } else { Face::Regular };
    second(c, l, r, face, "°C", 0.03, &old.map_or(String::new(), text), &text(now), turn);
    let roomy = l.size != Size::Strip;
    let (x, y, side) = spot(l, r);
    let left = |w: f32| if side == Align::Left { x } else { x - w };
    if hot {
        let y = if roomy { y + k.below + 1.0 } else { r.y + k.label + l.drop };
        let w = c.measure(TINY_ON, "Running hot") + 14.0;
        tag(c, left(w), y, "Running hot");
    } else if roomy && !past {
        let w = c.text(x, y + k.below, side, TINY_UP, p.text2, &format!("peak {:.0}°", peak.max(now)));
        return Some(Rect::new(left(w), y + k.below - 11.0, w, 15.0));
    }
    None
}

fn chart(app: &App, c: &mut Canvas, l: &Layout, at: Rect, pick: fn(&Moment) -> f32, right: f32, past: Option<Moment>) {
    let (p, k) = (c.pal, kit(l.size));
    let t = c.hair();
    let n = app.history.len();
    // What it shows, and how far back it goes. Full load stays clear of that,
    // and of the border on top, or it would look like one.
    let what = format!("Usage, {}", stretch(reach(app, l.back)));
    let said = l.size != Size::Small && c.measure(SMALL, &what) + 2.0 * k.pad <= at.w;
    let head = if said { k.label + l.drop + 11.0 } else { 8.0 };
    if said {
        c.text(at.right() - k.pad, at.y + k.label + l.drop, Align::Right, SMALL, p.text3, &what);
    }
    let r = Rect::new(at.x, at.y + head, at.w, at.h - head - t);
    let from = n.saturating_sub(l.back + 4);
    let values: Vec<f32> = app.history[from..].iter().map(|m| pick(m) / 100.0).collect();
    c.chart(r, &Curve { values: &values, right, step: l.step, width: 1.5, ink: p.ink, fill: p.fill, fade: 56.0, alpha: 1.0 });

    if let Some(m) = past {
        let i = app.history.iter().position(|h| h.at == m.at).unwrap_or(n - 1);
        let x = right - (n - 1 - i) as f32 * l.step;
        if x >= at.x && x <= at.right() {
            c.rect(Rect::new(c.snap(x) - t, r.y, t, r.h), p.edge, 1.0);
            let y = r.bottom() - 0.75 - (r.h - 1.5) * (pick(&m) / 100.0).clamp(0.0, 1.0);
            c.circle(x, y, 5.0, p.panel, 1.0);
            c.circle(x, y, 3.25, p.text, 1.0);
        }
    }
}

/// How many milliseconds ago the reading `back` places before the last one
/// was, or will be once there are that many.
fn reach(app: &App, back: usize) -> u64 {
    let h = &app.history;
    let Some(last) = h.last() else { return 0 };
    let known = back.min(h.len() - 1);
    last.at.saturating_sub(h[h.len() - 1 - known].at) + (back - known) as u64 * RATES[app.rate] as u64
}

/// A stretch of time that ends now.
fn stretch(ms: u64) -> String {
    let s = ms as f32 / 1000.0;
    let m = (s / 60.0).round();
    // Readings don't come to the millisecond.
    match (s - m * 60.0).abs() <= 1.0 + s * 0.01 {
        true if m == 1.0 => "last minute".into(),
        true if m > 1.0 => format!("last {m:.0} minutes"),
        _ if s < 119.0 => format!("last {s:.0} s"),
        _ => format!("last {:.1} minutes", s / 60.0),
    }
}

/// One tube per thread, each as full as its thread is busy.
fn threads(c: &mut Canvas, r: Rect, now: &[f32], was: &[f32], ease: f32, turn: f32, l: &Layout) {
    let p = c.pal;
    let n = now.len();
    if n == 0 {
        return;
    }
    let (lines, cols) = (n.div_ceil(40), n.div_ceil(n.div_ceil(40)));
    let r = if l.columns {
        // Nothing else lines up with these, so they can take just the width
        // that spaces them evenly, without the gap after the last one.
        let width = |c: &Canvas, pitch: f32| pitch * cols as f32 - (pitch - c.snap(pitch * 0.72));
        let mut pitch = c.snap(r.w / cols as f32) + c.hair();
        while width(c, pitch) > r.w && pitch > c.hair() {
            pitch -= c.hair();
        }
        let w = width(c, pitch);
        let first = r.x <= l.cpu.x + kit(l.size).pad;
        Rect { x: if first { r.x } else { r.right() - w }, w, ..r }
    } else {
        r
    };
    // A name on the left and the busiest one on the right, as wide as what's
    // below. In a box of their own, the name stands there already.
    let top = |v: &[f32]| format!("{:.0}%", v.iter().copied().fold(0.0, f32::max));
    let full = |c: &mut Canvas, what: &str| c.measure(SMALL, &format!("{what}100%")) + 10.0;
    let count = format!("{n} threads");
    let (name, what) = if !l.columns {
        let taken = c.measure(LABEL, "Threads");
        ("", if taken + full(c, "busiest ") <= r.w { "busiest " } else { "max " })
    } else if c.measure(SMALL, &count) + full(c, "busiest ") <= r.w {
        (&*count, "busiest ")
    } else {
        ("busiest", "")
    };
    c.text(r.x, r.y, Align::Left, SMALL, p.text3, name);
    c.swap(r.right(), r.y, Align::Right, SMALL, p.text2, &format!("{what}{}", top(was)), &format!("{what}{}", top(now)), turn);
    let y0 = r.y + if l.columns { 7.0 } else if l.size == Size::Small { 10.0 } else { 15.0 };
    let gap = 4.0;
    let h = (r.bottom() - y0 - gap * (lines - 1) as f32) / lines as f32;
    let pitch = r.w / cols as f32;
    let bw = if cols > 1 { c.snap(pitch * 0.72).max(c.hair()) } else { r.w };
    let step = (r.w - bw) / (cols - 1).max(1) as f32;
    for (i, &v) in now.iter().enumerate() {
        let b = was.get(i).copied().unwrap_or(v);
        let x = c.snap(r.x + (i % cols) as f32 * step);
        let y = c.snap(y0 + (i / cols) as f32 * (h + gap));
        c.tube(Rect::new(x, y, bw, h), (bw / 2.0).min(4.0), (b + (v - b) * ease) / 100.0, p.ink, track(p));
    }
}

// -------------------------------------------------------------------- tasks

/// Where the numbers go, and which ones there are.
struct RowKit<'a> {
    right: f32,
    /// From one column to the next.
    col: f32,
    /// The same for the last one, whose name is the longest.
    last: f32,
    cols: &'a [Sort],
    turn: f32,
    /// The latest reading is still coming in.
    fresh: bool,
}

impl RowKit<'_> {
    /// Right edge of column `i`, or of a spot between two.
    fn x(&self, i: f32) -> f32 {
        let back = (self.cols.len() - 1) as f32 - i;
        self.right - back.min(1.0) * self.last - (back - 1.0).max(0.0) * self.col
    }
}

const MOVE: f32 = 0.32;
const FROZEN: &str = "Not responding";

fn tasks(app: &mut App, c: &mut Canvas, r: Rect) {
    let p = c.pal;
    let t = c.hair();
    let cols: Vec<Sort> = Sort::ALL.into_iter().filter(|&s| s != Sort::Gpu || app.has_gpu()).collect();
    let col = if r.w > 900.0 { (88.0 + (r.w - 900.0) * 0.4).min(148.0) } else { ((r.w - 184.0) / 4.0).clamp(76.0, 88.0) }.floor();
    let y0 = c.snap(r.y + HEAD);
    let list = Rect::new(r.x, y0 + t, r.w, r.bottom() - y0 - t);
    // A row that lacks a pixel or two still counts as fitting.
    app.visible = ((list.h + 2.0) / ROW).floor().max(1.0) as usize;
    app.scroll = app.scroll.min(app.rows.len().saturating_sub(app.visible));
    app.hits.push((Rect::new(r.x, y0, r.w, r.bottom() - y0), Hit::List));

    let kit = RowKit { right: r.right() - 12.0, col, last: col.max(84.0), cols: &cols, turn: turned(app), fresh: app.eased() < 1.0 };
    let ghosts = app.ghosts();
    let wait = app.mourning();
    let rows = std::mem::take(&mut app.rows);
    let pos = app.motion.to(Key::Scroll, app.scroll as f32, EASY);
    let at = |y: f32| Rect::new(list.x, list.y + (y - pos) * ROW, list.w, ROW);
    for (task, slot, k) in &ghosts {
        c.alpha = *k;
        row(app, c, at(*slot), false, task, &kit, task.of.is_some());
    }
    c.alpha = 1.0;

    // Rows glide to their new places, movers on top.
    let near = |x: f32| x > pos - 1.0 && (x - pos) * ROW < list.h;
    let mut far = pos + app.visible as f32 + 2.0;
    let mut seen = Vec::with_capacity(app.visible + 2);
    for (i, task) in rows.iter().enumerate() {
        let key = Key::Row(task.id);
        let mut to = i as f32;
        let known = app.motion.at(key);
        if !near(to) {
            if !known.is_some_and(near) {
                if known.is_some() {
                    app.motion.forget(key);
                }
                continue;
            }
            // No need to race off to a faraway place. Those that make room
            // together stay a row apart.
            to = to.clamp(pos - 2.0, far);
            far += (to == far) as u8 as f32;
        }
        // A closed task fades out first, and then the others fill the gap.
        let y = match known {
            Some(y) if wait => y,
            _ => app.motion.to(key, to, MOVE),
        };
        if near(y) {
            // Climbers pass over the rows they overtake.
            seen.push(((y != to) as u8 + (y > to) as u8, y, i));
        }
    }
    seen.sort_by_key(|a| a.0);
    for &(layer, y, i) in &seen {
        let r = at(y);
        let r = Rect { y: c.snap(r.y), ..r };
        if layer > 0 {
            // It passes over others, so it needs an edge on top as well.
            c.rect(Rect { y: r.y - t, h: r.h + t, ..r }, p.bg, 1.0);
            c.rect(Rect { y: r.y - t, h: t, ..r }, rule(p), 1.0);
        }
        let more = row(app, c, r, true, &rows[i], &kit, rows.get(i + 1).is_some_and(|n| n.of.is_some()));
        // A click picks the task that's seen there, even on the move.
        let (from, to) = (r.y.max(list.y), r.bottom().min(list.bottom()));
        if to > from {
            app.hits.push((Rect { y: from, h: to - from, ..r }, Hit::Row(rows[i].id)));
            if let Some((x, w)) = more {
                app.hits.push((Rect::new(x, from, w, to - from), Hit::Unfold(rows[i].id)));
            }
        }
    }
    // A row that runs on below the edge fades out instead of being cut off.
    let below = app.motion.on(Key::More, rows.len() > app.scroll + app.visible, FAST);
    let part = list.h - app.visible as f32 * ROW;
    if part >= 8.0 {
        c.veil(Rect::new(r.x, r.bottom() - part.min(30.0), r.w, part.min(30.0)), p.bg, below);
    }
    app.rows = rows;
    app.track = Rect::new(r.right() + 4.0, list.y, 14.0, app.visible as f32 * ROW);
    if app.rows.len() > app.visible {
        scrollbar(app, c, pos);
    }
    header(app, c, r, y0, t, &kit);
}

/// Thin at rest, wider under the pointer.
fn scrollbar(app: &mut App, c: &mut Canvas, pos: f32) {
    let p = c.pal;
    let hot = app.motion.on(Key::Scrollbar, app.hover == Some(Hit::Bar) || app.grab.is_some(), FAST);
    let (len, y) = app.thumb(pos);
    let w = 3.0 + 3.0 * hot;
    c.round_rect(Rect::new(app.track.x + 4.5 + (3.0 - w) / 2.0, y, w, len), w / 2.0, mix(p.edge, p.text3, hot), 1.0);
    // It can be grabbed right up to the edge of the window.
    app.hits.push((Rect { w: c.width() - app.track.x, ..app.track }, Hit::Bar));
}

/// Heading and column names, over any row still sliding in from above.
fn header(app: &mut App, c: &mut Canvas, r: Rect, y0: f32, t: f32, k: &RowKit) {
    let p = c.pal;
    c.rect(Rect::new(r.x, y0 - HEAD, r.w, HEAD), p.bg, 1.0);
    c.rect(Rect::new(r.x, y0, r.w, t), p.line, 1.0);
    let base = r.y + 25.0;
    let hw = c.text(r.x, base, Align::Left, HEADING, p.text, "Heaviest tasks");
    let held = app.motion.on(Key::Held, app.held && app.ctrl, FAST);
    if held > 0.0 {
        c.alpha = held;
        let s = "Order held by Ctrl";
        if hw + 12.0 + c.measure(SMALL, s) < k.x(0.0) - r.x - 60.0 {
            c.text(r.x + hw + 12.0, base, Align::Left, SMALL, p.text3, s);
        }
        c.alpha = 1.0;
    }

    let by = app.sorted_by();
    let at = k.cols.iter().position(|&s| s == by).unwrap_or(k.cols.len() - 1);
    let want = c.measure(SMALL_ON, by.label()) + 24.0;
    let col = app.motion.to(Key::ColumnX, at as f32, EASY);
    let pw = app.motion.to(Key::ColumnW, want, EASY);
    let pill = |x: f32, w: f32| Rect::new(x + 12.0 - w, r.y + PILL.0, w, PILL.1);
    c.round_rect(pill(k.x(col), pw), 8.0, p.raised, 1.0);
    c.round_border(pill(k.x(col), pw), 8.0, p.edge);
    for (i, &s) in k.cols.iter().enumerate() {
        let hit = Hit::Sort(s);
        let x = k.x(i as f32);
        let on = app.motion.on(Key::Column(s), by == s, EASY);
        let hot = app.motion.on(Key::Hover(hit), app.hover == Some(hit), FAST);
        let st = if by == s { SMALL_ON } else { SMALL };
        let hr = pill(x, c.measure(st, s.label()) + 24.0);
        // Stays lit under a click until the pill has come over.
        c.round_rect(hr, 8.0, p.raised, hot * 0.6 * (1.0 - on));
        c.text(x, base, Align::Right, st, mix(p.text2, p.text, on.max(hot)), s.label());
        focus_ring(app, c, hr, hit);
        let from = if i == 0 { x - k.col } else { k.x(i as f32 - 1.0) } + 12.0;
        app.hits.push((Rect::new(from, r.y, x + 12.0 - from, HEAD), hit));
    }
}

/// A number and its unit.
fn cell(s: Sort, u: &Use) -> (String, &'static str) {
    let pct = |v: f32| (format!("{:.1}", v.clamp(0.0, 100.0)), "%");
    match s {
        Sort::Cpu => pct(u.cpu),
        Sort::Ram => amount(u.ram),
        Sort::Gpu => u.gpu.map_or(("–".into(), ""), pct),
        Sort::Combined => pct(u.all),
    }
}

/// The line between two tasks.
fn rule(p: Palette) -> Rgb {
    mix(p.bg, p.line, 0.75)
}

/// Draws one task, or one process of it. `inner` when what follows belongs to the
/// same one. Returns the left edge and width of the button that opens it up.
#[allow(clippy::too_many_arguments)]
fn row(app: &mut App, c: &mut Canvas, r: Rect, live: bool, task: &Task, k: &RowKit, inner: bool) -> Option<(f32, f32)> {
    let p = c.pal;
    let sel = app.motion.on(Key::Selected(task.id), app.selected == Some(task.id), FAST);
    let me = Hit::Row(task.id);
    let more = Hit::Unfold(task.id);
    let hot = app.motion.on(Key::Hover(me), live && (app.hover == Some(me) || app.hover == Some(more)), FAST);
    let ground = mix(mix(p.bg, p.hover, hot), p.select, sel);
    let t = c.hair();
    let ix = r.x + 12.0;
    let nx = ix + 32.0;
    let from = if inner { nx } else { r.x };
    c.rect(Rect::new(from, r.bottom() - t, r.right() - from, t), rule(p), 1.0);
    let lit = hot.max(sel);
    if lit > 0.0 {
        // The lines around it make way.
        c.rect(Rect::new(r.x, r.y - t, r.w, t), p.bg, lit);
        c.rect(Rect::new(r.x, r.bottom() - t, r.w, t), p.bg, lit);
        c.round_rect(Rect::new(r.x, r.y, r.w, r.h - t), 8.0, ground, 1.0);
    }

    // A task that just started fades in where it belongs.
    let all = c.alpha;
    let age = ((app.motion.now - task.born) / 180.0) as f32;
    let young = live && age < 1.0 && (k.fresh || task.of.is_some()) && !app.motion.off;
    if young {
        c.alpha *= smooth(age);
        app.motion.ticking = true;
    }
    let here = c.alpha;
    let cy = r.y + r.h / 2.0;
    let base = cy + 4.5;
    let quiet = mix(p.text3, p.text2, sel);
    let edge = k.x(0.0) - k.col + 14.0;
    let sc = c.scale;
    let mut unfold = None;
    if let Some(Which::Pid(pid)) = &task.which {
        // A thin line ties it to the icon of its program.
        c.rect(Rect::new(c.snap(ix + 10.0 - t / 2.0), r.y - 4.0, t, if inner { r.h } else { r.h / 2.0 + 4.0 }), p.edge, 1.0);
        let x = nx + 58.0;
        let frozen = if task.hung { c.measure(TINY_ON, FROZEN) + 14.0 } else { 0.0 };
        if task.hung && x + frozen > edge {
            // Its number has to give way. It's still there once it's picked.
            tag(c, nx, cy + 4.0, FROZEN);
        } else {
            c.text(nx, base, Align::Left, DATA, quiet, &pid.to_string());
            let room = edge - x - if task.hung { frozen + 10.0 } else { 0.0 };
            let words = app.words.get(&task.id).cloned().unwrap_or_default();
            let words = if room >= 40.0 { c.text.fit(SMALL, &words, room, sc) } else { "".into() };
            let w = c.text(x, base, Align::Left, SMALL, mix(p.text2, p.text, sel), &words);
            if task.hung {
                tag(c, x + if w > 0.0 { w + 10.0 } else { 0.0 }, cy + 4.0, FROZEN);
            }
        }
    } else {
        // This app's own picture is drawn in the theme's colours.
        let icon = app.icons.get(&task.id).cloned().flatten().filter(|_| !task.own);
        let seen = app.motion.from(Key::Icon(task.id), 0.0, icon.is_some() as u8 as f32, EASY).clamp(0.0, 1.0);
        if seen < 1.0 {
            // Programs without a picture of their own get their first letter.
            c.alpha = here * (1.0 - seen);
            c.round_rect(Rect::new(ix, cy - 10.0, 20.0, 20.0), 5.5, mix(ground, p.text, 0.11), 1.0);
            if task.own {
                c.text(ix + 10.0, cy + 4.0, Align::Center, LETTER, p.accent, "bm");
            } else if let Some(first) = task.name.chars().find(|c| c.is_alphanumeric()) {
                c.text(ix + 10.0, cy + 4.0, Align::Center, LETTER, p.text2, &first.to_uppercase().to_string());
            }
            c.alpha = here;
        }
        if let Some(icon) = icon {
            c.icon(ix, cy - 10.0, &icon, seen);
        }

        // How many processes it has, which is also what opens it.
        const ARROW: f32 = 18.0;
        let tail = if task.count > 1 { format!("×{}", task.count) } else { String::new() };
        let tw = if task.hung { c.measure(TINY_ON, FROZEN) + 24.0 } else if tail.is_empty() { 0.0 } else { c.measure(DATA, &tail) + 10.0 + ARROW };
        let name = c.text.fit(LABEL, &task.name, (edge - nx - tw).max(24.0), sc);
        let mut nw = c.text(nx, base, Align::Left, LABEL, p.text, &name);
        if let Some(which) = &task.which {
            // Another program goes by the same name.
            let room = edge - nx - nw - tw - 6.0;
            if room >= 40.0 {
                let which = match which {
                    Which::File => task.exe.to_string(),
                    Which::In(folder) => format!("in {folder}"),
                    Which::Both(folder) => format!("{} in {folder}", task.exe),
                    Which::Pid(_) => String::new(),
                };
                let which = c.text.fit(SMALL, &which, room, sc);
                nw += 6.0 + c.text(nx + nw + 6.0, base, Align::Left, SMALL, quiet, &which);
            }
        }
        if tw > 0.0 && nx + nw + tw <= edge + 1.0 {
            if task.hung {
                tag(c, nx + nw + 10.0, cy + 4.0, FROZEN);
            } else {
                let x = nx + nw + 10.0;
                let near = app.motion.on(Key::Hover(more), live && app.hover == Some(more), FAST);
                let open = app.motion.on(Key::Unfold(task.id), app.open.contains(&task.id), EASY);
                let ink = mix(quiet, p.text, near);
                let w = c.measure(DATA, &tail);
                c.round_rect(Rect::new(x - 6.0, cy - 11.0, w + ARROW + 8.0, 22.0), 7.0, mix(ground, p.text, 0.09), near);
                c.text(x, base, Align::Left, DATA, ink, &tail);
                chevron(c, x + w + 10.5, cy, 1.0 - 2.0 * open, ink);
                unfold = Some((x - 6.0, w + ARROW + 8.0));
            }
        }
    }
    let by = app.sorted_by();
    for (i, &s) in k.cols.iter().enumerate() {
        let on = app.motion.on(Key::Column(s), by == s, EASY);
        let ((now, unit), (old, old_unit)) = (cell(s, &task.now), cell(s, &task.was));
        let nil = matches!(&*now, "0.0" | "0" | "–");
        // Single processes stay in the background.
        let ink = if task.of.is_some() { mix(quiet, p.text2, if nil { 0.0 } else { on.max(sel) }) } else { mix(if nil { quiet } else { p.text2 }, p.text, on) };
        let x = k.x(i as f32);
        // Units step back, which makes the numbers easier to compare.
        let w = c.swap(x, base, Align::Right, DATA, quiet, old_unit, unit, k.turn);
        let x = x - w - if unit.len() > 1 { 5.0 } else { w * 0.1 };
        c.swap(x, base, Align::Right, if by == s && task.of.is_none() { DATA_ON } else { DATA }, ink, &old, &now, k.turn);
    }
    c.alpha = all;
    unfold
}

// ------------------------------------------------------------------- footer

fn focus_ring(app: &mut App, c: &mut Canvas, r: Rect, hit: Hit) {
    let k = app.motion.on(Key::Focus(hit), app.focus == Some(hit), FAST);
    if k > 0.0 {
        let p = c.pal;
        c.round_border(r.inset(-3.0), 12.0, mix(p.bg, p.text, k));
    }
}

/// `strong` runs from outlined (0) to the filled accent (1). `ready` runs from
/// switched off (0) to usable (1). The label turns from `was` into `label`.
#[allow(clippy::too_many_arguments)]
fn button(app: &mut App, c: &mut Canvas, r: Rect, hit: Hit, label: &str, was: &str, turn: f32, strong: f32, ready: f32) {
    let p = c.pal;
    let usable = ready > 0.5;
    // End task and Cancel are the same button, so its glow carries over.
    let slot = |h: Hit| if h == Hit::CancelEnd { Hit::End } else { h };
    let me = slot(hit);
    let hot = app.motion.on(Key::Hover(me), usable && app.hover.map(slot) == Some(me), FAST);
    let down = app.motion.on(Key::Press(me), usable && app.press.map(slot) == Some(me), FAST);
    let b = r.inset(down * 0.75);
    if strong > 0.0 {
        c.round_rect(b, 9.0, mix(p.accent, p.accent_hot, hot * (1.0 - down)), 1.0);
    } else {
        // An empty outline can't be used yet.
        c.round_rect(b, 9.0, p.raised, (ready * 0.7).max(hot));
        c.round_border(b, 9.0, mix(mix(p.line, p.edge, ready), p.text3, hot * 0.6));
    }
    let ink = if strong > 0.0 { p.on_accent } else { mix(p.text3, p.text, ready) };
    let (x, y) = r.mid();
    let all = c.alpha;
    // One word leaves before the other arrives.
    for (word, k) in [(was, 1.0 - turn * 3.0), (label, turn * 2.0 - 0.6)] {
        c.alpha = all * k.clamp(0.0, 1.0);
        c.text(x, y + 4.5, Align::Center, LABEL, ink, word);
    }
    c.alpha = all;
    focus_ring(app, c, r, hit);
    if usable {
        app.hits.push((r, hit));
    }
}

/// Both buttons are at least this wide, so they're the same size mostly.
const BUTTON: f32 = 108.0;

/// What the button says that ends a task for good, and how wide that makes it.
fn verb(c: &mut Canvas, t: &Task) -> (String, f32) {
    let mut says = format!("End {}", t.name);
    // A name that's cut off is no help here.
    if t.of.is_some() || t.shell || c.measure(LABEL, &says) > 150.0 {
        says = t.end_word().into();
    }
    let w = (c.measure(LABEL, &says) + 32.0).ceil().max(BUTTON);
    (says, w)
}

/// What to ask before ending a task, in the longest wording that fits. The
/// warning only goes when there's no more room to be had.
fn question(c: &mut Canvas, t: &Task, verb: &str, room: f32, last: bool) -> Option<String> {
    let n = &*t.title();
    let lost = "Anything unsaved in it is lost.";
    let many = if t.count > 1 { format!("End {n} and its {} processes?", t.count) } else { format!("End {n}?") };
    let mut lines = if t.shell {
        let ask = format!("Restart {n}?");
        vec![format!("{ask} The taskbar comes back on its own. Folder windows close."), format!("{ask} Folder windows close."), "Folder windows close.".into()]
    } else {
        vec![format!("{many} {lost}"), format!("End {n}? {lost}")]
    };
    if verb.ends_with(n) {
        // The button says who, so the text can do without.
        lines.extend([lost.into(), "Unsaved work is lost.".into()]);
    }
    if let Some(s) = lines.iter().find(|s| c.measure(LABEL, s) <= room) {
        return Some(s.clone());
    }
    // The name gives way before the warning does, but not to the point where
    // it could be about someone else.
    let (ask, who) = match &t.which {
        None => ("End ", n.to_owned()),
        Some(Which::In(folder)) => ("End the one in ", folder.to_string()),
        Some(Which::File) => ("End ", t.exe.to_string()),
        Some(Which::Both(folder)) => ("End ", format!("{} in {folder}", t.exe)),
        Some(Which::Pid(pid)) => ("End ", format!("PID {pid}")),
    };
    let sc = c.scale;
    let least = if t.which.is_some() { c.measure(LABEL, &who).min(130.0) } else { 40.0 };
    for (end, least) in [("? Unsaved work is lost.", least), ("?", 0.0)].into_iter().take(1 + last as usize) {
        let left = room - c.measure(LABEL, ask) - c.measure(LABEL, end);
        if left >= least && !t.shell {
            return Some(format!("{ask}{}{end}", c.text.fit(LABEL, &who, left, sc)));
        }
    }
    None
}

fn footer(app: &mut App, c: &mut Canvas, r: Rect) {
    let p = c.pal;
    let sc = c.scale;
    c.rect(r, p.bg, 1.0);
    c.rect(Rect::new(r.x, r.y, r.w, c.hair()), p.line, 1.0);
    let base = r.y + 33.0;
    let by = r.y + 12.0;
    let back = Rect::new(r.right() - PAD - BUTTON, by, BUTTON, 32.0);
    let rate = format!("Updates every {}", rate_text(RATES[app.rate]));
    let rr = Rect::new(PAD - 10.0, by + 2.0, c.measure(SMALL, &rate) + 36.0, 28.0);
    let picked = app.task(app.selected).cloned();

    // What there is to say, and what the app itself costs otherwise. Something
    // worth knowing comes before a setting, unless that's being changed.
    let free = back.x - 20.0;
    let room = free - rr.right() - 14.0;
    let open = app.menu_shown == Menu::Rate && (app.menu.is_some() || app.motion.at(Key::MenuFade).is_some_and(|k| k > 0.0));
    let stuck = app.stuck.then(|| "Windows has stopped answering. These are the last readings.".to_owned());
    let news = app.notice.as_ref().map(|n| n.0.clone()).or(stuck).filter(|m| !open || c.measure(SMALL, m) <= room);
    let (kind, loud, msg) = if let Some(m) = news {
        (crate::hash::text(&m), 2, m)
    } else if let Some(t) = &picked {
        let pid = match &t.which {
            Some(Which::Pid(pid)) => Some(*pid),
            _ => app.parts.iter().find(|p| p.of == t.id && t.count == 1).map(|p| p.pid),
        };
        let n = pid.map_or_else(|| format!("{} processes", t.count), |pid| format!("PID {pid}"));
        let tail = match t.locked {
            true if t.own => ". That's this window.",
            true => ". Windows needs this one running.",
            false => "",
        };
        let place = if let Some(Which::In(folder) | Which::Both(folder)) = &t.which { format!(" in {folder}") } else { String::new() };
        // For one process, what it's for says more than its file.
        let words = app.words.get(&t.id).filter(|w| t.of.is_some() && !w.is_empty());
        let says = words.map_or_else(|| format!("{}{place}, {n}", t.exe), |w| format!("{n}, {w}"));
        (3 + t.id as u64, 1, says + tail)
    } else if let Some(own) = app.self_use {
        let uses = format!("ses {}", own_use(own));
        let long = format!("bobamanager itself u{uses}");
        (2, 0, if c.measure(SMALL, &long) <= room { long } else { format!("U{uses}") })
    } else {
        (0, 0, String::new())
    };
    let beside = loud < 2 || c.measure(SMALL, &msg) <= room;

    // The button on the right says End task, and then Cancel. A second click
    // in the same spot can therefore only ever call it off.
    let asked = app.task(app.asking.map(|a| a.0)).cloned();
    let busy = app.ending.filter(|e| asked.as_ref().is_some_and(|t| t.id == e.0)).map(|e| app.motion.now - e.1 as f64);
    let ask = app.motion.on(Key::Asking, asked.is_some(), if asked.is_some() { EASY } else { FAST });
    if let Some(t) = &asked {
        app.asked = Some(t.clone());
    }
    // The question goes next to the buttons. It gives up words first, and then
    // the setting on the left gives up its place.
    let mut keep_rate = beside;
    let question = app.asked.clone().filter(|_| ask > 0.0).map(|t| {
        let (says, bw) = verb(c, &t);
        let yes = Rect::new(back.x - 10.0 - bw, by, bw, 32.0);
        let end = yes.x - 16.0;
        let short = question(c, &t, &says, end - rr.right() - 16.0, false);
        keep_rate = short.is_some();
        let line = short.or_else(|| question(c, &t, &says, end - PAD, true)).unwrap_or_default();
        (says, yes, end, line)
    });

    // How often it updates.
    let show = app.motion.on(Key::Rate, keep_rate, FAST);
    if show > 0.0 {
        c.alpha = show;
        let hits = app.hits.len();
        let (hot, open) = opener(app, c, rr, Hit::Open(Menu::Rate), Menu::Rate, 0.0);
        c.text(PAD, base, Align::Left, SMALL, mix(p.text2, p.text, hot), &rate);
        chevron(c, rr.right() - 13.5, by + 16.0, 2.0 * open - 1.0, mix(p.text3, p.text, hot));
        c.alpha = 1.0;
        if !keep_rate {
            app.hits.truncate(hits);
        }
    }

    // One message leaves before the next one arrives, and the same goes for a
    // question.
    let seen = (1.0 - ask / 0.3).max(0.0);
    if app.says.kind != kind {
        app.said = std::mem::take(&mut app.says);
        if seen == 0.0 {
            app.said.text.clear();
        }
        app.motion.set(Key::Footer, 0.0);
    }
    let x = if beside { rr.right() + 14.0 } else { PAD };
    app.says = Note { kind, x, loud, text: c.text.fit(SMALL, &msg, free - x, sc).into_owned() };
    let k = app.motion.on(Key::Footer, true, EASY);
    let later = if app.said.text.is_empty() { k } else { (2.0 * k - 0.6).clamp(0.0, 1.0) };
    for (n, k) in [(&app.said, (1.0 - 3.0 * k).max(0.0)), (&app.says, later)] {
        c.alpha = k * seen;
        c.text(n.x, base, Align::Left, SMALL, [p.text3, p.text2, p.text][n.loud], &n.text);
    }
    c.alpha = 1.0;

    // The question covers all that.
    if let Some((says, yes, end, line)) = question {
        // A moment's wait needs no comment.
        let slow = busy.is_some_and(|ms| ms > 250.0);
        app.motion.ticking |= busy.is_some() && !slow;
        let from = if keep_rate { rr.right() + 4.0 } else { 0.0 };
        let area = Rect::new(from, r.y + 2.0, back.x + 1.0 - from, FOOTER - 2.0);
        c.layer(area);
        c.rect(area, p.bg, 1.0);
        let dx = (1.0 - ask) * 10.0;
        c.text(end + dx, base, Align::Right, LABEL, p.text, &line);
        let hits = app.hits.len();
        button(app, c, yes.shift(dx, 0.0), Hit::ConfirmEnd, if slow { "Ending…" } else { &says }, "", 1.0, 1.0, 1.0);
        if slow {
            c.rect(area, p.bg, 0.4);
        }
        c.fade((ask - 0.3).max(0.0) / 0.7);
        if asked.is_none() || busy.is_some() {
            app.hits.truncate(hits);
        }
    }

    let can = if asked.is_some() { busy.is_none() } else { picked.as_ref().is_some_and(|t| !t.locked) };
    let ready = app.motion.on(Key::EndReady, can, FAST);
    // It says what ending that is called, and changes its word like the rest.
    let word = picked.as_ref().map_or("End task", Task::end_word);
    if word != app.ends[1] {
        app.ends = [app.ends[1], word];
        app.motion.set(Key::EndWord, 0.0);
    }
    if ask > 0.0 {
        app.motion.set(Key::EndWord, 1.0);
    }
    let turned = app.motion.on(Key::EndWord, true, FAST);
    let (hit, label, was, turn) = match (&asked, ask > 0.0) {
        (Some(_), _) => (Hit::CancelEnd, "Cancel", word, ask),
        (None, true) => (Hit::End, word, "Cancel", 1.0 - ask),
        (None, false) => (Hit::End, word, app.ends[0], turned),
    };
    button(app, c, back, hit, label, was, turn, 0.0, ready);
    if !can && asked.is_none() {
        let why = picked.as_ref().map_or(Hint::Pick, |t| if t.own { Hint::Own } else { Hint::Locked });
        app.hits.push((back, Hit::Hint(why)));
    }
}

// -------------------------------------------------------------- temperature

fn sheet(app: &mut App, c: &mut Canvas, w: f32, h: f32) {
    let open = app.motion.on(Key::Sheet, app.sheet, EASY);
    if open <= 0.0 {
        return;
    }
    let p = c.pal;
    let all = Rect::new(0.0, CAPTION, w, h - CAPTION);
    let old = std::mem::take(&mut app.hits);
    app.hits.extend(old.iter().copied().filter(|h| {
        matches!(h.1, Hit::Close | Hit::Maximize | Hit::Minimize | Hit::Open(Menu::Theme))
    }));
    app.hits.push((all, Hit::SheetClose));
    c.rect(all, p.shade, 0.66 * open);

    let temp = app.vitals.as_ref().map_or(Temp::Missing, |v| v.cpu_temp);
    let (driver, admin) = (temp != Temp::NeedsDriver, app.machine.admin);
    let done = matches!(temp, Temp::Read(_));
    // The same space on all four sides, unless the window is too low for that.
    const SIDE: f32 = 28.0;
    const STEP: f32 = 62.0;
    let edge = ((h - CAPTION - 16.0 - 219.0) / 2.0).clamp(20.0, SIDE);
    let (sw, sh) = (500.0f32.min(w - 32.0), 219.0 + 2.0 * edge);
    let y = CAPTION + ((h - CAPTION - sh) / 2.0).max(0.0);
    let r = Rect::new(c.snap((w - sw) / 2.0), c.snap(y), sw, sh).shift(0.0, (1.0 - open) * 10.0);
    c.layer(r.inset(-1.0));
    c.round_rect(r, 16.0, p.panel, 1.0);
    c.round_border(r, 16.0, p.edge);
    app.hits.push((r, Hit::Sheet));
    let (x, top) = (r.x + SIDE, r.y + edge);
    c.text(x, top + 23.0, Align::Left, HEADING, p.text, if done { "CPU temperature is on" } else { "Show the CPU temperature" });
    let sc = c.scale;
    let note = if done {
        "It's in the CPU box now."
    } else if driver && admin {
        "PawnIO gave no reading. F12 copies a report."
    } else {
        "Play on FACEIT? Skip this. Its anti-cheat blocks PawnIO."
    };
    for (i, (l, ink)) in [
        ("Processors only hand their temperature to a driver. PawnIO is a small", p.text2),
        ("signed one made for this. LibreHardwareMonitor uses it too.", p.text2),
        (note, p.text),
    ]
    .into_iter()
    .enumerate()
    {
        let l = c.text.fit(SMALL, l, sw - 2.0 * SIDE, sc);
        c.text(x, top + 49.0 + i as f32 * 19.0 + (i / 2) as f32 * 4.0, Align::Left, SMALL, ink, &l);
    }
    let steps = [
        ("1", "Install PawnIO", if driver { "Installed." } else { "Choose the official edition when it asks." }, driver, Hit::SheetSite, "Get PawnIO"),
        ("2", "Open bobamanager as admin", if admin { "Running as admin." } else { "Windows then asks each time you open it." }, admin, Hit::SheetAdmin, "Reopen as admin"),
    ];
    let mut lead = 1.0;
    for (i, (n, what, state, ok, hit, label)) in steps.into_iter().enumerate() {
        let y = top + 110.0 + i as f32 * STEP;
        c.rect(Rect::new(x, y, r.w - 2.0 * SIDE, c.hair()), p.line, 1.0);
        c.text(x, y + 26.0, Align::Left, DATA, p.text3, n);
        c.text(x + 24.0, y + 26.0, Align::Left, LABEL, p.text, what);
        c.text(x + 24.0, y + 45.0, Align::Left, SMALL, if ok { p.text3 } else { p.text2 }, state);
        if !ok {
            let bw = (c.measure(LABEL, label) + 30.0).ceil();
            button(app, c, Rect::new(r.right() - SIDE - bw, y + (STEP - 32.0) / 2.0, bw, 32.0), hit, label, "", 1.0, lead, 1.0);
            lead = 0.0;
        }
    }
    button(app, c, Rect::new(r.right() - SIDE - 68.0, top, 68.0, 32.0), Hit::SheetClose, "Close", "", 1.0, 0.0, 1.0);
    c.fade(open);
    if !app.sheet {
        app.hits = old;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(a: Rect, b: Rect) -> bool {
        a.right() <= b.x + 0.01 || b.right() <= a.x + 0.01 || a.bottom() <= b.y + 0.01 || b.bottom() <= a.y + 0.01
    }

    #[test]
    fn everything_fits_at_every_size() {
        let mut seen = Vec::new();
        for (w, full) in (520..3900).step_by(7).flat_map(|w| [(w, false), (w, true)]) {
            for h in (330..2200).step_by(11) {
                let l = layout(w as f32, h as f32, full);
                assert_eq!(l.beside, full && w >= 820 && h >= 382 || l.beside, "{w} x {h}");
                assert!(full || !l.beside, "{w} x {h}");
                let at = format!("{w} x {h}: {l:?}");
                for (i, a) in [l.gpu, l.cpu, l.ram, l.list, l.foot].into_iter().enumerate() {
                    assert!(a.x >= 0.0 && a.y >= 0.0 && a.right() <= w as f32 + 0.01 && a.bottom() <= h as f32 + 0.01, "{at}");
                    for b in [l.gpu, l.cpu, l.ram, l.list, l.foot].into_iter().skip(i + 1) {
                        assert!(apart(a, b), "{a:?} on {b:?} in {at}");
                    }
                }
                // Always room for the heading and at least two tasks.
                assert!(l.list.h >= HEAD + 5.0 + 2.0 * ROW, "{at}");
                assert!(l.list.w >= 480.0, "{at}");
                for (chart, of) in [(l.gpu_chart, l.gpu), (l.cpu_chart, l.cpu), (l.ram_chart, l.ram)] {
                    let (Some(a), Some(first)) = (chart, l.gpu_chart) else { continue };
                    assert_eq!((a.x, a.w), (first.x, first.w), "the same moment sits at the same x: {at}");
                    assert!(a.w >= 60.0 && a.h >= 80.0, "{at}");
                    assert!(l.back + 4 <= HISTORY, "{at}");
                    assert!(a.y >= of.y && a.bottom() <= of.bottom() + 0.01 && a.right() <= of.right() + 0.01, "{at}");
                }
                if let (Some(t), Some(c)) = (l.threads, l.cpu_chart) {
                    let b = l.threads_box.unwrap_or(l.cpu);
                    assert!(apart(t, c) && t.w >= 100.0 && t.h >= if l.columns { 24.0 } else { 40.0 }, "{at}");
                    assert!(t.x >= b.x && t.right() <= b.right() && t.bottom() <= b.bottom() - 12.0, "{at}");
                }
                assert!((5.5..11.8).contains(&l.step), "{at}");
                if !seen.contains(&l.size) {
                    seen.push(l.size);
                }
            }
        }
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn every_box_is_even_all_around() {
        use crate::gfx::{List, TextEngine};
        let (mut text, mut list) = (TextEngine::new(None), List::default());
        for (w, h) in [(520, 330), (900, 400), (520, 460), (700, 520), (960, 520), (1280, 420), (940, 784), (1280, 1392), (1280, 720), (1920, 1032), (2560, 1392), (3840, 2100)] {
            let l = layout(w as f32, h as f32, w >= 1200);
            let k = kit(l.size);
            let mut a = worst(0);
            a.full = w >= 1200;
            for t in [0.0, 5000.0] {
                a.motion.begin(t);
                list.begin(w, h, 1.0);
                draw(&mut a, &mut Canvas::new(&mut list, 1.0, &mut text), 0);
            }
            let texts = list.texts();
            let near = |what: &str, got: f32, want: f32| assert!((got - want).abs() <= 1.5, "{what} is {got}, not {want}, in {w} x {h} ({:?})", l.size);
            let all: Vec<(&str, Rect)> = [("GPU", Some(l.gpu)), ("CPU", Some(l.cpu)), ("RAM", Some(l.ram)), ("threads", l.threads_box)].into_iter().filter_map(|(n, r)| Some((n, r?))).collect();
            for (name, r) in &all {
                let its: Vec<Rect> = texts.iter().copied().filter(|t| !apart(*t, *r)).collect();
                let most = |f: fn(&Rect) -> f32| its.iter().map(f).fold(f32::MIN, f32::max);
                // Large digits lean out a little, so that they look aligned.
                near(&format!("{name}, left"), -most(|t| -t.x - t.h * 0.05) - r.x, k.pad);
                let (up, down) = (-most(|t| -t.y) - r.y, r.bottom() - most(|t| t.bottom()));
                if l.size == Size::Strip || l.size == Size::Small && l.threads_box.is_none() {
                    // As low as these get, they only have to be in the middle.
                    near(&format!("{name}, top"), up, down);
                    continue;
                }
                near(&format!("{name}, top"), up, k.pad);
                // Not every box has text at the far end.
                if l.size != Size::Small || *name == "RAM" || *name == "threads" {
                    near(&format!("{name}, right"), r.right() - most(|t| t.right()), k.pad);
                }
                if l.columns || matches!(*name, "GPU" | "CPU") {
                    near(&format!("{name}, bottom"), down, k.pad);
                }
            }
            // The same space between any two boxes, and the same size side by
            // side and on top of each other.
            if let Some(b) = l.threads_box {
                let gaps = [l.ram.x - l.gpu.right(), l.cpu.y - l.gpu.bottom(), b.x - l.cpu.right(), b.y - l.ram.bottom()];
                assert!(gaps.iter().all(|g| (g - gaps[0]).abs() < 0.01), "{gaps:?}");
                assert!((l.gpu.w, l.gpu.h, l.ram.w, l.ram.h) == (l.cpu.w, l.cpu.h, b.w, b.h) && l.gpu.h == l.ram.h);
                assert_eq!((l.gpu.x, l.ram.right()), (PAD, w as f32 - PAD));
            } else if l.size != Size::Strip {
                assert!((l.cpu.y - l.gpu.bottom() - (l.ram.y - l.cpu.bottom())).abs() < 0.01 && l.ram.h == l.gpu.h);
                near("the space left of the list", l.list.x - l.ram.right(), SPLIT);
                assert_eq!((l.gpu.x, l.list.right()), (PAD, w as f32 - PAD));
            }
        }
    }

    #[test]
    fn stretches_of_time_read_well() {
        let said: Vec<String> = [15_000, 30_020, 59_800, 60_900, 90_000, 119_500, 180_300, 300_000, 143_000].into_iter().map(stretch).collect();
        assert_eq!(said, ["last 15 s", "last 30 s", "last minute", "last minute", "last 90 s", "last 2 minutes", "last 3 minutes", "last 5 minutes", "last 2.4 minutes"]);
        let said: Vec<String> = [300, 1_000, 59_400, 60_000, 102_000].into_iter().map(ago).collect();
        assert_eq!(said, ["now", "1 s ago", "59 s ago", "1 min ago", "1 min 42 s ago"]);
    }

    #[test]
    fn a_question_always_says_who_its_about() {
        use crate::gfx::{List, TextEngine};
        let (mut text, mut list) = (TextEngine::new(None), List::default());
        list.begin(100, 100, 1.0);
        let mut c = Canvas::new(&mut list, 1.0, &mut text);
        for name in ["srcds", "Wi", "Steam Client WebHelper", "A program whose name is so long that it can't fit anywhere"] {
            for which in [None, Some(Which::In("darkrp".into())), Some(Which::In("zombie survival test server".into())), Some(Which::File), Some(Which::Both("Python311".into())), Some(Which::Pid(123_456))] {
                let of = matches!(which, Some(Which::Pid(_))).then_some(1);
                let t = Task { name: name.into(), exe: "launcher_helper_64.exe".into(), count: 3, which, of, ..Task::default() };
                let (says, bw) = verb(&mut c, &t);
                // As much as there is in the smallest window.
                let least = MIN_SIZE.0 - PAD - BUTTON - 10.0 - bw - 16.0 - PAD;
                for room in [least, least + 60.0, least + 200.0, 1200.0] {
                    let q = question(&mut c, &t, &says, room, true).unwrap_or_else(|| panic!("nothing about {} in {room} px", t.title()));
                    assert!(c.measure(LABEL, &q) <= room + 0.01, "{q}");
                    let who = match &t.which {
                        None if says.ends_with(name) => continue,
                        None => name,
                        Some(Which::In(f)) => f,
                        Some(Which::File | Which::Both(_)) => &t.exe,
                        Some(Which::Pid(_)) => "PID 123456",
                    };
                    assert!(q.contains(&who[..6.min(who.len())]), "{q} doesn't mention {who}, and the button says {says}");
                }
            }
        }
    }

    /// The states with the most to say, and the longest things to say it with.
    fn worst(state: u32) -> App {
        let mut a = App::new(Machine { cpu: "Ryzen Threadripper PRO 7995WX".into(), gpu: "Radeon RX 7900 XTX Phantom Gaming".into(), admin: false, cpu_hot: 90.0 });
        let names = ["Garry's Mod", "Steam Client WebHelper", "Windows Audio Device Graph Isolation", "A program whose name is so long that it can't fit anywhere", "Wi", "原神"];
        let vitals = Vitals {
            cpu: 100.0,
            threads: vec![100.0; [12, 24, 1, 64, 128][state as usize % 5]],
            cpu_temp: match state {
                1 => Temp::NeedsDriver,
                2 => Temp::Missing,
                _ => Temp::Read(if state == 3 { 100.0 } else { 88.0 }),
            },
            gpu: (state != 4).then_some(100.0),
            gpu_temp: (state != 4).then_some(if state == 3 { 104.0 } else { 84.0 }),
            gpu_hot: 90.0,
            vram_used: 23 << 30,
            vram_total: 24 << 30,
            ram_used: 188 << 30,
            ram_total: 192 << 30,
        };
        let task = |i: u32| Task {
            id: i,
            exe: format!("some-rather-long-file-name-{i}.exe").into(),
            name: names[i as usize % names.len()].into(),
            count: 1 + i % 3 * 99,
            now: Use { cpu: 100.0, ram: 1 << (22 + i), gpu: (i % 4 > 0).then_some(100.0), all: 0.0 },
            was: Use::default(),
            ram_pct: 100.0,
            hung: state == 5 && i < 4,
            // Several of them share a name.
            folders: format!(r"Program Files\Some Company {i}\bin").into(),
            shell: i == 0,
            ..Task::default()
        };
        for i in 0..80 {
            let tasks: Vec<Task> = (0..14).map(task).collect();
            let part = |i: u32| Part { id: PART | i, of: 1, pid: 999_990 + i, now: Use { cpu: 100.0, ram: 1 << 40, gpu: None, all: 0.0 }, hung: i == 2, ..Part::default() };
            let sample = Sample { at: i * 1000, span: 1000, vitals: vitals.clone(), tasks, parts: (0..9).map(part).collect(), self_cpu: 0.1, self_ram: 123 << 20 };
            a.update(sample, i * 1000);
        }
        match state {
            6 => a.say("Another app is holding the clipboard. Try again.".into(), u64::MAX / 2),
            7 => a.stuck = true,
            8 => (a.held, a.ctrl) = (true, true),
            9 => a.sheet = true,
            10..=15 => {
                a.activate(Hit::Row(state - 10), 0);
                a.activate(Hit::End, 0);
            }
            17 => drop(a.activate(Hit::Row(3), 0)),
            18..=20 => {
                a.words = (0..9).map(|i| (PART | i, "-console -game garrysmod +map rp_downtown_v4c_v2 +maxplayers 64 -port 27015".into())).collect();
                a.unfold(1);
                a.activate(Hit::Row(PART | 1), 0);
                if state == 19 {
                    a.activate(Hit::End, 0);
                }
                if state == 20 {
                    a.track = Rect::new(0.0, 100.0, 10.0, 400.0);
                    a.context(None, 0);
                }
            }
            _ => {}
        }
        a
    }

    #[test]
    fn no_text_ever_runs_into_anything() {
        use crate::gfx::{List, TextEngine};
        let mut text = TextEngine::new(None);
        let mut list = List::default();
        let step = if cfg!(debug_assertions) { 5 } else { 1 };
        for state in 0..20 {
            for scale in [1.0, 1.5] {
                for (w, h) in (520..2700).step_by(53 * step).flat_map(|w| (330..1500).step_by(47 * step).map(move |h| (w, h))) {
                    let (dw, dh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
                    let mut a = worst(state);
                    // Both layouts, turn about.
                    a.full = (w / 53 + h / 47) % 2 == 0;
                    for t in [0.0, 5000.0] {
                        a.motion.begin(t);
                        list.begin(dw, dh, scale);
                        draw(&mut a, &mut Canvas::new(&mut list, scale, &mut text), 0);
                        if state == 16 {
                            a.mouse_move(400.0, 100.0, 0);
                        }
                    }
                    let at = format!("state {state}, {w} x {h} at {scale}");
                    let all = list.texts();
                    // The setup panel covers what's behind it.
                    let all = if state == 9 { &all[all.len() - 12..] } else { &all[..] };
                    for (i, a) in all.iter().enumerate() {
                        assert!(a.x >= 0.0 && a.right() <= dw as f32 && a.y >= 0.0 && a.bottom() <= dh as f32, "{a:?} leaves the window, {at}");
                        for b in &all[i + 1..] {
                            assert!(apart(*a, *b), "{a:?} runs into {b:?}, {at}");
                        }
                    }
                    for (i, (r, hit)) in a.hits.iter().enumerate() {
                        // Two of a kind would share one place for their hint.
                        assert!(hit.tip(true).is_none() || a.hits[i + 1..].iter().all(|o| o.1 != *hit), "two {hit:?}, {at}");
                        if matches!(hit, Hit::End | Hit::ConfirmEnd | Hit::CancelEnd | Hit::SetupTemp | Hit::Open(_) | Hit::Sort(_) | Hit::SheetClose | Hit::SheetSite | Hit::SheetAdmin) && !(state == 9 && r.w > 300.0) {
                            let r = Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
                            for t in all {
                                let inside = t.x >= r.x && t.right() <= r.right() + 0.01;
                                assert!(inside || apart(*t, r), "{hit:?} at {r:?} cuts {t:?}, {at}");
                            }
                        }
                    }
                }
            }
        }
    }
}
