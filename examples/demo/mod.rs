//! Sample data and a pretend screen, shared by the other examples. Frames go
//! through the same painter as the real window.
#![allow(dead_code)]
use bobamanager::{app::*, frame::Painter, gfx::*, theme};
use std::rc::Rc;

pub const GB: f32 = 1073741824.0;
pub const TOTAL: f32 = 31.1 * GB;

pub fn wave(i: usize, a: f32, b: f32, seed: f32) -> f32 {
    let t = i as f32 + seed;
    let v = (t * 0.21).sin() * 0.5 + (t * 0.53 + 1.3).sin() * 0.3 + (t * 1.7).sin() * 0.2;
    a + b * v
}

pub fn swatch(r: u8, g: u8, b: u8, px: u32) -> Icon {
    let s = px * 4;
    let mut v = vec![0u8; (s * s * 4) as usize];
    let rad = s as f32 * 0.26;
    for y in 0..s {
        for x in 0..s {
            let q = |p: u32| ((p as f32 + 0.5 - s as f32 / 2.0).abs() - (s as f32 / 2.0 - rad)).max(0.0);
            if q(x).hypot(q(y)) <= rad {
                let i = ((y * s + x) * 4) as usize;
                v[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
    }
    Icon::scaled(&v, s, px, 0.0)
}

type Row = (u32, &'static str, &'static str, u32, f32, f32, f32, bool, Option<(u8, u8, u8)>);
pub const LIST: &[Row] = &[
    (0, "gmod.exe", "Garry's Mod", 1, 11.8, 4.62, 38.4, false, Some((40, 120, 200))),
    (1, "RobloxStudioBeta.exe", "Roblox Studio", 1, 6.3, 2.91, 14.2, false, Some((200, 205, 210))),
    (2, "firefox.exe", "Firefox", 14, 2.4, 2.38, 1.9, false, Some((226, 110, 48))),
    (3, "blender.exe", "Blender", 1, 0.8, 1.74, 0.6, false, Some((214, 140, 60))),
    (4, "Discord.exe", "Discord", 6, 0.9, 0.61, 0.8, false, Some((110, 120, 200))),
    (5, "dwm.exe", "Desktop Window Manager", 1, 0.6, 0.14, 2.7, true, None),
    (6, "svchost.exe", "Service Host", 71, 0.4, 0.92, 0.0, true, None),
    (7, "Code.exe", "Visual Studio Code", 9, 0.5, 0.88, 0.1, false, Some((60, 140, 190))),
    (8, "steamwebhelper.exe", "Steam Client WebHelper", 7, 0.2, 0.54, 0.0, false, Some((50, 70, 90))),
    (9, "explorer.exe", "Windows Explorer", 2, 0.2, 0.21, 0.0, false, Some((230, 190, 90))),
    (10, "AutoHotkey64.exe", "AutoHotkey Unicode 64-bit", 2, 0.0, 0.01, 0.0, false, None),
    (11, "audiodg.exe", "Windows Audio Device Graph Isolation", 1, 0.3, 0.02, 0.0, true, None),
    (12, "SearchHost.exe", "Search", 1, 0.1, 0.19, 0.0, false, None),
    (13, "MsMpEng.exe", "Defender Antivirus", 1, 0.6, 0.24, 0.0, true, None),
    (14, "RadeonSoftware.exe", "AMD Software: Adrenalin Edition", 3, 0.1, 0.31, 0.4, false, Some((190, 60, 50))),
    (15, "Spotify.exe", "Spotify", 5, 0.3, 0.42, 0.2, false, Some((60, 170, 90))),
    (16, "OneDrive.exe", "Microsoft OneDrive", 1, 0.0, 0.09, 0.0, false, Some((40, 110, 190))),
    (17, "ShellExperienceHost.exe", "Windows Shell Experience Host", 1, 0.0, 0.06, 0.0, false, None),
    (18, "bobamanager.exe", "bobamanager", 1, 0.1, 0.0088, 0.0, true, None),
];

pub fn tasks(list: &[Row], jitter: impl Fn(u32, f32) -> f32) -> Vec<Task> {
    list.iter()
        .map(|&(id, exe, name, count, cpu, gb, gpu, locked, _)| Task {
            id,
            exe: exe.into(),
            name: name.into(),
            count,
            now: Use { cpu: jitter(id, cpu), ram: (gb * GB) as u64, gpu: Some(jitter(id + 50, gpu)), all: 0.0 },
            was: Use::default(),
            ram_pct: gb * GB / TOTAL * 100.0,
            locked,
            own: exe == "bobamanager.exe",
            shell: exe == "explorer.exe",
            ..Task::default()
        })
        .collect()
}

/// Splits programs up into processes: a big one, and ever smaller ones.
pub fn parts(tasks: &[Task]) -> Vec<Part> {
    let split = |t: &Task| -> Vec<Part> {
        let weight = |i: u32| 0.55f32.powi(i as i32) + 0.04;
        let sum: f32 = (0..t.count).map(weight).sum();
        let one = |i: u32| {
            let k = weight(i) / sum;
            let now = Use { cpu: t.now.cpu * k, ram: (t.now.ram as f32 * k) as u64, gpu: t.now.gpu.map(|g| if i < 2 { g / 2.0 } else { 0.0 }), all: 0.0 };
            Part { id: PART | t.id << 8 | i, of: t.id, pid: (1204 + (t.id * 7919 + i * 5644) % 23000) & !3, now, ram_pct: t.ram_pct * k, ..Part::default() }
        };
        (0..t.count).map(one).collect()
    };
    tasks.iter().flat_map(split).collect()
}

/// What the processes of some of them are for.
pub fn words(a: &mut App) {
    let known: &[(u32, &[&str])] = &[
        (2, &["Facepunch Wiki - Mozilla Firefox", "Page", "Page", "Graphics", "Page", "Network", "Page", "Helper"]),
        (4, &["#general - Discord", "Page", "Graphics", "Network", "Audio", "Crash reports"]),
        (3, &["-console -game garrysmod +map rp_downtown_v4c_v2 +maxplayers 64 -port 27015", "-console -game garrysmod +map gm_construct +maxplayers 16 -port 27016"]),
    ];
    for (id, says) in known {
        for (i, s) in says.iter().enumerate() {
            a.words.insert(PART | id << 8 | i as u32, (*s).into());
        }
    }
}

pub fn vitals(i: usize) -> Vitals {
    let threads = (0..12).map(|k| (wave(i, 22.0, 30.0, k as f32 * 7.3) + if k == 2 { 45.0 } else { 0.0 }).clamp(0.0, 100.0)).collect();
    Vitals {
        cpu: wave(i, 23.0, 14.0, 4.0),
        threads,
        cpu_temp: Temp::Read(58.0),
        gpu: Some(wave(i, 58.0, 26.0, 11.0)),
        gpu_temp: Some(64.0),
        gpu_hot: 85.0,
        vram_used: ((6.2 + 0.2 * (wave(i, 0.0, 1.0, 8.0) - wave(HISTORY - 1, 0.0, 1.0, 8.0))) * GB) as u64,
        vram_total: 12 << 30,
        // Steps up now and then, as when a program loads something.
        ram_used: ((17.9 - 2.6 * smoothstep((HISTORY - 70) as f32, (HISTORY - 58) as f32, i as f32) + 2.6 + 0.12 * (wave(i, 0.0, 1.0, 5.0) - wave(HISTORY - 1, 0.0, 1.0, 5.0))) * GB) as u64,
        ram_total: TOTAL as u64,
    }
}

/// 1 before `from`, 0 after `to`.
fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn app(scale: f32) -> App {
    let mut app = App::new(Machine { cpu: "Ryzen 5 7600X".into(), gpu: "Radeon RX 6750 XT".into(), admin: true, cpu_hot: 90.0 });
    let px = (20.0 * scale).round() as u32;
    for r in LIST {
        if let Some((a, b, c)) = r.8 {
            app.icons.insert(r.0, Some(Rc::new(swatch(a, b, c, px))));
        }
    }
    let mark = include_bytes!("../../assets/mark-96.bgra");
    app.mark = Some(Rc::new(Icon::scaled(mark, 96, (24.0 * scale).round() as u32, 0.0)));
    app.icons.insert(18, Some(Rc::new(Icon::scaled(mark, 96, px, 0.0))));
    app
}

pub fn feed(app: &mut App, i: usize, v: Vitals, now: u64) {
    let _ = i;
    let own = (0.09, 9 << 20);
    let tasks = tasks(LIST, |_, v| v);
    app.update(Sample { at: now, span: 1000, vitals: v, parts: parts(&tasks), tasks, self_cpu: own.0, self_ram: own.1 }, now);
}

/// Puts the app into one of the states worth looking at.
pub fn pose(state: &str, scale: f32) -> App {
    let mut a = app(scale);
    a.machine.admin = !matches!(state, "sheet" | "setup");
    for i in 0..HISTORY {
        let mut v = vitals(i);
        match state {
            "sheet" | "setup" => v.cpu_temp = Temp::NeedsDriver,
            "admin" => v.cpu_temp = Temp::NeedsAdmin,
            "nogpu" => (v.gpu, v.gpu_temp) = (None, None),
            "hot" => (v.cpu_temp, v.gpu_temp) = (Temp::Read(94.0), Some(91.0)),
            "full" => {
                (v.cpu, v.gpu) = (100.0, Some(100.0));
                v.threads.fill(100.0);
                (v.cpu_temp, v.gpu_temp) = (Temp::Read(100.0), Some(102.0));
                (v.ram_used, v.ram_total) = ((126.9 * GB) as u64, (127.1 * GB) as u64);
            }
            _ if i == HISTORY - 40 => (v.cpu_temp, v.gpu_temp) = (Temp::Read(71.0), Some(78.0)),
            _ => {}
        }
        feed(&mut a, i, v, i as u64 * 1000);
    }
    words(&mut a);
    if let Some(i) = theme::THEMES.iter().position(|t| state == t.key) {
        a.theme = i;
    }
    a
}

/// Does what leads to that state, once the window has been drawn.
pub fn act(a: &mut App, state: &str) {
    match state {
        "menu" => {
            a.activate(Hit::Open(Menu::Theme), 0);
            a.menu_at = 2;
        }
        "rate" => drop(a.activate(Hit::Open(Menu::Rate), 0)),
        "rate-notice" => {
            a.activate(Hit::Open(Menu::Rate), 0);
            a.say("Sensor report copied. Paste it anywhere.".into(), 0);
        }
        "select" => {
            a.activate(Hit::Row(2), 0);
            a.hover = Some(Hit::Row(4));
        }
        "confirm" => {
            a.activate(Hit::Row(2), 0);
            a.activate(Hit::End, 0);
        }
        "keys" => {
            a.key(Key::Down, 0);
            a.key(Key::Delete, 0);
        }
        "explorer" => {
            a.selected = Some(9);
            a.activate(Hit::End, 0);
        }
        "locked" => {
            a.set_sort(Sort::Gpu);
            a.selected = Some(5);
        }
        "ram" => a.set_sort(Sort::Ram),
        "sheet" => a.sheet = true,
        "hung" => a.rows[3].hung = true,
        "twins" | "twins-end" => {
            let mut list = tasks(LIST, |_, v| v);
            for (i, folders) in [(3, r"Servers\darkrp"), (4, r"Servers\zombie survival test")] {
                (list[i].exe, list[i].name, list[i].folders) = ("srcds.exe".into(), "srcds".into(), folders.into());
            }
            // Two parts of one program, side by side.
            (list[14].exe, list[14].name) = ("lghub_agent.exe".into(), "LGHUB".into());
            (list[15].exe, list[15].name) = ("lghub.exe".into(), "LGHUB".into());
            for id in [14, 15] {
                a.icons.remove(&id);
                a.names.remove(&id);
            }
            a.icons.remove(&3);
            a.icons.remove(&4);
            a.names.remove(&3);
            a.names.remove(&4);
            let at = HISTORY as u64 * 1000;
            a.update(Sample { at, vitals: vitals(HISTORY), parts: parts(&list), tasks: list, ..Sample::default() }, at);
            a.activate(Hit::Row(if state == "twins" { 4 } else { 15 }), 0);
            if state == "twins-end" {
                a.activate(Hit::End, 0);
            }
        }
        "notice" => a.end_finished(2, EndResult::Ended(14), 0),
        "refused" => a.end_finished(8, EndResult::Denied { ended: 0 }, 0),
        "long" => {
            a.activate(Hit::Row(8), 0);
            a.activate(Hit::End, 0);
        }
        "open" => a.unfold(4),
        "open-many" => {
            a.unfold(2);
            a.activate(Hit::Row(PART | 2 << 8 | 1), 0);
        }
        "open-end" => {
            a.unfold(4);
            a.activate(Hit::Row(PART | 4 << 8 | 1), 0);
            a.activate(Hit::End, 0);
        }
        "servers" | "servers-end" => {
            let mut list = tasks(LIST, |_, v| v);
            (list[3].exe, list[3].name, list[3].count, list[3].folders) = ("srcds.exe".into(), "srcds".into(), 2, r"D:\Servers\garrysmod".into());
            (a.names.remove(&3), a.icons.remove(&3));
            let at = HISTORY as u64 * 1000;
            a.update(Sample { at, vitals: vitals(HISTORY), parts: parts(&list), tasks: list, ..Sample::default() }, at);
            a.unfold(3);
            a.activate(Hit::Row(PART | 3 << 8 | 1), 0);
            if state == "servers-end" {
                a.activate(Hit::End, 0);
            }
        }
        "context" | "context-low" => {
            a.rows.iter_mut().for_each(|t| t.folders = r"C:\Games".into());
            let (id, dy) = if state == "context" { (2, 0.0) } else { (15, 6.0) };
            let at = a.hits.iter().find(|h| h.1 == Hit::Row(id)).map(|h| h.0.mid()).unwrap_or_default();
            a.context(Some((at.0 - 180.0, at.1 + dy)), 1_000_000);
            a.menu_at = 0;
        }
        "ending" => {
            a.activate(Hit::Row(2), 0);
            a.activate(Hit::End, 0);
            a.activate(Hit::ConfirmEnd, 0);
        }
        "held" => (a.held, a.ctrl) = (true, true),
        "tip" => a.hover = Some(Hit::Sort(Sort::Combined)),
        "pick" => a.hover = Some(Hit::Hint(Hint::Pick)),
        "peak" => a.hover = Some(Hit::Hint(Hint::GpuPeak)),
        "pill" => a.hover = Some(Hit::Open(Menu::Theme)),
        "scrub" => drop(a.mouse_move(520.0, 100.0, 0)),
        _ => {}
    }
}

pub struct Screen {
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub px: Vec<u32>,
    pub painter: Painter,
}

impl Screen {
    pub fn new(w: f32, h: f32, scale: f32) -> Screen {
        let (w, h) = ((w * scale) as i32, (h * scale) as i32);
        Screen { w, h, scale, px: vec![0; (w * h) as usize], painter: Painter::new(TextEngine::new(None)) }
    }

    /// Returns how many pixels were painted.
    pub fn frame(&mut self, app: &mut App, now: f64, all: bool) -> i64 {
        let (px, w) = (&mut self.px, self.w);
        self.painter.frame(app, now, (self.w, self.h), self.scale, all, |a, src| {
            for (y, row) in (a.y0..a.y1).zip(src.chunks_exact(a.w() as usize)) {
                let i = (y * w + a.x0) as usize;
                px[i..i + row.len()].copy_from_slice(row);
            }
        })
    }

    pub fn save(&self, path: &str) {
        let bytes: Vec<u8> = self.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(&bytes).unwrap();
    }
}
