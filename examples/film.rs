//! Plays a scripted session through the real interface and painter, and writes
//! raw BGRA frames to stdout: `cargo run --release --example film | ffmpeg ...`
mod demo;
use bobamanager::app::*;
use demo::*;
use std::io::Write;

const S: f32 = 1.5;

fn moment(i: usize) -> Vitals {
    let t = i as f32;
    let w = |a: f32, b: f32, seed: f32| {
        let t = t + seed;
        a + b * ((t * 0.21).sin() * 0.5 + (t * 0.53 + 1.3).sin() * 0.3 + (t * 1.7).sin() * 0.2)
    };
    Vitals {
        cpu: w(26.0, 18.0, 4.0),
        threads: (0..12).map(|j| (w(26.0, 34.0, j as f32 * 7.3) + if j == 2 { 40.0 } else { 0.0 }).clamp(0.0, 100.0)).collect(),
        cpu_temp: Temp::Read(w(58.0, 5.0, 2.0)),
        gpu: Some(w(58.0, 30.0, 11.0)),
        gpu_temp: Some(w(64.0, 3.0, 9.0)),
        gpu_hot: 90.0,
        vram_used: ((6.4 + 0.5 * w(0.0, 1.0, 6.0)) * GB) as u64,
        vram_total: 12 << 30,
        ram_used: ((17.9 + 0.5 * w(0.0, 1.0, 3.0)) * GB) as u64,
        ram_total: TOTAL as u64,
    }
}

fn sample(i: usize, gone: Option<u32>) -> Sample {
    let mut tasks = tasks(LIST, |id, v| v * wave(i, 1.0, 0.3, id as f32 * 3.7).max(0.0));
    for t in &mut tasks {
        // Something for the menu to open.
        t.folders = r"C:\Games".into();
    }
    let mut parts = parts(&tasks);
    if let Some(id) = gone {
        let of = parts.iter().find(|p| p.id == id).map(|p| p.of);
        parts.retain(|p| p.id != id);
        tasks.iter_mut().filter(|t| Some(t.id) == of).for_each(|t| t.count -= 1);
    }
    Sample { at: i as u64 * 1000, span: 1000, vitals: moment(i), parts, tasks, self_cpu: 0.09, self_ram: 9 << 20 }
}

/// Seconds, x, y, and which button is clicked there.
const SCRIPT: &[(f32, f32, f32, u8)] = &[
    (0.0, 470.0, 560.0, 0),
    (1.4, 400.0, 230.0, 0),
    (2.4, 590.0, 120.0, 0),
    (3.3, 718.0, 346.0, 1),
    (4.4, 878.0, 346.0, 1),
    (5.6, 136.0, 459.0, 1),
    (6.9, 260.0, 567.0, 1),
    (7.8, 872.0, 756.0, 1),
    (9.0, 754.0, 756.0, 1),
    (10.6, 136.0, 387.0, 1),
    (11.8, 330.0, 459.0, 2),
    (12.6, 380.0, 480.0, 0),
    (13.4, 520.0, 620.0, 1),
    (14.3, 716.0, 22.0, 1),
    (14.9, 690.0, 133.0, 1),
    (16.0, 740.0, 22.0, 1),
    (16.6, 690.0, 201.0, 1),
    (17.7, 730.0, 22.0, 1),
    (18.3, 690.0, 235.0, 1),
    (19.4, 740.0, 22.0, 1),
    (20.0, 690.0, 65.0, 1),
    (21.4, 560.0, 640.0, 0),
];
const LENGTH: usize = 22;

fn main() {
    let mut app = app(S);
    let mut s = Screen::new(940.0, 784.0, S);
    app.active = false;
    for i in 0..HISTORY {
        app.update(sample(i, None), i as u64 * 1000);
    }
    words(&mut app);
    app.active = true;
    let base = HISTORY as f64 * 1000.0;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let (mut n, mut step, mut held, mut ends) = (HISTORY, 1, None::<f32>, None::<(f32, u32)>);
    let mut gone = None;
    for f in 0..LENGTH * 60 {
        let t = f as f32 / 60.0;
        let ms = base + t as f64 * 1000.0;
        app.motion.now = ms;
        if f % 60 == 24 {
            app.update(sample(n, gone), ms as u64);
            n += 1;
        }
        while step < SCRIPT.len() - 1 && SCRIPT[step].0 + 0.05 < t {
            step += 1;
        }
        let (a, b) = (SCRIPT[step - 1], SCRIPT[step]);
        let start = a.0.max(b.0 - if step == 2 { 1.1 } else { 0.45 });
        let k = ((t - start) / (b.0 - start)).clamp(0.0, 1.0);
        let e = k * k * (3.0 - 2.0 * k);
        let (x, y) = (a.1 + (b.1 - a.1) * e, a.2 + (b.2 - a.2) * e);
        app.mouse_move(x, y, ms as u64);
        for c in SCRIPT.iter().filter(|c| c.3 > 0) {
            if (c.0 - t).abs() < 0.008 && held.is_none() {
                if c.3 == 1 {
                    app.mouse_down(x, y, ms as u64);
                    held = Some(t + 0.09);
                } else {
                    app.context(Some((x, y)), ms as u64);
                }
            }
        }
        if held.is_some_and(|h| t >= h) {
            if let Some(Cmd::End(id)) = app.mouse_up(x, y, ms as u64) {
                ends = Some((t + 0.2, id));
            }
            held = None;
        }
        if let Some((_, id)) = ends.take_if(|e| t >= e.0) {
            app.end_finished(id, EndResult::Ended(1), ms as u64);
            gone = Some(id);
        }
        s.frame(&mut app, ms, false);
        app.rehover();
        // The pointer goes on a copy, so it leaves no trail.
        let mut px = s.px.clone();
        arrow(&mut px, s.w, s.h, x * S, y * S);
        let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
        out.write_all(&bytes).unwrap();
    }
}

/// The usual white arrow with a dark outline.
fn arrow(px: &mut [u32], w: i32, h: i32, x: f32, y: f32) {
    const P: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 17.0), (4.0, 13.2), (6.7, 19.3), (9.2, 18.2), (6.6, 12.2), (12.2, 12.2)];
    let inside = |fx: f32, fy: f32| {
        let mut odd = false;
        for i in 0..P.len() {
            let (a, b) = (P[i], P[(i + 1) % P.len()]);
            if (a.1 > fy) != (b.1 > fy) && fx < (b.0 - a.0) * (fy - a.1) / (b.1 - a.1) + a.0 {
                odd = !odd;
            }
        }
        odd
    };
    let near = |fx: f32, fy: f32| {
        (0..P.len()).any(|i| {
            let (a, b) = (P[i], P[(i + 1) % P.len()]);
            let (ex, ey) = (b.0 - a.0, b.1 - a.1);
            let t = (((fx - a.0) * ex + (fy - a.1) * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
            (fx - a.0 - ex * t).hypot(fy - a.1 - ey * t) < 0.75
        })
    };
    for py in (y as i32 - 3).max(0)..(y as i32 + 34).min(h) {
        for qx in (x as i32 - 3).max(0)..(x as i32 + 24).min(w) {
            let (mut white, mut dark) = (0, 0);
            for i in 0..16 {
                let fx = (qx as f32 + (i % 4) as f32 / 4.0 + 0.125 - x) / S;
                let fy = (py as f32 + (i / 4) as f32 / 4.0 + 0.125 - y) / S;
                if near(fx, fy) {
                    dark += 1;
                } else if inside(fx, fy) {
                    white += 1;
                }
            }
            let p = &mut px[(py * w + qx) as usize];
            let mix = |s: u32| ((*p >> s & 255) * (16 - white - dark) + 250 * white + 20 * dark) / 16;
            *p = mix(16) << 16 | mix(8) << 8 | mix(0);
        }
    }
}
