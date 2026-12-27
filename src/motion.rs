//! Every movement in the app is one of these springs. They're critically
//! damped, so nothing bounces, and a change of mind halfway keeps its speed
//! instead of jerking to a new start.

use crate::app::{Hit, Menu, Sort};
use crate::hash::Map;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Hover(Hit),
    Press(Hit),
    Focus(Hit),
    Column(Sort),
    ColumnX,
    ColumnW,
    Menu,
    MenuFade,
    /// How far a newly picked layout has faded in.
    Reflow,
    /// What a dropdown calls itself.
    Label(Menu),
    /// Where the percent sign sits after a figure.
    Unit(u8),
    /// The first readings after launch.
    Arrive,
    Sheet,
    Asking,
    EndReady,
    EndWord,
    Footer,
    Rate,
    Held,
    Scroll,
    Scrollbar,
    More,
    Scrub,
    Tip,
    Row(u32),
    Selected(u32),
    Unfold(u32),
    Icon(u32),
}

impl Key {
    /// Caused by new readings rather than by the user.
    fn ambient(self) -> bool {
        matches!(self, Key::Unit(_) | Key::Row(_) | Key::Icon(_))
    }
}

#[derive(Clone, Copy)]
struct Spring {
    x: f32,
    v: f32,
    to: f32,
    at: f64,
    w: f32,
}

impl Spring {
    fn eval(&self, now: f64) -> (f32, f32) {
        let t = ((now - self.at) / 1000.0).max(0.0) as f32;
        let d = self.x - self.to;
        let k = self.v + self.w * d;
        let e = (-self.w * t).exp();
        (self.to + (d + k * t) * e, (self.v - self.w * k * t) * e)
    }
}

#[derive(Default)]
pub struct Motion {
    /// Milliseconds, set before each frame.
    pub now: f64,
    springs: Map<Key, Spring>,
    /// Something the pointer or keyboard caused is still moving.
    pub lively: bool,
    /// Only new readings are still settling.
    pub ticking: bool,
    /// Nobody is using the window, so readings land without easing.
    pub still: bool,
    /// Animations are turned off in Windows.
    pub off: bool,
}

pub const FAST: f32 = 0.16;
pub const EASY: f32 = 0.26;
pub const SOFT: f32 = 0.42;

impl Motion {
    pub fn begin(&mut self, now: f64) {
        self.now = now;
        self.lively = false;
        self.ticking = false;
        if self.springs.len() > 1500 {
            // These would start over from nothing.
            self.springs.retain(|k, s| now - s.at < 5000.0 || matches!(k, Key::Arrive | Key::Icon(_)));
        }
    }

    pub fn busy(&self) -> bool {
        self.lively || self.ticking
    }

    /// Current value on the way to `to`, taking about `secs`. A key seen for
    /// the first time starts at `first`.
    pub fn from(&mut self, key: Key, first: f32, to: f32, secs: f32) -> f32 {
        let now = self.now;
        let to = if to.is_finite() { to } else { 0.0 };
        if self.off || (self.still && key.ambient()) {
            self.set(key, to);
            return to;
        }
        let w = 6.6 / secs;
        let s = self.springs.entry(key).or_insert(Spring { x: first, v: 0.0, to: first, at: now, w });
        if s.to != to {
            let (x, v) = s.eval(now);
            *s = Spring { x, v, to, at: now, w };
        }
        if s.x == to && s.v == 0.0 {
            return to;
        }
        let (x, v) = s.eval(now);
        // Close enough to stop: half a pixel for what moves by rows, however
        // far it came, and a trace for everything else.
        let eps = if matches!(key, Key::Row(_) | Key::Scroll) { 0.013 } else { 0.003 * (s.x - s.to).abs().max(1.0) };
        if (x - to).abs() < eps && v.abs() < eps * 20.0 {
            s.x = to;
            s.v = 0.0;
            return to;
        }
        if key.ambient() {
            self.ticking = true;
        } else {
            self.lively = true;
        }
        x
    }

    /// What's still on its way, for finding out why something won't rest.
    pub fn restless(&self) -> Vec<(Key, f32, f32)> {
        self.springs.iter().filter(|(_, s)| s.x != s.to || s.v != 0.0).map(|(k, s)| (*k, s.eval(self.now).0, s.to)).collect()
    }

    /// Same as `from`, but new keys start where they belong.
    pub fn to(&mut self, key: Key, to: f32, secs: f32) -> f32 {
        self.from(key, to, to, secs)
    }

    pub fn on(&mut self, key: Key, on: bool, secs: f32) -> f32 {
        self.to(key, on as u8 as f32, secs).clamp(0.0, 1.0)
    }

    /// Where something is right now, if it has been seen before.
    pub fn at(&self, key: Key) -> Option<f32> {
        self.springs.get(&key).map(|s| s.eval(self.now).0)
    }

    pub fn forget(&mut self, key: Key) {
        self.springs.remove(&key);
    }

    /// Jumps to a value, so the next target animates from there.
    pub fn set(&mut self, key: Key, x: f32) {
        self.springs.insert(key, Spring { x, v: 0.0, to: x, at: self.now, w: 1.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_glide_without_overshoot_and_stop() {
        let mut m = Motion::default();
        m.begin(0.0);
        assert_eq!(m.to(Key::Menu, 0.0, EASY), 0.0);
        assert!(!m.busy());
        let (mut last, mut frames) = (0.0, 0);
        loop {
            frames += 1;
            m.begin(frames as f64 * 8.0);
            let x = m.to(Key::Menu, 1.0, EASY);
            assert!(x >= last && x <= 1.0, "{last} then {x}");
            assert!(x - last < 0.2, "jumped from {last} to {x}");
            last = x;
            if !m.busy() {
                break;
            }
        }
        assert_eq!(last, 1.0);
        assert!((20..70).contains(&frames), "{frames} frames");
    }

    #[test]
    fn reversing_midway_keeps_the_speed() {
        let mut m = Motion::default();
        m.begin(0.0);
        m.to(Key::Menu, 0.0, EASY);
        let mut xs = vec![];
        for f in 1..40 {
            m.begin(f as f64 * 8.0);
            xs.push(m.to(Key::Menu, if f < 10 { 1.0 } else { 0.0 }, EASY));
        }
        let steps: Vec<f32> = xs.windows(2).map(|w| w[1] - w[0]).collect();
        for w in steps.windows(2) {
            assert!((w[1] - w[0]).abs() < 0.06, "speed jumped: {w:?}");
        }
    }
}
