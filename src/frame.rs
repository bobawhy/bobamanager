//! Turns the app's state into pixels, a band at a time.

use crate::app::App;
use crate::gfx::{Canvas, Edge, List, Px, Side, TextEngine};
use crate::ui;

/// Pixels painted in one go. Few enough to stay in the processor's cache.
const BAND: i64 = 96 * 1024;

pub struct Painter {
    list: List,
    band: Vec<u32>,
    /// The same frame in the theme that's on its way out, and room to paint it.
    old: Option<(List, Vec<u32>)>,
    pub text: TextEngine,
}

impl Painter {
    pub fn new(text: TextEngine) -> Self {
        Painter { list: List::default(), band: Vec::new(), old: None, text }
    }

    /// Lets go of what can be made again, for when the window is hidden.
    pub fn rest(&mut self) {
        self.list = List::default();
        self.band = Vec::new();
        self.old = None;
        self.text.forget();
    }

    /// Draws the app as it looks at `now` milliseconds and hands over every
    /// area that changed since the last frame, or `all` of it. Returns how
    /// many pixels that was.
    pub fn frame(&mut self, app: &mut App, now: f64, size: (i32, i32), scale: f32, all: bool, mut put: impl FnMut(Px, &[u32])) -> i64 {
        app.motion.begin(now);
        self.text.tidy();
        self.list.begin(size.0, size.1, scale);
        if all {
            self.list.touch_all();
        }
        let (theme, spread) = app.spread();
        ui::draw(app, &mut Canvas::new(&mut self.list, scale, &mut self.text), theme);
        let edge = spread.map(|(from, k)| {
            // A new theme spreads out from the button that picked it.
            let (old, _) = self.old.get_or_insert_with(Default::default);
            old.begin(size.0, size.1, scale);
            ui::draw(app, &mut Canvas::new(old, scale, &mut self.text), from);
            let (x, y) = ui::theme_spot(app).map_or((size.0 as f32, 0.0), |(x, y)| (x * scale, y * scale));
            let reach = x.max(size.0 as f32 - x).hypot(y.max(size.1 as f32 - y));
            let soft = 90.0 * scale;
            let edge = Edge { x, y, r: k * (reach + soft), soft };
            self.list.over(old, &edge);
            edge
        });
        if edge.is_none() {
            self.old = None;
        }
        let mut painted = 0;
        for area in self.list.changed() {
            painted += area.area();
            let rows = (BAND / area.w() as i64).max(1) as i32;
            let mut y0 = area.y0;
            while y0 < area.y1 {
                let band = Px { y0, y1: (y0 + rows).min(area.y1), ..area };
                let n = band.area() as usize;
                if self.band.len() < n {
                    self.band.resize(n, 0);
                }
                let px = &mut self.band[..n];
                let side = edge.as_ref().map_or(Side::New, |e| e.side(&band));
                if side != Side::Old {
                    self.list.paint(band, px, &mut self.text);
                }
                if let (Some((old, room)), true) = (&mut self.old, side != Side::New) {
                    if side == Side::Old {
                        old.paint(band, px, &mut self.text);
                    } else {
                        room.resize(room.len().max(n), 0);
                        old.paint(band, &mut room[..n], &mut self.text);
                        edge.as_ref().inspect(|e| e.blend(band, px, &room[..n]));
                    }
                }
                put(band, px);
                y0 = band.y1;
            }
        }
        painted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::*;

    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
        fn load(&mut self) -> f32 {
            let r = self.roll(1000) as f32 / 10.0;
            // Idle and maxed out are the common cases, and the odd ones.
            match self.roll(6) {
                0 => 0.0,
                1 => 100.0,
                _ => r,
            }
        }
    }

    fn sample(d: &mut Dice, now: u64) -> Sample {
        let threads = [1, 2, 12, 16, 32, 64, 128][d.roll(7) as usize];
        let temp = |d: &mut Dice| match d.roll(5) {
            0 => Temp::NeedsDriver,
            1 => Temp::NeedsAdmin,
            2 => Temp::Missing,
            _ => Temp::Read(30.0 + d.roll(80) as f32),
        };
        let gpu = (d.roll(8) > 0).then(|| d.load());
        let vitals = Vitals {
            cpu: d.load(),
            threads: (0..threads).map(|_| d.load()).collect(),
            cpu_temp: temp(d),
            gpu,
            gpu_temp: gpu.map(|_| 20.0 + d.roll(90) as f32),
            gpu_hot: 85.0,
            vram_used: d.roll(12 << 30),
            vram_total: [0, 12 << 30][d.roll(2) as usize],
            ram_used: d.roll(128 << 30),
            ram_total: 128 << 30,
        };
        let names = ["Garry's Mod", "", "Блокнот", "A program with quite a long name that can't possibly fit in there", "原神", "x", "🎮 Game"];
        let tasks: Vec<Task> = (0..d.roll(60) as u32)
            .map(|i| Task {
                id: i,
                exe: format!("{i}.exe").into(),
                name: names[(i % 7) as usize].into(),
                count: 1 + d.roll(3) as u32 * 70,
                now: Use { cpu: d.load(), ram: d.roll(40 << 30), gpu: (d.roll(4) > 0).then(|| d.load()), all: 0.0 },
                was: Use::default(),
                ram_pct: d.load(),
                locked: i % 5 == 0,
                own: i == 5,
                shell: i == 2,
                hung: d.roll(30) == 0,
                folders: format!(r"Games\{}\bin", i % 9).into(),
                ..Task::default()
            })
            .collect();
        // Some of them come and go.
        let few = |t: &Task, d: &mut Dice| (0..t.count.min(9)).filter(|_| d.roll(6) > 0).collect::<Vec<_>>();
        let mut parts = Vec::new();
        for t in tasks.iter().filter(|t| t.id < 12) {
            for i in few(t, d) {
                parts.push(Part { id: PART | t.id << 8 | i, of: t.id, pid: t.id * 100 + i, created: 1, now: Use { cpu: d.load(), ram: d.roll(1 << 30), gpu: Some(0.0), all: 0.0 }, ram_pct: 1.0, hung: d.roll(40) == 0 });
            }
        }
        Sample { vitals, tasks, parts, self_cpu: d.load() / 50.0, self_ram: d.roll(50 << 20), span: d.roll(3000), at: now - d.roll(2) * now.min(900) }
    }

    fn poke(app: &mut App, d: &mut Dice, size: (f32, f32), now: u64) {
        let at = (d.roll(size.0 as u64 + 40) as f32 - 20.0, d.roll(size.1 as u64 + 40) as f32 - 20.0);
        let key = |i: u64| {
            use Key::*;
            [Up, Down, Left, Right, PageUp, PageDown, Home, End, Tab(false), Tab(true), Enter, Escape, Delete][i as usize]
        };
        match d.roll(14) {
            12 => app.unfold(d.roll(9) as u32),
            13 => {
                let on = app.hits.get(d.roll(app.hits.len().max(1) as u64) as usize).map(|h| h.0.mid());
                match d.roll(3) {
                    0 => drop(app.context(on, now)),
                    1 => on.into_iter().for_each(|at| app.double_click(at.0, at.1, now)),
                    _ => app.words = (0..9).map(|i| (PART | (i / 3) << 8 | i % 3, "Facepunch Wiki - Mozilla Firefox".into())).collect(),
                }
            }
            0 | 1 => app.update(sample(d, now), now),
            2 => drop(app.mouse_move(at.0, at.1, now)),
            3 => drop(if d.roll(3) > 0 { app.mouse_move(at.0, at.1, now) } else { app.moved_below(at.0, at.1) }),
            4 | 5 => {
                // Aim at something real half of the time.
                let n = app.hits.len().max(1) as u64;
                let at = app.hits.get(d.roll(2 * n) as usize).map_or(at, |h| h.0.mid());
                app.mouse_down(at.0, at.1, now);
                if d.roll(4) > 0 {
                    app.mouse_up(at.0, at.1, now + 1);
                }
            }
            6 | 7 => drop(app.key(key(d.roll(13)), now)),
            8 => drop(app.wheel(d.roll(9) as i32 - 4, now)),
            9 => drop(app.letter(['a', 'g', '1', '3', ' ', 'б'][d.roll(6) as usize], now)),
            10 => match d.roll(5) {
                0 => drop(app.mouse_leave()),
                1 => app.active = !app.active,
                2 => app.ctrl = !app.ctrl,
                3 => app.end_finished(d.roll(9) as u32, EndResult::Ended(2), now),
                _ => app.stuck = !app.stuck,
            },
            _ => app.record(sample(d, now).vitals, now),
        }
    }

    /// The whole point of `List` is to skip pixels that can't have changed.
    /// Whatever happens, the result has to match painting everything.
    #[test]
    fn painting_only_what_changed_misses_nothing() {
        // Thorough in release builds, a quick look otherwise, and as long as
        // you like with SOAK=first..last.
        let (mut seeds, steps) = if cfg!(debug_assertions) { (1..3, 30) } else { (1..13, 160) };
        if let Some((from, to)) = std::env::var("SOAK").ok().as_deref().and_then(|s| s.split_once("..")) {
            seeds = from.parse().unwrap()..to.parse().unwrap();
        }
        for seed in seeds {
            let mut d = Dice(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15));
            let mut app = App::new(Machine { cpu: "Ryzen 5 7600X".into(), gpu: "Radeon RX 6750 XT".into(), admin: false, cpu_hot: 90.0 });
            let scale = [1.0, 1.25, 1.5, 2.0][d.roll(4) as usize];
            let size = ((520.0 + d.roll(1100) as f32) * scale, (330.0 + d.roll(700) as f32) * scale);
            let (w, h) = (size.0 as i32, size.1 as i32);
            let (mut a, mut b) = (Painter::new(TextEngine::new(None)), Painter::new(TextEngine::new(None)));
            let (mut some, mut full) = (vec![0u32; (w * h) as usize], vec![0u32; (w * h) as usize]);
            let copy = |to: &mut Vec<u32>, r: Px, px: &[u32]| {
                for (y, row) in (r.y0..r.y1).zip(px.chunks_exact(r.w() as usize)) {
                    let i = (y * w + r.x0) as usize;
                    to[i..i + row.len()].copy_from_slice(row);
                }
            };
            let mut now = 0.0;
            for step in 0..steps {
                now += [1.0, 7.0, 16.6, 90.0, 400.0, 3000.0][d.roll(6) as usize];
                app.motion.now = now;
                poke(&mut app, &mut d, (w as f32 / scale, h as f32 / scale), now as u64);
                for _ in 0..1 + d.roll(4) {
                    now += 8.0;
                    a.frame(&mut app, now, (w, h), scale, false, |r, px| copy(&mut some, r, px));
                    b.frame(&mut app, now, (w, h), scale, true, |r, px| copy(&mut full, r, px));
                    // Drawing must not change what there is to draw.
                    let odd = a.list.dump().into_iter().zip(b.list.dump()).find(|(x, y)| x != y);
                    assert!(odd.is_none(), "seed {seed}, step {step}: {odd:?}");
                    app.rehover();
                    if let Some(i) = (0..some.len()).find(|&i| some[i] != full[i]) {
                        panic!("seed {seed}, step {step}: pixel {}, {} of {w} x {h} is stale", i as i32 % w, i as i32 / w);
                    }
                }
            }
        }
    }

    /// However wild the clicking and typing, a task only ends if its own
    /// question was up and its button was pressed.
    #[test]
    fn nothing_ends_unasked() {
        let mut ended = 0;
        let soak = std::env::var("SOAK").ok().and_then(|s| s.split_once("..").and_then(|s| s.1.parse().ok()));
        for seed in 1..=soak.unwrap_or(if cfg!(debug_assertions) { 15 } else { 500u64 }) {
            let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut app = App::new(Machine::default());
            let mut p = Painter::new(TextEngine::new(None));
            let (mut now, mut down) = (1000u64, None);
            app.update(sample(&mut d, now), now);
            for step in 0..150 {
                now += [2, 30, 90, 200, 450, 1100][d.roll(6) as usize];
                app.motion.now = now as f64;
                p.frame(&mut app, now as f64, (940, 764), 1.0, false, |_, _| {});
                app.rehover();
                let (asking, focus) = (app.asking, app.focus);
                // Mostly the footer, where it could go wrong.
                let at = match d.roll(4) {
                    0 => (d.roll(940) as f32, d.roll(764) as f32),
                    1 => app.pointer,
                    _ => (560.0 + d.roll(360) as f32, 736.0),
                };
                let cmd = match d.roll(15) {
                    0 => {
                        app.update(sample(&mut d, now), now);
                        None
                    }
                    12 => {
                        app.unfold(d.roll(9) as u32);
                        None
                    }
                    13 => {
                        app.context(Some((100.0, 380.0 + d.roll(300) as f32)), now);
                        None
                    }
                    14 => {
                        app.double_click(at.0, at.1, now);
                        down = None;
                        app.mouse_cancel();
                        None
                    }
                    1..=4 => {
                        app.mouse_move(at.0, at.1, now);
                        app.mouse_down(at.0, at.1, now);
                        down = Some((now, app.hit(at.0, at.1), asking));
                        None
                    }
                    5..=7 => {
                        let cmd = app.mouse_up(app.pointer.0, app.pointer.1, now);
                        if let (Some(Cmd::End(id)), Some((when, hit, asked))) = (&cmd, down) {
                            let (task, since) = asked.expect("nothing was asked when the button went down");
                            assert_eq!((task, hit), (*id, Some(Hit::ConfirmEnd)), "seed {seed}, step {step}");
                            assert!(when >= since + 400, "too soon to have read it: seed {seed}, step {step}");
                        }
                        cmd
                    }
                    8 => {
                        let id = app.rows.first().map(|t| t.id);
                        app.selected = id;
                        app.key(Key::Delete, now)
                    }
                    9 => {
                        app.end_finished(d.roll(9) as u32, EndResult::Ended(2), now);
                        None
                    }
                    _ => {
                        use Key::*;
                        let key = [Up, Down, Left, Right, Home, End, Tab(false), Tab(true), Enter, Enter, Enter, Escape, Delete][d.roll(13) as usize];
                        let cmd = app.key(key, now);
                        if let Some(Cmd::End(id)) = cmd {
                            assert_eq!((asking.map(|a| a.0), focus, key), (Some(id), Some(Hit::ConfirmEnd), Enter), "seed {seed}, step {step}");
                        }
                        cmd
                    }
                };
                ended += matches!(cmd, Some(Cmd::End(_))) as u32;
            }
        }
        assert!(ended > 0, "the test never got that far");
        println!("{ended} tasks ended, all of them on purpose");
    }

    #[test]
    fn any_size_draws_without_trouble() {
        let mut d = Dice(77);
        for i in 0..if cfg!(debug_assertions) { 40 } else { 260 } {
            let mut app = App::new(Machine::default());
            let scale = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.5][d.roll(7) as usize];
            let size = if i < 20 { (1 + d.roll(300) as i32, 1 + d.roll(300) as i32) } else { (d.roll(3000) as i32 + 1, d.roll(2200) as i32 + 1) };
            let mut p = Painter::new(TextEngine::new(None));
            let mut now = 0.0;
            for _ in 0..12 {
                now += 60.0;
                app.motion.now = now;
                poke(&mut app, &mut d, (size.0 as f32 / scale, size.1 as f32 / scale), now as u64);
                p.frame(&mut app, now, size, scale, false, |r, px| {
                    assert!(r.x0 >= 0 && r.y0 >= 0 && r.x1 <= size.0 && r.y1 <= size.1);
                    assert_eq!(px.len() as i64, r.area());
                });
            }
        }
    }
}
