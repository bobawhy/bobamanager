//! Measures what the interface costs per second: `cargo run --release --example bench`
mod demo;
use bobamanager::app::*;
use demo::*;
use std::time::Instant;

fn list(i: usize) -> Vec<Task> {
    let mut v = tasks(LIST, |id, v| if v > 0.0 { (v + wave(i, 0.0, v * 0.5, id as f32 * 3.1)).max(0.0) } else { 0.0 });
    for k in 0..110u32 {
        let mut t = v[7].clone();
        (t.id, t.count) = (100 + k, 1);
        t.exe = format!("service{k}.exe").into();
        t.name = format!("Background Service {k}").into();
        t.now.cpu = if (i * 7 + k as usize * 13) % 23 == 0 { 0.13 } else { 0.0 };
        t.now.ram = (0.01 + k as f64 * 0.0007 * GB as f64) as u64;
        t.now.gpu = Some(0.0);
        t.ram_pct = t.now.ram as f32 / TOTAL * 100.0;
        v.push(t);
    }
    v
}

fn main() {
    let only: Option<usize> = std::env::args().nth(1).and_then(|a| a.parse().ok());
    let n = if only.is_some() { 40 } else { 200 };
    for (i, (name, w, h, scale)) in [("default window", 940.0, 784.0, 1.0), ("same at 150%", 940.0, 784.0, 1.5), ("maximized 1440p", 2560.0, 1392.0, 1.0), ("maximized 4K at 150%", 2560.0, 1392.0, 1.5)].into_iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let mut a = app(scale);
        let mut s = Screen::new(w, h, scale);
        let mut now = 0.0;
        let mut second = |a: &mut App, s: &mut Screen, i: usize| {
            now += 1000.0;
            a.motion.now = now;
            let t = Instant::now();
            let tasks = list(i);
            a.update(Sample { at: now as u64, span: 1000, vitals: vitals(i), parts: parts(&tasks), tasks, self_cpu: 0.0, self_ram: 5 << 20 }, now as u64);
            let update = t.elapsed().as_secs_f64();
            let (mut frames, mut px, mut at) = (0, 0, now);
            let t = Instant::now();
            loop {
                px += s.frame(a, at, false);
                frames += 1;
                at += 1000.0 / 60.0;
                if !a.motion.busy() {
                    break;
                }
                assert!(frames < 300, "never settles: {:?}", a.motion.restless());
            }
            (update * 1000.0, t.elapsed().as_secs_f64() * 1000.0, frames, px)
        };
        for i in 0..80 {
            second(&mut a, &mut s, i);
        }
        let (mut u, mut d, mut f, mut p) = (0.0, 0.0, 0, 0);
        for i in 80..80 + n {
            let r = second(&mut a, &mut s, i);
            (u, d, f, p) = (u + r.0, d + r.1, f + r.2, p + r.3);
        }
        let k = n as f64;
        println!("{name:<22} {:>6.3} ms per second: {:.3} state, {:.3} drawing, {:.1} frames, {:.0}k pixels", (u + d) / k, u / k, d / k, f as f64 / k, p as f64 / k / 1000.0);
        let mut t = 1e9;
        let t0 = Instant::now();
        for _ in 0..200 {
            s.frame(&mut a, t, true);
            t += 5000.0;
        }
        let full = t0.elapsed().as_secs_f64() * 5.0;
        let t0 = Instant::now();
        for _ in 0..2000 {
            s.frame(&mut a, t, false);
        }
        println!("{:<22} {:>6.3} ms for a full redraw, {:.3} ms for a frame where nothing changed", "", full, t0.elapsed().as_secs_f64() / 2.0);
    }
}
