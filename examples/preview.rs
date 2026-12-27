//! Renders the interface with sample data:
//! `cargo run --example preview -- out.png [state] [width] [height] [scale] [full]`
mod demo;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, d: &str| a.get(i).cloned().unwrap_or(d.into());
    let num = |i: usize, d: &str| arg(i, d).parse::<f32>().unwrap();
    let (w, h, scale) = (num(2, "940"), num(3, "784"), num(4, "1"));
    let state = arg(1, "main");
    let mut app = demo::pose(&state, scale);
    app.maximized = w >= 1900.0;
    // A sixth argument of "full" picks that layout.
    app.full = arg(5, "compact") == "full";
    let mut s = demo::Screen::new(w, h, scale);
    s.frame(&mut app, 0.0, false);
    demo::act(&mut app, &state);
    // Let every animation finish before the picture is taken.
    for t in [0.0, 3000.0, 6000.0, 9000.0] {
        s.frame(&mut app, t, false);
    }
    s.save(&arg(0, "preview.png"));
}
