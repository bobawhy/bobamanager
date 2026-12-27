//! Prints what the sensors say, without the window: `cargo run --example probe`
#[cfg(windows)]
fn main() {
    use bobamanager::win::sampler::{machine, Sampler};
    use std::sync::Arc;
    let m = machine();
    println!("{} (admin: {})", m.cpu, m.admin);
    let mut s = Sampler::new(Arc::default());
    s.everything();
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let shot = s.everything();
        let v = &shot.vitals;
        println!("cpu {:.1}% {:?}, gpu {:?} {:?}, ram {:.1}%, {} programs", v.cpu, v.cpu_temp, v.gpu, v.gpu_temp, v.ram(), shot.tasks.len());
        let mut top = shot.tasks;
        top.sort_by(|a, b| b.now.cpu.total_cmp(&a.now.cpu));
        for t in top.iter().take(5) {
            println!("  {:<28} x{:<3} {:>5.1}% cpu {:>7} MB  gpu {:?}", t.name, t.count, t.now.cpu, t.now.ram >> 20, t.now.gpu);
        }
    }
    println!("\n{}", s.report());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The sensors are Windows only.");
}
