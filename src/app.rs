//! Everything the window shows and how it reacts to input. No Windows calls
//! live here, so all of it can be tested on any machine.

use crate::gfx::{Icon, Rect};
use crate::hash::Map;
use crate::motion::{Key as Anim, Motion, FAST, SOFT};
use crate::theme::THEMES;
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::Arc;

/// Readings kept for the charts, enough to fill the widest monitors.
pub const HISTORY: usize = 520;
/// How long the list keeps its order after the pointer last moved over it.
pub const HOLD_MS: u64 = 3000;
/// Clicks this soon after asking belong to the click that asked.
const GUARD_MS: u64 = 400;
/// Clicks this soon after the list changed meant what was there before.
const LATE_MS: u64 = 250;
/// How long an open question keeps the list from changing its order.
const ASK_MS: u64 = 5000;
const NOTICE_MS: u64 = 5000;
/// A pointer that hasn't moved for this long isn't looking at the past anymore.
const LEFT_MS: f64 = 10_000.0;
/// How long a name that's being typed waits for its next letter.
const TYPE_MS: u64 = 1000;
/// Milliseconds between readings.
pub const RATES: [u32; 4] = [500, 1000, 2000, 5000];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Sort {
    Cpu,
    Ram,
    Gpu,
    Combined,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Cpu, Sort::Ram, Sort::Gpu, Sort::Combined];
    pub fn label(self) -> &'static str {
        match self {
            Sort::Cpu => "CPU",
            Sort::Ram => "RAM",
            Sort::Gpu => "GPU",
            Sort::Combined => "Combined",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Temp {
    Read(f32),
    /// The chip can report it, but the PawnIO driver isn't installed.
    NeedsDriver,
    /// The driver is there, but only admins may open it.
    NeedsAdmin,
    #[default]
    Missing,
}

impl Temp {
    pub fn degrees(self) -> Option<f32> {
        if let Temp::Read(t) = self { Some(t) } else { None }
    }
}

/// What one app used, in the units the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Use {
    /// Percent of the whole CPU, all threads.
    pub cpu: f32,
    pub ram: u64,
    /// `None` when Windows won't say.
    pub gpu: Option<f32>,
    pub all: f32,
}

/// Set in the ids of single processes, so they never get mixed up with programs.
pub const PART: u32 = 1 << 31;

/// One process, as it was in the latest reading.
#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    pub id: u32,
    /// The program it runs.
    pub of: u32,
    pub pid: u32,
    /// When Windows says it started. Process ids get used again.
    pub created: i64,
    pub now: Use,
    pub ram_pct: f32,
    pub hung: bool,
}

/// A row of the list: an app, with every process that runs the same program
/// added together, or one of those processes.
#[derive(Clone, Debug, Default)]
pub struct Task {
    /// Stays the same for as long as bobamanager runs.
    pub id: u32,
    /// For a single process: the program it runs.
    pub of: Option<u32>,
    pub exe: Arc<str>,
    pub name: Arc<str>,
    pub count: u32,
    pub now: Use,
    /// The numbers it showed before these.
    pub was: Use,
    /// Averaged with the readings before, so one blip doesn't upset the order.
    pub calm: Use,
    pub ram_pct: f32,
    /// Windows needs it running, or it's this very app.
    pub locked: bool,
    pub own: bool,
    /// The Windows shell: taskbar, desktop and folder windows.
    pub shell: bool,
    /// The folders its file is in, outermost first.
    pub folders: Arc<str>,
    /// What tells it apart from another task by the same name: its file, or
    /// the folder that's in.
    pub which: Option<Which>,
    /// Its window has stopped answering.
    pub hung: bool,
    /// Readings in a row that a task above it showed less than it did.
    pub itch: u8,
    /// When it first showed up, on the motion clock.
    pub born: f64,
}

/// The readings on top.
#[derive(Clone, Debug, Default)]
pub struct Vitals {
    pub cpu: f32,
    pub threads: Vec<f32>,
    pub cpu_temp: Temp,
    pub gpu: Option<f32>,
    pub gpu_temp: Option<f32>,
    /// Where this card starts to run hot.
    pub gpu_hot: f32,
    /// Memory on the graphics card. No total means Windows won't say.
    pub vram_used: u64,
    pub vram_total: u64,
    pub ram_used: u64,
    pub ram_total: u64,
}

impl Vitals {
    pub fn ram(&self) -> f32 {
        self.ram_used as f32 / self.ram_total.max(1) as f32 * 100.0
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Which {
    File,
    In(Arc<str>),
    /// Its file, and the folder that's in.
    Both(Arc<str>),
    /// A single process, by its number.
    Pid(u32),
}

impl Task {
    /// What to call it where that has to be clear.
    pub fn title(&self) -> String {
        match &self.which {
            Some(Which::File) => format!("{} ({})", self.name, self.exe),
            Some(Which::In(folder)) => format!("{} in {folder}", self.name),
            Some(Which::Both(folder)) => format!("{} ({}) in {folder}", self.name, self.exe),
            Some(Which::Pid(pid)) => format!("{} (PID {pid})", self.name),
            None => self.name.to_string(),
        }
    }

    /// What ending it is called.
    pub fn end_word(&self) -> &'static str {
        match self {
            t if t.of.is_some() => "End process",
            t if t.shell => "Restart",
            _ => "End task",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// When taking it began, on the same clock as everything else, and how
    /// many milliseconds it's about.
    pub at: u64,
    pub span: u64,
    pub vitals: Vitals,
    pub tasks: Vec<Task>,
    pub parts: Vec<Part>,
    pub self_cpu: f32,
    pub self_ram: u64,
}

/// One point on the charts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    pub at: u64,
    pub cpu: f32,
    pub gpu: f32,
    pub ram: f32,
    /// Zero when there was no reading.
    pub cpu_temp: f32,
    pub gpu_temp: f32,
    /// In bytes, which are too many to be exact here.
    pub vram: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub cpu: String,
    pub gpu: String,
    pub admin: bool,
    /// Degrees from which the processor counts as hot.
    pub cpu_hot: f32,
}

pub const LAYOUTS: [&str; 2] = ["Compact", "Full"];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Menu {
    Theme,
    /// Compact or full.
    Layout,
    Rate,
    /// What can be done with the picked task.
    Task,
}

/// One line of that last menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Folder,
    Unfold,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hint {
    /// End task, while nothing can be ended.
    Pick,
    Locked,
    Own,
    GpuPeak,
    CpuPeak,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hit {
    Open(Menu),
    Item(usize),
    MenuBox,
    /// Anywhere outside an open menu.
    Away,
    Sort(Sort),
    /// A task, by its id.
    Row(u32),
    /// Shows or hides the processes of one.
    Unfold(u32),
    List,
    Bar,
    Chart,
    End,
    ConfirmEnd,
    CancelEnd,
    /// Not a button, but there's something to say about it.
    Hint(Hint),
    SetupTemp,
    SheetClose,
    SheetSite,
    SheetAdmin,
    Sheet,
    Minimize,
    Maximize,
    Close,
}

impl Hit {
    /// What to say when the pointer rests on something whose name doesn't
    /// explain it.
    pub(crate) fn tip(self, gpu: bool) -> Option<&'static str> {
        Some(match self {
            Hit::Sort(Sort::Combined) if gpu => "Average of CPU, GPU and share of RAM",
            Hit::Sort(Sort::Combined) => "Average of CPU and share of RAM",
            Hit::Hint(Hint::Pick) => "Pick a task first",
            Hit::Hint(Hint::Locked) => "Windows needs this one running",
            Hit::Hint(Hint::Own) => "That's this window",
            Hit::Hint(Hint::GpuPeak | Hint::CpuPeak) => "Highest since bobamanager opened",
            _ => return None,
        })
    }

    /// Windows reports the pointer separately for these.
    pub fn in_title_bar(self) -> bool {
        matches!(self, Hit::Minimize | Hit::Maximize | Hit::Close)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    End(u32),
    /// Shows where a program's file is.
    Folder(u32),
    OpenSite,
    RestartAdmin,
    Rate,
    Sort,
    Theme,
    Layout,
    Minimize,
    ToggleMaximize,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Tab(bool),
    Enter,
    Escape,
    Delete,
}

/// A line of text in the footer, with what it's about, where it starts, and
/// how much it wants to be noticed, 0 to 2.
#[derive(Clone, Default)]
pub struct Note {
    pub kind: u64,
    pub x: f32,
    pub loud: usize,
    pub text: String,
}

/// What's left of a task that closed: its row, and the place it had.
pub struct Ghost {
    pub task: Task,
    pub slot: f32,
    at: f64,
    /// It didn't close, it was only put away.
    folded: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum EndResult {
    Ended(u32),
    /// Windows refused for all of them, or for the rest.
    Denied { ended: u32 },
    /// The same, because they belong to someone else who's signed in.
    Others { ended: u32 },
    /// Told to end, but Windows hasn't got rid of it yet.
    Slow,
    Gone,
    /// The Windows shell, which comes right back.
    Restarted,
}

pub struct App {
    pub machine: Machine,
    /// Nothing to show until the first readings arrive.
    pub vitals: Option<Vitals>,
    /// The readings before those, which the drawing eases away from.
    pub before: Vitals,
    pub history: Vec<Moment>,
    pub peak: (f32, f32),
    /// Tasks in display order. The processes of an open one follow it.
    pub rows: Vec<Task>,
    /// Every process, and the programs that are opened up to show theirs.
    pub parts: Vec<Part>,
    pub open: Vec<u32>,
    /// The programs that needed the list to scroll when they opened, with the
    /// place it was at before and after.
    made_room: Vec<(u32, usize, usize)>,
    /// What single processes are for, as far as that's known.
    pub words: Map<u32, Arc<str>>,
    /// What the app itself uses, once that's known, and when the first reading
    /// was taken.
    pub self_use: Option<(f32, u64)>,
    opened: Option<u64>,
    pub names: Map<u32, Arc<str>>,
    pub icons: Map<u32, Option<Rc<Icon>>>,
    /// The app's own picture, at the size the title bar needs.
    pub sort: Sort,
    /// Position in `RATES`.
    pub rate: usize,
    pub theme: usize,
    pub scroll: usize,
    pub visible: usize,
    pub selected: Option<u32>,
    /// The task that End is asking about, and since when.
    pub asking: Option<(u32, u64)>,
    /// The last one asked about, so the question can fade out in peace.
    pub asked: Option<Task>,
    /// The task that's being ended, and since when.
    pub ending: Option<(u32, u64)>,
    /// Tasks that just closed, while they fade out.
    pub gone: Vec<Ghost>,
    pub sheet: bool,
    pub notice: Option<(String, u64)>,
    /// Windows hasn't delivered readings for a while.
    pub stuck: bool,
    pub hover: Option<Hit>,
    pub press: Option<Hit>,
    pub focus: Option<Hit>,
    pub pointer: (f32, f32),
    /// When the pointer last moved, on the motion clock, how fast it went in
    /// pixels per millisecond, and when it was last on its way elsewhere.
    moved: f64,
    speed: f32,
    passing: f64,
    /// The charts show the moment under the pointer.
    scrubbing: bool,
    /// Where the last click was.
    tapped: (f32, f32),
    /// What the pointer rests on, and since when.
    resting: (Option<Hit>, f64),
    /// The hint being drawn: its words and what they're about.
    tip: Option<(&'static str, Rect)>,
    pub menu: Option<Menu>,
    /// The menu being drawn, which outlives `menu` while it closes.
    pub menu_shown: Menu,
    /// Highlighted line in the open menu. Past the end when there's none.
    pub menu_at: usize,
    /// Where the task menu was asked for, its lines, and whether each works.
    pub menu_spot: (f32, f32),
    pub acts: Vec<(Act, &'static str, bool)>,
    pub maximized: bool,
    /// The full layout is picked.
    pub full: bool,
    pub active: bool,
    /// The theme that last filled the window, and the one it's spreading over
    /// since when.
    theme_drawn: Option<usize>,
    theme_from: Option<(usize, f64)>,
    pub motion: Motion,
    /// When the latest readings arrived, on the motion clock, and whether
    /// they've finished easing in.
    pub tick_at: f64,
    landed: bool,
    /// What the footer says, and what it said before that.
    pub says: Note,
    pub said: Note,
    /// The same for the button that ends what's picked.
    pub ends: [&'static str; 2],
    pub hits: Vec<(Rect, Hit)>,
    /// The scrollbar's track, and where in the thumb it was grabbed.
    pub track: Rect,
    pub grab: Option<f32>,
    pub ctrl: bool,
    hold_until: u64,
    /// When the list last got new readings.
    updated: u64,
    /// The tasks on screen before the list last changed, how far down it was
    /// scrolled after that, and when it happened.
    former: (Vec<u32>, usize, u64),
    /// Tasks that were ended, and when.
    ended: Vec<(u32, u64)>,
    pub held: bool,
    typed: Typed,
}

/// A name that's being typed.
#[derive(Default)]
struct Typed {
    text: String,
    /// When the last letter came.
    at: u64,
    /// What was selected before.
    from: Option<u32>,
    /// It led somewhere.
    found: bool,
}

impl App {
    pub fn new(machine: Machine) -> Self {
        App {
            machine,
            vitals: None,
            before: Vitals::default(),
            history: Vec::new(),
            peak: (0.0, 0.0),
            rows: Vec::new(),
            parts: Vec::new(),
            open: Vec::new(),
            made_room: Vec::new(),
            words: Map::default(),
            self_use: None,
            opened: None,
            names: Map::default(),
            icons: Map::default(),
            sort: Sort::Combined,
            rate: 1,
            theme: 0,
            scroll: 0,
            visible: 8,
            selected: None,
            asking: None,
            asked: None,
            ending: None,
            gone: Vec::new(),
            sheet: false,
            notice: None,
            stuck: false,
            hover: None,
            press: None,
            focus: None,
            pointer: (0.0, 0.0),
            moved: f64::MIN,
            speed: 0.0,
            passing: 0.0,
            scrubbing: false,
            tapped: (0.0, 0.0),
            resting: (None, 0.0),
            tip: None,
            menu: None,
            menu_shown: Menu::Theme,
            menu_at: 0,
            menu_spot: (0.0, 0.0),
            acts: Vec::new(),
            maximized: false,
            full: false,
            active: true,
            theme_drawn: None,
            theme_from: None,
            motion: Motion::default(),
            tick_at: 0.0,
            landed: true,
            says: Note::default(),
            said: Note::default(),
            ends: ["End task"; 2],
            hits: Vec::new(),
            track: Rect::default(),
            grab: None,
            ctrl: false,
            hold_until: 0,
            updated: 0,
            former: (Vec::new(), 0, 0),
            ended: Vec::new(),
            held: false,
            typed: Typed::default(),
        }
    }

    pub fn has_gpu(&self) -> bool {
        self.vitals.as_ref().is_none_or(|v| v.gpu.is_some())
    }

    /// The column that orders the list. Without a graphics card there is no
    /// GPU column to go by.
    pub fn sorted_by(&self) -> Sort {
        if self.sort == Sort::Gpu && !self.has_gpu() { Sort::Combined } else { self.sort }
    }

    fn value(&self, t: &Task, u: &Use) -> f32 {
        match self.sorted_by() {
            Sort::Cpu => u.cpu,
            Sort::Ram => t.ram_pct,
            Sort::Gpu => u.gpu.unwrap_or(0.0),
            Sort::Combined => u.all,
        }
    }

    /// The same, as far as the list shows it. Two tasks that look equal have no
    /// reason to trade places.
    fn shown(&self, t: &Task) -> i64 {
        if self.sorted_by() == Sort::Ram {
            let mb = (t.now.ram as f64 / 1048576.0).round() as i64;
            if mb < 1000 { mb } else { (mb as f64 / 102.4).round() as i64 * 1000 }
        } else {
            (self.value(t, &t.now) * 10.0).round() as i64
        }
    }

    /// Someone is likely looking, so changes should ease in. A pointer that was
    /// left lying on a window in the background doesn't count.
    pub fn watched(&self) -> bool {
        self.active || (self.hover.is_some() && self.motion.now - self.moved < 3000.0)
    }

    /// Adds a point to the charts, taken at a certain time. This is all that
    /// happens while the window can't be seen.
    pub fn record(&mut self, v: Vitals, at: u64) {
        let m = Moment {
            at,
            cpu: v.cpu,
            gpu: v.gpu.unwrap_or(0.0),
            ram: v.ram(),
            cpu_temp: v.cpu_temp.degrees().unwrap_or(0.0),
            gpu_temp: v.gpu_temp.unwrap_or(0.0),
            vram: v.vram_used as f32,
        };
        self.peak = (self.peak.0.max(m.cpu_temp), self.peak.1.max(m.gpu_temp));
        // The PC slept or its monitor was off. Charts across that would lie.
        if self.history.last().is_some_and(|l| at > l.at + 4 * RATES[self.rate] as u64 + 10_000) {
            self.history.clear();
        }
        if self.history.len() == HISTORY {
            self.history.remove(0);
        }
        self.history.push(m);
        self.before = self.vitals.take().unwrap_or_else(|| v.clone());
        self.vitals = Some(v);
        self.stuck = false;
        self.tick_at = self.motion.now;
        self.landed = !self.watched() || self.history.len() < 2;
    }

    /// The theme to draw. While it still spreads across the window, also the one
    /// it replaces and how far it has come, 0 to 1.
    pub fn spread(&mut self) -> (usize, Option<(usize, f32)>) {
        let now = self.motion.now;
        let shown = *self.theme_drawn.get_or_insert(self.theme);
        if self.motion.off {
            (self.theme_drawn, self.theme_from) = (Some(self.theme), None);
            return (self.theme, None);
        }
        // Off to a quick start, and still moving when it leaves the window. It
        // has nowhere to come to rest.
        let far = |at: f64| ((now - at) as f32 / 320.0).powf(0.75);
        self.theme_from = self.theme_from.filter(|f| far(f.1) < 1.0);
        // One that's picked in the meantime has to wait for its turn.
        if self.theme_from.is_none() && shown != self.theme {
            (self.theme_drawn, self.theme_from) = (Some(self.theme), Some((shown, now)));
        }
        self.motion.lively |= self.theme_from.is_some();
        (self.theme_drawn.unwrap_or(self.theme), self.theme_from.map(|(from, at)| (from, far(at))))
    }

    /// The hint to show, where it belongs, and how visible it is.
    pub fn hint(&mut self) -> Option<(&'static str, Rect, f32)> {
        const WAIT: f64 = 500.0;
        let h = self.hover.filter(|_| self.menu.is_none() && !self.sheet);
        if self.resting.0 != h {
            self.resting = (h, self.motion.now);
        }
        let words = h.and_then(|h| h.tip(self.has_gpu()));
        let waited = self.motion.now - self.resting.1 >= WAIT;
        self.motion.ticking |= words.is_some() && !waited && self.resting.1 < f64::MAX;
        let show = words.filter(|_| waited).zip(self.hits.iter().rev().find(|x| Some(x.1) == h).map(|x| x.0));
        self.tip = show.or(self.tip);
        let k = self.motion.on(Anim::Tip, show.is_some(), if show.is_some() { FAST } else { 0.1 });
        self.tip.filter(|_| k > 0.0).map(|(s, r)| (s, r, k))
    }

    /// How far the very first readings have faded in, 0 to 1.
    pub fn arrived(&mut self) -> f32 {
        self.motion.from(Anim::Arrive, 0.0, 1.0, SOFT)
    }

    /// How far the latest readings have eased in, 0 to 1. A fixed length, so
    /// no frames go to the last hair's breadth.
    pub fn eased(&mut self) -> f32 {
        let t = ((self.motion.now - self.tick_at) / 320.0) as f32;
        if t >= 1.0 || self.landed || self.motion.off || self.motion.still {
            self.landed = true;
            return 1.0;
        }
        self.motion.ticking = true;
        1.0 - (1.0 - t.max(0.0)).powi(3)
    }

    pub fn update(&mut self, mut s: Sample, now: u64) {
        self.record(s.vitals, s.at);
        // A reading that began before a task was ended still has it.
        let mut ended = std::mem::take(&mut self.ended);
        ended.retain(|e| now < e.1 + 10_000);
        let late = |id: u32| ended.iter().any(|e| e.0 == id && s.at < e.1);
        s.tasks.retain(|t| !late(t.id));
        // One less in its program, then.
        for p in s.parts.iter().filter(|p| late(p.id)) {
            s.tasks.iter_mut().filter(|t| t.id == p.of).for_each(|t| t.count = t.count.saturating_sub(1).max(1));
        }
        s.parts.retain(|p| !late(p.id) && !late(p.of));
        let back = s.tasks.iter().find(|t| ended.iter().any(|e| e.0 == t.id)).map(|t| t.id);
        ended.retain(|e| Some(e.0) != back);
        self.ended = ended;
        self.parts = s.parts;
        self.open.retain(|id| s.tasks.iter().any(|t| t.id == *id && t.count > 1));
        self.made_room.retain(|m| self.open.contains(&m.0));
        let inside: Vec<Task> = s.tasks.iter().filter(|t| self.open.contains(&t.id)).flat_map(|t| self.inside(t)).collect();
        s.tasks.extend(inside);
        let before = self.on_screen();
        let gpu = self.has_gpu();
        // The order goes by an average, so rows don't jump on every blip. The
        // longer ago the last reading was, the less it still says.
        let since = now.saturating_sub(self.updated) as f32;
        let fresh = 1.0 - (-since / 1100.0).exp();
        self.updated = now;
        let settle = |old: f32, new: f32| old + (new - old) * fresh;
        let old: Map<u32, usize> = self.rows.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        for t in &mut s.tasks {
            t.calm = t.now;
            if let Some(o) = old.get(&t.id).map(|&i| &self.rows[i]) {
                t.calm.cpu = settle(o.calm.cpu, t.now.cpu);
                t.calm.gpu = t.now.gpu.map(|g| settle(o.calm.gpu.unwrap_or(g), g));
                t.was = o.now;
                t.itch = o.itch;
                t.born = o.born;
                t.which = o.which.clone();
            }
            for u in [&mut t.now, &mut t.calm] {
                u.all = combined(u.cpu, t.ram_pct, gpu.then_some(u.gpu.unwrap_or(0.0)));
            }
            if !old.contains_key(&t.id) {
                t.was = t.now;
                t.born = self.motion.now;
            }
            if let Some(n) = self.names.get(&t.id) {
                t.name = n.clone();
            }
        }
        for i in 0..self.rows.len() {
            if !s.tasks.iter().any(|t| t.id == self.rows[i].id) {
                self.leave(i, false);
            }
        }
        // The app's own share is tiny, so it's averaged over a few seconds. What
        // it took to open and to look up names and icons doesn't count.
        let opened = *self.opened.get_or_insert(s.at);
        if let Some((cpu, ram)) = &mut self.self_use {
            *cpu += (s.self_cpu - *cpu) * (1.0 - (-(s.span as f32) / 4000.0).exp());
            *ram = s.self_ram;
        } else if s.at >= opened + 1000 + s.span {
            self.self_use = Some((s.self_cpu, s.self_ram));
        }
        self.rows = s.tasks;
        if old.is_empty() {
            self.resort();
        } else {
            // Start from the order on screen. Newcomers begin at the bottom.
            let place = |t: &Task| old.get(&t.id).copied().unwrap_or(usize::MAX);
            sort(&mut self.rows, &|a, b| place(a).cmp(&place(b)));
            let busy = self.menu == Some(Menu::Task) || self.asking.is_some_and(|a| now < a.1 + ASK_MS);
            self.held = self.ctrl || busy || now < self.hold_until;
            self.each_level(if self.held { |_, _| () } else { Self::reorder });
            self.glide(|id| old.get(&id).copied());
        }
        self.tell_apart();
        if let Some(name) = self.task(back).map(|t| t.title()) {
            self.say(format!("{name} is running again."), now);
        }
        let here = |id: u32| self.rows.iter().any(|t| t.id == id);
        self.selected = self.selected.filter(|&id| here(id));
        self.asking = self.asking.filter(|a| here(a.0));
        if self.menu == Some(Menu::Task) && self.selected.is_none() {
            self.menu = None;
        }
        if self.notice.as_ref().is_some_and(|n| now >= n.1) {
            self.notice = None;
        }
        self.clamp_scroll();
        self.changed(before, now);
    }

    fn on_screen(&self) -> Vec<u32> {
        self.rows.iter().skip(self.scroll).take(self.visible + 1).map(|t| t.id).collect()
    }

    /// Remembers what the list looked like before, if it's different now.
    fn changed(&mut self, before: Vec<u32>, now: u64) {
        if self.on_screen() != before {
            self.former = (before, self.scroll, now);
        }
    }

    fn place_of(&self, id: u32) -> Option<usize> {
        self.rows.iter().position(|t| t.id == id)
    }

    /// Finds tasks that go by the same name, and for each what sets it apart:
    /// its file, or else a folder. That stays with it, even once it's alone, so
    /// it can be recognized.
    fn tell_apart(&mut self) {
        let key = |t: &Task| crate::hash::text(&t.name) as u32;
        let mut times: Map<u32, usize> = Map::default();
        for t in self.rows.iter().filter(|t| t.of.is_none()) {
            *times.entry(key(t)).or_default() += 1;
        }
        for i in 0..self.rows.len() {
            let t = &self.rows[i];
            // Processes have their number.
            if t.of.is_some() || times[&key(t)] == 1 {
                continue;
            }
            let twins: Vec<&Task> = self.rows.iter().filter(|o| o.name == t.name && o.id != t.id && o.of.is_none()).collect();
            let others: Vec<&str> = twins.iter().filter(|o| o.exe == t.exe).map(|o| &*o.folders).collect();
            let which = match &t.which {
                _ if twins.is_empty() => continue,
                _ if others.is_empty() => Some(Which::File),
                Some(Which::In(f) | Which::Both(f)) if !others.iter().any(|o| within(o, f)) => continue,
                _ => own_folder(&t.folders, &others).map(|f| Which::In(f.into())),
            };
            self.rows[i].which = which;
        }
        // Two files side by side, and the same pair somewhere else.
        for i in 0..self.rows.len() {
            let t = &self.rows[i];
            let Some(Which::In(f)) = &t.which else { continue };
            if self.rows.iter().any(|o| o.id != t.id && o.name == t.name && matches!(&o.which, Some(Which::In(g) | Which::Both(g)) if g == f)) {
                self.rows[i].which = Some(Which::Both(f.clone()));
            }
        }
    }

    /// Has rows that just moved into view come from where they were, instead
    /// of already being there. `old` gives their former places. The ones from
    /// far below start just beyond the edge, one below the other.
    fn glide(&mut self, old: impl Fn(u32) -> Option<usize>) {
        let (top, mut end) = (self.scroll.saturating_sub(1), self.scroll + self.visible + 1);
        for i in top..(end + 1).min(self.rows.len()) {
            let key = Anim::Row(self.rows[i].id);
            if let (None, Some(o)) = (self.motion.at(key), old(self.rows[i].id).filter(|o| *o != i)) {
                self.motion.set(key, (o.min(end) as f32).max(top as f32 - 1.0));
                end += (o >= end) as usize;
            }
        }
    }

    /// The rows for the processes of a program.
    fn inside(&self, t: &Task) -> Vec<Task> {
        let row = |p: &Part| Task {
            id: p.id,
            of: Some(t.id),
            count: 1,
            now: p.now,
            ram_pct: p.ram_pct,
            hung: p.hung,
            which: Some(Which::Pid(p.pid)),
            name: self.names.get(&t.id).unwrap_or(&t.name).clone(),
            itch: 0,
            // Ending one of these is never a restart of the shell.
            shell: false,
            ..t.clone()
        };
        self.parts.iter().filter(|p| p.of == t.id).map(row).collect()
    }

    /// Does something with all programs, and then with the processes of each
    /// one that's open, which stay right below it.
    fn each_level(&mut self, f: fn(&Self, &mut Vec<Task>)) {
        let (mut top, parts): (Vec<Task>, Vec<Task>) = std::mem::take(&mut self.rows).into_iter().partition(|t| t.of.is_none());
        f(self, &mut top);
        if parts.is_empty() {
            self.rows = top;
            return;
        }
        let mut rows = Vec::with_capacity(top.len() + parts.len());
        for t in top {
            let mut its: Vec<Task> = parts.iter().filter(|p| p.of == Some(t.id)).cloned().collect();
            f(self, &mut its);
            rows.push(t);
            rows.append(&mut its);
        }
        self.rows = rows;
    }

    /// Opens up a program to show its processes, or puts them away again.
    pub fn unfold(&mut self, id: u32) {
        let Some(i) = self.place_of(id).filter(|&i| self.rows[i].of.is_none()) else { return };
        let old: Map<u32, usize> = self.rows.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        self.former.0.clear();
        if let Some(o) = self.open.iter().position(|o| *o == id) {
            self.open.remove(o);
            let made_room = self.made_room.iter().position(|m| m.0 == id).and_then(|m| self.made_room.drain(m..).next());
            let n = self.rows[i + 1..].iter().take_while(|t| t.of == Some(id)).count();
            for j in i + 1..=i + n {
                self.leave(j, true);
            }
            // Whichever of them was picked, now it's the program.
            if self.rows.drain(i + 1..=i + n).any(|t| Some(t.id) == self.selected) {
                self.selected = Some(id);
                self.asking = None;
            }
            // The list goes back to where it was, unless it has moved since.
            if let Some((_, from, _)) = made_room.filter(|m| m.2 == self.scroll) {
                self.scroll = from;
                self.show(i);
            }
        } else if self.rows[i].count > 1 {
            self.open.push(id);
            let mut its = self.inside(&self.rows[i]);
            let gpu = self.has_gpu();
            for t in &mut its {
                t.now.all = combined(t.now.cpu, t.ram_pct, gpu.then_some(t.now.gpu.unwrap_or(0.0)));
                (t.was, t.calm, t.born) = (t.now, t.now, self.motion.now);
            }
            self.by_weight(&mut its);
            // As many of them in view as there's room for.
            let last = i + its.len();
            if last >= self.scroll + self.visible {
                let from = self.scroll;
                self.scroll = (last + 1 - self.visible).min(i);
                self.made_room.push((id, from, self.scroll));
            }
            // They all come out from under it.
            for t in its.iter().take(self.visible + 1) {
                self.motion.set(Anim::Row(t.id), i as f32 + 1.0);
            }
            self.rows.splice(i + 1..i + 1, its);
        }
        self.clamp_scroll();
        self.glide(|id| old.get(&id).copied());
    }

    /// Lets a row that's about to go fade out where it is.
    fn leave(&mut self, i: usize, folded: bool) {
        let slot = self.motion.at(Anim::Row(self.rows[i].id)).unwrap_or(i as f32);
        let seen = self.scroll as f32 - 1.0..(self.scroll + self.visible + 1) as f32;
        if self.watched() && !self.motion.off && seen.contains(&slot) {
            self.gone.push(Ghost { task: self.rows[i].clone(), slot, at: self.motion.now, folded });
        }
        self.motion.forget(Anim::Row(self.rows[i].id));
    }

    /// The closed tasks that are still fading, each with its strength.
    pub fn ghosts(&mut self) -> Vec<(Task, f32, f32)> {
        const FADE: f64 = 130.0;
        let now = self.motion.now;
        self.gone.retain(|g| now - g.at < FADE);
        self.motion.lively |= !self.gone.is_empty();
        self.gone.iter().map(|g| (g.task.clone(), g.slot, 1.0 - ((now - g.at) / FADE) as f32)).collect()
    }

    /// Whether a task that just closed is still fading, so the others should
    /// wait before they fill the gap.
    pub fn mourning(&self) -> bool {
        self.gone.iter().any(|g| !g.folded)
    }

    /// Plain sort, for when the user picks a column.
    fn resort(&mut self) {
        self.each_level(Self::by_weight);
    }

    fn by_weight(&self, rows: &mut Vec<Task>) {
        sort(rows, &|a, b| {
            b.hung
                .cmp(&a.hung)
                .then(self.value(b, &b.now).total_cmp(&self.value(a, &a.now)))
                .then(b.now.ram.cmp(&a.now.ram))
                .then(a.id.cmp(&b.id))
        });
        rows.iter_mut().for_each(|t| t.itch = 0);
    }

    /// Moves tasks to where they belong, but gives close ones a moment: a task
    /// passes the ones above right away when it's clearly heavier, and otherwise
    /// if it's still ahead at the next reading.
    fn reorder(&self, rows: &mut Vec<Task>) {
        // The least that any task further up shows, for frozen ones and others.
        let mut least = [i64::MAX; 2];
        for t in rows.iter_mut() {
            let (v, least) = (self.shown(t), &mut least[t.hung as usize]);
            t.itch = if v > *least { t.itch.saturating_add(1) } else { 0 };
            *least = v.min(*least);
        }
        for i in 1..rows.len() {
            for j in (1..=i).rev() {
                let (a, b) = (&rows[j - 1], &rows[j]);
                let (above, v) = (self.value(a, &a.calm), self.value(b, &b.calm));
                let clearly = v > above + (above * 0.08).max(0.2);
                let up = if a.hung != b.hung { b.hung } else { self.shown(b) > self.shown(a) && (clearly || b.itch >= 2) };
                if !up {
                    break;
                }
                rows.swap(j - 1, j);
            }
        }
    }

    /// Picks the column to sort by. Tasks glide to their new places from where
    /// they are on screen, or from just beyond its edge.
    pub fn set_sort(&mut self, s: Sort) {
        let top = self.motion.at(Anim::Scroll).unwrap_or(self.scroll as f32);
        let below = self.visible as f32 + 1.0;
        for (i, t) in self.rows.iter().enumerate() {
            let at = self.motion.at(Anim::Row(t.id)).unwrap_or(i as f32) - top;
            self.motion.set(Anim::Row(t.id), at.clamp(-1.0, below));
        }
        self.gone.clear();
        self.former.0.clear();
        self.sort = s;
        self.scroll = 0;
        self.made_room.clear();
        self.hold_until = 0;
        self.held = false;
        self.asking = None;
        self.resort();
        self.motion.set(Anim::Scroll, 0.0);
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(self.visible));
    }

    pub fn task(&self, id: Option<u32>) -> Option<&Task> {
        let id = id?;
        self.rows.iter().find(|t| t.id == id)
    }

    /// Takes a better name and an icon for an app.
    pub fn set_name(&mut self, id: u32, name: Arc<str>, icon: Option<Icon>, now: u64) {
        for t in self.rows.iter_mut().filter(|t| (t.id == id || t.of == Some(id)) && t.name != name) {
            t.name = name.clone();
            t.which = t.which.take().filter(|w| matches!(w, Which::Pid(_)));
        }
        self.names.insert(id, name);
        let known = self.icons.entry(id).or_default();
        *known = icon.map(Rc::new).or(known.take());
        self.tell_apart();
        // It may be the one that's being typed.
        if self.seeking(now) && !self.typed.found {
            self.seek(now);
        }
    }

    /// Someone is typing a name.
    pub fn seeking(&self, now: u64) -> bool {
        !self.typed.text.is_empty() && now <= self.typed.at + TYPE_MS
    }

    pub fn end_finished(&mut self, id: u32, r: EndResult, now: u64) {
        self.ending = self.ending.filter(|e| e.0 != id);
        self.asking = self.asking.filter(|a| a.0 != id);
        let name = self.task(Some(id)).map(|t| t.title());
        let Some(name) = name.or_else(|| self.names.get(&id).map(|n| n.to_string())) else { return };
        let text = match r {
            EndResult::Ended(1) => format!("Ended {name}."),
            EndResult::Ended(n) => format!("Ended {name} and its {n} processes."),
            EndResult::Gone => format!("{name} had already closed."),
            EndResult::Restarted => format!("Restarted {name}."),
            EndResult::Slow => format!("Windows is still closing {name}."),
            EndResult::Denied { ended: 0 } if self.machine.admin => format!("Windows protects {name}. It's still running."),
            EndResult::Denied { ended } if self.machine.admin => format!("Ended {ended} of {name}'s processes. Windows protects the rest."),
            EndResult::Denied { ended: 0 } => format!("To end {name}, open bobamanager as admin."),
            EndResult::Denied { ended } => format!("Ended {ended} of {name}'s processes. The rest need admin rights."),
            EndResult::Others { ended: 0 } => format!("{name} belongs to someone else who's signed in."),
            EndResult::Others { ended } => format!("Ended {ended} of {name}'s processes. The rest belong to someone else."),
        };
        if matches!(r, EndResult::Ended(_) | EndResult::Gone) {
            self.ended.push((id, now));
            let before = self.on_screen();
            let old: Map<u32, usize> = self.rows.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
            // Its processes go with it. The other way around, there's one less.
            let goes = |t: &Task| t.id == id || t.of == Some(id);
            for i in 0..self.rows.len() {
                if goes(&self.rows[i]) {
                    self.leave(i, false);
                }
            }
            let of = self.rows.iter().find(|t| t.id == id).and_then(|t| t.of);
            self.rows.retain(|t| !goes(t));
            self.parts.retain(|p| p.id != id && p.of != id);
            if let Some(t) = self.rows.iter_mut().find(|t| Some(t.id) == of) {
                t.count = t.count.saturating_sub(1).max(1);
                if let (1, id) = (t.count, t.id) {
                    self.unfold(id);
                }
            }
            self.glide(|id| old.get(&id).copied());
            self.selected = self.selected.filter(|&s| self.rows.iter().any(|t| t.id == s));
            self.clamp_scroll();
            self.changed(before, now);
        }
        self.say(text, now);
    }

    pub fn say(&mut self, text: String, now: u64) {
        self.notice = Some((text, now + NOTICE_MS));
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|h| h.1)
    }

    /// Returns true when something on screen changed.
    pub fn mouse_move(&mut self, x: f32, y: f32, now: u64) -> bool {
        let since = (self.motion.now - self.moved).clamp(1.0, 1000.0) as f32;
        let speed = (x - self.pointer.0).hypot(y - self.pointer.1) / since;
        self.speed += (speed - self.speed) * (1.0 - (-since / 25.0).exp());
        self.moved = self.motion.now;
        self.pointer = (x, y);
        if let Some(grab) = self.grab {
            self.drag(y - grab);
            self.hold_until = now + HOLD_MS;
            return true;
        }
        let mut h = self.hit(x, y);
        if h == Some(Hit::Chart) && self.hover != h && (x - self.tapped.0).hypot(y - self.tapped.1) < 4.0 {
            // Still resting where it clicked something that was here before.
            h = None;
        }
        if let Some(Hit::Item(i)) = h {
            self.menu_at = i;
        }
        let listed = |h: Option<Hit>| matches!(h, Some(Hit::Row(_) | Hit::Unfold(_) | Hit::List | Hit::Bar));
        if listed(h) {
            self.hold_until = now + HOLD_MS;
        } else if listed(self.hover) {
            self.hold_until = 0;
        }
        if h != self.hover || self.speed > 0.3 {
            self.passing = self.motion.now;
        }
        let changed = h != self.hover || h == Some(Hit::Chart);
        self.hover = h;
        changed
    }

    /// The window moved under a pointer that didn't. Returns true when that
    /// changed anything.
    pub fn moved_below(&mut self, x: f32, y: f32) -> bool {
        if self.grab.is_some() {
            return false;
        }
        self.pointer = (x, y);
        let h = self.hit(x, y).filter(|h| *h != Hit::Chart || self.hover == Some(*h));
        std::mem::replace(&mut self.hover, h) != h
    }

    /// Whether the charts should show the moment under the pointer. Just
    /// passing over them doesn't count, but from then on any speed does. A
    /// pointer that was left there has stopped asking.
    pub fn scrubs(&mut self, over: bool) -> bool {
        let waited = self.motion.now - self.passing >= 100.0;
        let over = over && self.motion.now - self.moved < LEFT_MS;
        self.scrubbing = over && (self.scrubbing || waited || self.motion.off);
        self.motion.ticking |= over && !self.scrubbing;
        self.scrubbing
    }

    pub fn mouse_leave(&mut self) -> bool {
        self.hold_until = 0;
        self.hover.take().is_some()
    }

    /// Something other than the window's contents was clicked.
    pub fn let_go(&mut self) {
        self.menu = None;
        self.asking = None;
    }

    /// Checks again what's under a pointer that hasn't moved. Returns true
    /// when that changed.
    pub fn rehover(&mut self) -> bool {
        if self.hover.is_none() || self.press.is_some() || self.grab.is_some() {
            return false;
        }
        let h = self.hit(self.pointer.0, self.pointer.1);
        if self.hover.is_some_and(Hit::in_title_bar) || h == self.hover {
            return false;
        }
        // Only a pointer that moves asks a chart about the past.
        self.hover = h.filter(|h| *h != Hit::Chart);
        true
    }

    /// Length and position of the scrollbar's thumb on its track.
    pub fn thumb(&self, at: f32) -> (f32, f32) {
        let (n, all) = (self.visible as f32, self.rows.len().max(1) as f32);
        let len = (self.track.h * n / all).max(28.0).min(self.track.h);
        let k = (at / (all - n).max(1.0)).clamp(0.0, 1.0);
        (len, self.track.y + (self.track.h - len) * k)
    }

    fn drag(&mut self, top: f32) {
        let (len, _) = self.thumb(0.0);
        let k = ((top - self.track.y) / (self.track.h - len).max(1.0)).clamp(0.0, 1.0);
        self.scroll = (k * self.rows.len().saturating_sub(self.visible) as f32).round() as usize;
    }

    /// True while a click may still belong to the one that opened the question.
    fn guarded(&self, now: u64) -> bool {
        self.asking.is_some_and(|a| now < a.1 + GUARD_MS)
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, now: u64) {
        self.focus = None;
        self.typed.text.clear();
        self.pointer = (x, y);
        self.tapped = (x, y);
        let h = self.hit(x, y);
        // Whoever clicks doesn't need the hint anymore.
        self.resting = (h, f64::MAX);
        self.press = h;
        if h == Some(Hit::Away) {
            self.menu = None;
            self.press = None;
            return;
        }
        if self.guarded(now) {
            self.press = None;
            return;
        }
        self.hover = h;
        if !matches!(h, Some(Hit::ConfirmEnd | Hit::CancelEnd)) {
            self.asking = None;
        }
        match h {
            // Rows answer on press, like any native list.
            Some(Hit::Row(id)) => {
                if let Some(i) = self.place_of(self.meant(y, id, now)) {
                    self.select(i);
                }
            }
            Some(Hit::Unfold(id)) if self.meant(y, id, now) != id => self.press = None,
            Some(Hit::Bar) => {
                let (len, top) = self.thumb(self.scroll as f32);
                let grab = y - top;
                self.grab = Some(if (0.0..len).contains(&grab) { grab } else { len / 2.0 });
                self.drag(y - self.grab.unwrap_or(0.0));
            }
            _ => {}
        }
    }

    /// The task that a click at this height meant, when `id` is there now.
    /// Nobody can have meant one that just got there. If the one that was there
    /// is gone, better pick nothing.
    fn meant(&self, y: f32, id: u32, now: u64) -> u32 {
        let (before, scroll, at) = &self.former;
        let slot = ((y - self.track.y) / (self.track.h / self.visible as f32)).max(0.0) as usize;
        before.get(slot).filter(|_| *scroll == self.scroll && now < at + LATE_MS).copied().unwrap_or(id)
    }

    /// The second click of a double-click.
    pub fn double_click(&mut self, x: f32, y: f32, now: u64) {
        self.mouse_down(x, y, now);
        if let Some(Hit::Row(id)) = self.hit(x, y).filter(|_| self.asking.is_none()) {
            if self.selected == Some(id) {
                self.unfold(id);
            }
        }
    }

    /// A click with one of the other buttons.
    pub fn other_button(&mut self, x: f32, y: f32) {
        if !matches!(self.hit(x, y), Some(Hit::Item(_) | Hit::MenuBox)) {
            self.menu = None;
        }
    }

    /// Opens the menu of the task at this spot, or of the picked one. Returns
    /// true when there is one.
    pub fn context(&mut self, at: Option<(f32, f32)>, now: u64) -> bool {
        if self.sheet || self.menu.is_some() {
            return false;
        }
        let i = match at.map(|(x, y)| (self.hit(x, y), y)) {
            Some((Some(Hit::Row(id) | Hit::Unfold(id)), y)) => self.place_of(self.meant(y, id, now)),
            Some(_) => None,
            None => self.selected.and_then(|id| self.place_of(id)),
        };
        let Some(i) = i else { return false };
        self.asking = None;
        self.select(i);
        let t = &self.rows[i];
        self.acts = vec![(Act::Folder, "Open file location", !t.folders.is_empty())];
        if t.of.is_none() && t.count > 1 {
            self.acts.push((Act::Unfold, if self.open.contains(&t.id) { "Hide processes" } else { "Show processes" }, true));
        }
        self.acts.push((Act::End, t.end_word(), !t.locked));
        // From the keyboard it belongs to the row, and starts with a line lit.
        let row = self.track.h / self.visible as f32;
        let x = self.hits.iter().find(|h| matches!(h.1, Hit::Row(_))).map_or(20.0, |h| h.0.x);
        self.menu_spot = at.unwrap_or((x + 44.0, self.track.y + (i as f32 - self.scroll as f32 + 1.0) * row - 4.0));
        (self.menu, self.menu_shown) = (Some(Menu::Task), Menu::Task);
        self.menu_at = usize::MAX;
        if at.is_none() {
            self.menu_step(false);
        }
        self.light_menu();
        true
    }

    /// Switches between the layouts. Picking the one that's there does nothing.
    fn arrange(&mut self, full: bool) -> Option<Cmd> {
        if self.full == full {
            return None;
        }
        self.full = full;
        self.motion.set(Anim::Reflow, 0.0);
        // These belong where the list was, so they don't travel to where it is.
        self.motion.forget(Anim::ColumnX);
        self.motion.forget(Anim::ColumnW);
        Some(Cmd::Layout)
    }

    /// How many lines a menu has.
    pub fn lines(&self, m: Menu) -> usize {
        match m {
            Menu::Theme => THEMES.len(),
            Menu::Layout => LAYOUTS.len(),
            Menu::Rate => RATES.len(),
            Menu::Task => self.acts.len(),
        }
    }

    /// Whether a line of the menu being drawn does anything.
    pub fn works(&self, i: usize) -> bool {
        self.menu_shown != Menu::Task || self.acts.get(i).is_some_and(|a| a.2)
    }

    /// Moves on to the next line that does something, or the one before.
    fn menu_step(&mut self, back: bool) {
        let n = self.lines(self.menu_shown);
        for _ in 0..n {
            self.menu_at = match (self.menu_at, back) {
                (i, false) if i >= n - 1 => 0,
                (i, true) if i == 0 || i >= n => n - 1,
                (i, false) => i + 1,
                (i, true) => i - 1,
            };
            if self.works(self.menu_at) {
                break;
            }
        }
    }

    /// A menu opens with its highlight already in place.
    fn light_menu(&mut self) {
        for i in 0..self.lines(self.menu_shown) {
            self.motion.set(Anim::Hover(Hit::Item(i)), (i == self.menu_at) as u8 as f32);
        }
    }

    pub fn mouse_up(&mut self, x: f32, y: f32, now: u64) -> Option<Cmd> {
        self.grab = None;
        let p = self.press.take()?;
        if matches!(p, Hit::Row(_)) || self.hit(x, y) != Some(p) {
            return None;
        }
        self.activate(p, now)
    }

    /// Windows took the mouse away in the middle of a press.
    pub fn mouse_cancel(&mut self) {
        self.press = None;
        self.grab = None;
    }

    pub fn wheel(&mut self, rows: i32, now: u64) -> bool {
        if self.sheet || self.menu.is_some() {
            return false;
        }
        let before = self.scroll;
        self.scroll = self.scroll.saturating_add_signed(rows as isize);
        self.clamp_scroll();
        self.hold_until = now + HOLD_MS;
        self.scroll != before
    }

    fn select(&mut self, i: usize) {
        if let Some(t) = self.rows.get(i) {
            let id = t.id;
            if self.selected != Some(id) {
                self.asking = None;
            }
            self.selected = Some(id);
            self.notice = None;
            self.show(i);
        }
    }

    /// Scrolls just far enough to have a row in full view.
    fn show(&mut self, i: usize) {
        if i < self.scroll {
            self.scroll = i;
        } else if i >= self.scroll + self.visible {
            self.scroll = i + 1 - self.visible;
        }
    }

    pub fn activate(&mut self, h: Hit, now: u64) -> Option<Cmd> {
        match h {
            Hit::Sort(s) => {
                self.set_sort(s);
                return Some(Cmd::Sort);
            }
            Hit::Row(id) => {
                if let Some(i) = self.place_of(id) {
                    self.select(i);
                }
            }
            Hit::End => {
                if let Some(i) = self.rows.iter().position(|t| Some(t.id) == self.selected && !t.locked) {
                    self.show(i);
                    self.asking = Some((self.rows[i].id, now));
                    // A button that's still held down answered another one.
                    self.press = None;
                    self.notice = None;
                    self.focus = self.focus.map(|_| Hit::CancelEnd);
                }
            }
            Hit::Unfold(id) => self.unfold(id),
            Hit::CancelEnd => {
                self.asking = None;
                self.focus = self.focus.map(|_| Hit::End);
            }
            Hit::ConfirmEnd => {
                // The question stays up until there's an answer.
                let (id, _) = self.asking.filter(|a| self.ending.is_none_or(|e| e.0 != a.0))?;
                self.ending = Some((id, now));
                self.focus = None;
                return Some(Cmd::End(id));
            }
            Hit::SetupTemp => {
                self.sheet = true;
                self.asking = None;
                let first = if self.vitals.as_ref().is_some_and(|v| v.cpu_temp == Temp::NeedsDriver) { Hit::SheetSite } else { Hit::SheetAdmin };
                self.focus = self.focus.map(|_| first);
            }
            Hit::Open(m) => {
                if self.menu.take() != Some(m) {
                    self.menu = Some(m);
                    self.menu_shown = m;
                    self.menu_at = match m {
                        Menu::Theme => self.theme,
                        Menu::Layout => self.full as usize,
                        _ => self.rate,
                    };
                    self.light_menu();
                }
            }
            Hit::Item(i) if !self.works(i) => {}
            Hit::Item(i) => match self.menu.take()? {
                Menu::Theme => {
                    self.theme = i.min(THEMES.len() - 1);
                    return Some(Cmd::Theme);
                }
                Menu::Layout => return self.arrange(i == 1),
                Menu::Rate => {
                    self.rate = i.min(RATES.len() - 1);
                    return Some(Cmd::Rate);
                }
                Menu::Task => {
                    let id = self.selected?;
                    match self.acts.get(i)?.0 {
                        Act::Folder => return Some(Cmd::Folder(self.task(Some(id))?.of.unwrap_or(id))),
                        Act::Unfold => self.unfold(id),
                        Act::End => return self.activate(Hit::End, now),
                    }
                }
            },
            Hit::Away => self.menu = None,
            Hit::SheetClose => {
                self.sheet = false;
                self.focus = self.focus.map(|_| Hit::SetupTemp);
            }
            Hit::SheetSite => return Some(Cmd::OpenSite),
            Hit::SheetAdmin => return Some(Cmd::RestartAdmin),
            Hit::Minimize => return Some(Cmd::Minimize),
            Hit::Maximize => return Some(Cmd::ToggleMaximize),
            Hit::Close => return Some(Cmd::Close),
            Hit::List | Hit::Bar | Hit::Chart | Hit::Sheet | Hit::MenuBox | Hit::Hint(_) => {}
        }
        None
    }

    /// Controls Tab can reach, in reading order.
    fn stops(&self) -> Vec<Hit> {
        let mut v: Vec<Hit> = Vec::new();
        let mut hits = self.hits.clone();
        // Tops of one row of controls may differ by a few pixels.
        hits.sort_by_key(|(r, _)| ((r.mid().1 / 24.0) as i32, r.x as i32));
        for (_, h) in &hits {
            let ok = match h {
                Hit::SheetClose | Hit::SheetSite | Hit::SheetAdmin => self.sheet,
                Hit::Open(_) | Hit::Sort(_) | Hit::SetupTemp | Hit::End | Hit::ConfirmEnd | Hit::CancelEnd => !self.sheet,
                _ => false,
            };
            if ok && !v.contains(h) {
                v.push(*h);
            }
        }
        v
    }

    fn step_focus(&mut self, back: bool) {
        let stops = self.stops();
        let n = stops.len();
        if n == 0 {
            return;
        }
        let at = self.focus.and_then(|f| stops.iter().position(|&s| s == f));
        self.focus = Some(stops[match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        }]);
    }

    pub fn key(&mut self, k: Key, now: u64) -> Option<Cmd> {
        self.typed.text.clear();
        if self.menu.is_some() {
            match k {
                Key::Down | Key::Tab(false) => self.menu_step(false),
                Key::Up | Key::Tab(true) => self.menu_step(true),
                Key::Home | Key::End => {
                    self.menu_at = usize::MAX;
                    self.menu_step(k == Key::End);
                }
                Key::Enter => return self.activate(Hit::Item(self.menu_at), now),
                Key::Escape => self.menu = None,
                _ => {}
            }
            return None;
        }
        match k {
            Key::Tab(back) => {
                self.step_focus(back);
                return None;
            }
            Key::Enter => {
                // Only something that's really on screen can be pressed.
                let f = self.focus.filter(|f| self.stops().contains(f))?;
                return self.activate(f, now);
            }
            Key::Escape => {
                if self.sheet {
                    return self.activate(Hit::SheetClose, now);
                } else if self.asking.take().is_none() {
                    self.selected = None;
                }
                self.focus = None;
                return None;
            }
            Key::Left | Key::Right if self.asking.is_some() => {
                self.focus = Some(if k == Key::Left { Hit::ConfirmEnd } else { Hit::CancelEnd });
                return None;
            }
            _ => {}
        }
        if self.sheet || self.rows.is_empty() {
            return None;
        }
        let at = self.selected.and_then(|id| self.rows.iter().position(|t| t.id == id));
        // Right and Left open and close a program, and lead in and out of it.
        if let (Key::Left | Key::Right, Some(i)) = (k, at) {
            let t = &self.rows[i];
            let open = self.open.contains(&t.id);
            self.hold_until = now + HOLD_MS;
            match (k, t.of) {
                (Key::Left, Some(of)) => self.place_of(of).into_iter().for_each(|i| self.select(i)),
                (Key::Right, None) if open => self.select(i + 1),
                (_, None) if open == (k == Key::Left) => self.unfold(t.id),
                _ => {}
            }
            return None;
        }
        let last = self.rows.len() - 1;
        let page = self.visible.max(2) - 1;
        let to = match k {
            Key::Down => at.map_or(0, |i| (i + 1).min(last)),
            Key::Up => at.map_or(0, |i| i.saturating_sub(1)),
            Key::PageDown => at.map_or(0, |i| (i + page).min(last)),
            Key::PageUp => at.map_or(0, |i| i.saturating_sub(page)),
            Key::Home => 0,
            Key::End => last,
            Key::Delete => {
                if self.asking.is_none() {
                    self.activate(Hit::End, now);
                    if self.asking.is_some() {
                        self.focus = Some(Hit::CancelEnd);
                    }
                }
                return None;
            }
            _ => return None,
        };
        // Moving through the list lets go of whatever button had the focus.
        self.focus = None;
        self.hold_until = now + HOLD_MS;
        self.select(to);
        None
    }

    /// Typing a name jumps to it. A lone 1 to 4 picks a column instead.
    pub fn letter(&mut self, c: char, now: u64) -> Option<Cmd> {
        if self.sheet || self.menu.is_some() || c.is_control() {
            return None;
        }
        if !self.seeking(now) {
            self.typed = Typed { from: self.selected, ..Typed::default() };
        }
        if self.typed.text.is_empty() {
            if let Some(d) = c.to_digit(10).filter(|d| (1..=4).contains(d)) {
                let by = Sort::ALL[d as usize - 1];
                return if by == Sort::Gpu && !self.has_gpu() { None } else { self.activate(Hit::Sort(by), now) };
            }
            if c == ' ' {
                return None;
            }
        }
        self.typed.text.extend(c.to_lowercase());
        self.typed.at = now;
        self.seek(now);
        None
    }

    /// Selects the task whose name was typed, or goes back to the one from
    /// before when there's none. One letter over and over runs through all the
    /// tasks that start with it.
    fn seek(&mut self, now: u64) {
        let text = std::mem::take(&mut self.typed.text);
        let once = text.chars().next().filter(|a| text.chars().all(|c| c == *a)).map_or(0, char::len_utf8);
        let next = self.selected.and_then(|id| self.place_of(id)).map_or(0, |i| i + 1);
        // A lone letter looks past the current one, like in any list.
        let start = if text.len() == once { next } else { 0 };
        let found = self.find(&text, start).or_else(|| (once > 0).then(|| self.find(&text[..once], next)).flatten());
        let to = found.or_else(|| self.place_of(self.typed.from?));
        (self.typed.text, self.typed.found) = (text, found.is_some());
        if let Some(i) = to {
            self.focus = None;
            self.hold_until = now + HOLD_MS;
            self.select(i);
        } else {
            self.selected = None;
        }
    }

    /// The first task from `at` on that starts with `want`, in its name, a word
    /// of it, or its file.
    fn find(&self, want: &str, at: usize) -> Option<usize> {
        let starts = |s: &str| s.to_lowercase().starts_with(want);
        let word = |s: &str| {
            let part = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}');
            s.char_indices().zip(s.chars().skip(1)).any(|((i, a), b)| !part(a) && part(b) && starts(&s[i + a.len_utf8()..]))
        };
        let n = self.rows.len();
        let ways: [&dyn Fn(&Task) -> bool; 3] = [&|t| starts(&t.name), &|t| word(&t.name), &|t| starts(&t.exe)];
        ways.iter().find_map(|way| (at..n).chain(0..at.min(n)).find(|&i| way(&self.rows[i])))
    }
}

/// Whether a path leads through this folder, or these.
fn within(path: &str, part: &str) -> bool {
    path.match_indices(part).any(|(i, _)| {
        let (before, after) = (&path[..i], &path[i + part.len()..]);
        (before.is_empty() || before.ends_with('\\')) && (after.is_empty() || after.starts_with('\\'))
    })
}

/// The innermost folder that none of the others are in. Without one, it takes as
/// many of the innermost ones as no other path ends with.
fn own_folder<'a>(path: &'a str, others: &[&str]) -> Option<&'a str> {
    let single = path.rsplit('\\').find(|f| !others.iter().any(|o| within(o, f)));
    let ends = |o: &str, with: &str| o.strip_suffix(with).is_some_and(|r| r.is_empty() || r.ends_with('\\'));
    let several = || path.rmatch_indices('\\').map(|(i, _)| &path[i + 1..]).chain([path]).find(|s| !others.iter().any(|o| ends(o, s)));
    single.or_else(several).filter(|f| !f.is_empty())
}

/// One copy of the sorting code does for every order.
fn sort(rows: &mut [Task], by: &dyn Fn(&Task, &Task) -> Ordering) {
    rows.sort_by(|a, b| by(a, b));
}

/// Average of an app's CPU, RAM and GPU share, or of the two that exist.
fn combined(cpu: f32, ram: f32, gpu: Option<f32>) -> f32 {
    gpu.map_or((cpu + ram) / 2.0, |g| (cpu + ram + g) / 3.0)
}

const GB: f64 = 1073741824.0;

pub fn gigabytes(b: u64) -> String {
    format!("{:.1}", b as f64 / GB)
}

/// Memory in whatever unit says the most, as number and unit.
pub fn amount(b: u64) -> (String, &'static str) {
    let mb = b as f64 / 1048576.0;
    if mb < 999.5 { (format!("{:.0}", if b > 0 { mb.max(1.0) } else { 0.0 }), "MB") } else { (gigabytes(b), "GB") }
}

/// What the app itself uses. Usually too little for one decimal.
pub fn own_use((cpu, ram): (f32, u64)) -> String {
    let ram = amount(ram);
    if cpu < 0.95 { format!("{cpu:.2}% CPU and {} {}", ram.0, ram.1) } else { format!("{cpu:.1}% CPU and {} {}", ram.0, ram.1) }
}

pub fn rate_text(ms: u32) -> String {
    if ms % 1000 == 0 { format!("{} s", ms / 1000) } else { format!("{:.1} s", ms as f32 / 1000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, cpu: f32, ram_pct: f32, gpu: f32) -> Task {
        Task {
            id,
            exe: format!("{id}.exe").into(),
            name: ["Alpha", "Bravo", "Charlie", "Delta"][id as usize].into(),
            count: 1,
            now: Use { cpu, ram: (ram_pct * 1e8) as u64, gpu: Some(gpu), all: 0.0 },
            was: Use::default(),
            ram_pct,
            ..Task::default()
        }
    }
    fn sample(tasks: Vec<Task>, gpu: Option<f32>) -> Sample {
        let vitals = Vitals {
            cpu: 10.0,
            threads: vec![10.0; 12],
            cpu_temp: Temp::Read(50.0),
            gpu,
            gpu_temp: Some(50.0),
            gpu_hot: 85.0,
            vram_used: 1,
            vram_total: 2,
            ram_used: 1,
            ram_total: 2,
        };
        Sample { vitals, tasks, ..Sample::default() }
    }
    impl App {
        fn feed(&mut self, s: Sample, now: u64) {
            self.update(Sample { at: now, span: 1000, ..s }, now);
        }
    }
    fn order(a: &App) -> Vec<u32> {
        a.rows.iter().map(|t| t.id).collect()
    }
    fn three() -> Vec<Task> {
        vec![task(0, 30.0, 1.0, 2.0), task(1, 5.0, 20.0, 1.0), task(2, 1.0, 5.0, 60.0)]
    }
    fn app(tasks: Vec<Task>, sort: Sort) -> App {
        let mut a = App::new(Machine::default());
        a.set_sort(sort);
        a.feed(sample(tasks, Some(50.0)), 0);
        a.hits = vec![
            (Rect::new(0.0, 0.0, 10.0, 10.0), Hit::Row(0)),
            (Rect::new(0.0, 10.0, 10.0, 10.0), Hit::End),
            (Rect::new(0.0, 10.0, 10.0, 10.0), Hit::CancelEnd),
            (Rect::new(0.0, 20.0, 10.0, 10.0), Hit::ConfirmEnd),
        ];
        a
    }

    #[test]
    fn every_sort_orders_by_its_own_column() {
        let mut a = app(three(), Sort::Combined);
        for (s, want) in
            [(Sort::Cpu, [0, 1, 2]), (Sort::Ram, [1, 2, 0]), (Sort::Gpu, [2, 0, 1]), (Sort::Combined, [2, 0, 1])]
        {
            a.set_sort(s);
            assert_eq!(order(&a), want, "{s:?}");
        }
    }

    #[test]
    fn combined_is_the_plain_average() {
        let a = app(vec![task(0, 30.0, 12.0, 3.0)], Sort::Cpu);
        assert!((a.rows[0].now.all - 15.0).abs() < 1e-4);
        let mut b = App::new(Machine::default());
        b.sort = Sort::Gpu;
        b.feed(sample(vec![task(0, 30.0, 12.0, 0.0)], None), 0);
        assert!((b.rows[0].now.all - 21.0).abs() < 1e-4);
        assert_eq!(b.sorted_by(), Sort::Combined, "no card, no GPU column");
    }

    #[test]
    fn close_values_dont_make_rows_flicker() {
        let mut a = app(vec![task(0, 1.3, 1.0, 0.0), task(1, 1.2, 1.0, 0.0)], Sort::Cpu);
        let (mut swaps, mut now) = (0, 0);
        let mut tick = || {
            now += 1000;
            now
        };
        for i in 0..20 {
            let before = order(&a);
            // The two trade places in the numbers on every reading.
            let (x, y) = if i % 2 == 0 { (1.2, 1.35) } else { (1.35, 1.2) };
            a.feed(sample(vec![task(0, x, 1.0, 0.0), task(1, y, 1.0, 0.0)], Some(1.0)), tick());
            swaps += (order(&a) != before) as u32;
        }
        assert_eq!(swaps, 0);
        // Staying ahead, even by a little, does count after a moment.
        for _ in 0..8 {
            a.feed(sample(vec![task(0, 1.2, 1.0, 0.0), task(1, 1.3, 1.0, 0.0)], Some(1.0)), tick());
        }
        assert_eq!(order(&a), [1, 0]);
        // A clear jump counts at once.
        a.feed(sample(vec![task(0, 40.0, 1.0, 0.0), task(1, 1.3, 1.0, 0.0)], Some(1.0)), tick());
        assert_eq!(order(&a), [0, 1]);
    }

    #[test]
    fn numbers_are_exact_and_only_the_order_looks_back() {
        for (gap, least, most) in [(500, 50.0, 65.0), (1000, 35.0, 45.0), (5000, 0.0, 1.5), (3_600_000, 0.0, 0.0)] {
            let mut a = app(vec![task(0, 100.0, 1.0, 0.0)], Sort::Cpu);
            a.feed(sample(vec![task(0, 3.0, 1.0, 0.0)], Some(1.0)), gap);
            assert_eq!((a.rows[0].now.cpu, a.rows[0].now.all), (3.0, 4.0 / 3.0), "a task can't use more than all of them");
            let v = a.rows[0].calm.cpu - 3.0;
            assert!((least - 3.0..=most).contains(&v), "{v} after {gap} ms");
        }
        // Whatever ends a burst, the list agrees with the numbers one reading later.
        let mut a = app(three(), Sort::Cpu);
        a.feed(sample(vec![task(0, 90.0, 1.0, 2.0), task(1, 12.0, 20.0, 1.0), task(2, 10.0, 5.0, 60.0)], Some(1.0)), 1000);
        let after = || vec![task(0, 0.3, 1.0, 2.0), task(1, 12.0, 20.0, 1.0), task(2, 10.0, 5.0, 60.0)];
        a.feed(sample(after(), Some(1.0)), 2000);
        assert_eq!(order(&a), [0, 1, 2], "it may just catch its breath");
        a.feed(sample(after(), Some(1.0)), 3000);
        assert_eq!(order(&a), [1, 2, 0]);
    }

    #[test]
    fn a_task_sinks_past_many_close_ones_at_once() {
        let many = |first: f32| -> Vec<Task> {
            (0..24).map(|i| Task { id: i, ram_pct: 0.24, now: Use { ram: ((if i == 0 { first } else { 78.0 - i as f32 * 0.5 }) * 1048576.0) as u64, ..Use::default() }, ..task(0, 0.0, 0.0, 0.0) }).collect()
        };
        let mut a = app(many(79.0), Sort::Ram);
        assert_eq!(order(&a)[0], 0);
        for t in [1000, 2000] {
            a.feed(sample(many(60.0), Some(1.0)), t);
        }
        assert_eq!(order(&a).last(), Some(&0));
        let sorted = |a: &App| a.rows.windows(2).all(|w| w[0].now.ram >= w[1].now.ram);
        assert!(sorted(&a));

        // Whatever the numbers do, once they settle the order is right after two more readings.
        let mut seed = 7u32;
        let mut roll = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % 1000
        };
        for i in 3..60 {
            let list: Vec<Task> = many(60.0).into_iter().map(|t| Task { hung: roll() < 30, now: Use { ram: (60 + roll() as u64 % 20) << 20, ..Use::default() }, ..t }).collect();
            for k in 0..3 {
                a.feed(sample(list.clone(), Some(1.0)), i * 3000 + k * 1000);
            }
            assert!(a.rows.windows(2).all(|w| if w[0].hung == w[1].hung { w[0].now.ram >= w[1].now.ram } else { w[0].hung }));
        }
    }

    #[test]
    fn the_cost_of_opening_isnt_the_cost_of_running() {
        let own = |cpu: f32, span: u64| Sample { self_cpu: cpu, self_ram: 8 << 20, span, ..sample(three(), None) };
        let read = |a: &mut App, cpu: f32, span: u64, at: u64| {
            a.update(Sample { at, ..own(cpu, span) }, at);
            a.self_use
        };
        let mut a = App::new(Machine::default());
        assert_eq!(read(&mut a, 9.0, 220, 1000), None);
        assert_eq!(read(&mut a, 3.0, 1000, 2000), None, "that's names and icons");
        assert_eq!(read(&mut a, 0.2, 1000, 3000), Some((0.2, 8 << 20)));
        // The same goes for coming back after an hour.
        assert!(read(&mut a, 5.0, 160, 3_600_000).unwrap().0 < 0.4);
    }

    #[test]
    fn a_late_click_picks_what_was_there() {
        let flipped = || vec![task(0, 0.0, 1.0, 2.0), task(1, 90.0, 20.0, 1.0), task(2, 1.0, 5.0, 60.0)];
        let ready = || {
            let mut a = app(three(), Sort::Cpu);
            a.track = Rect::new(0.0, 0.0, 10.0, 80.0);
            a.visible = 8;
            a
        };
        let mut a = ready();
        a.feed(sample(flipped(), Some(1.0)), 5000);
        assert_eq!(order(&a)[0], 1);
        // The next picture has the new task there.
        a.hits[0].1 = Hit::Row(1);
        a.mouse_down(5.0, 5.0, 5120);
        assert_eq!(a.selected, Some(0), "it was there when the finger moved");
        a.mouse_down(5.0, 5.0, 5400);
        assert_eq!(a.selected, Some(1));

        // The one that was there has closed, and another moved up.
        let mut a = ready();
        a.feed(sample(flipped().split_off(1), Some(1.0)), 5000);
        a.hits[0].1 = Hit::Row(1);
        a.mouse_down(5.0, 5.0, 5120);
        assert_eq!(a.selected, None);
        a.mouse_down(5.0, 5.0, 5300);
        assert_eq!(a.selected, Some(1));

        // The same when it was ended from here.
        let mut a = ready();
        a.end_finished(0, EndResult::Ended(1), 5000);
        a.hits[0].1 = Hit::Row(1);
        a.mouse_down(5.0, 5.0, 5120);
        assert_eq!(a.selected, None);
        // Scrolling moves everything, so then only what's seen counts.
        a.end_finished(1, EndResult::Ended(1), 6000);
        a.hits[0].1 = Hit::Row(2);
        a.scroll += 1;
        a.mouse_down(5.0, 5.0, 6120);
        assert_eq!(a.selected, Some(2));
    }

    #[test]
    fn an_older_reading_brings_nothing_back() {
        let mut a = app(three(), Sort::Cpu);
        a.motion.set(Anim::Row(0), 0.0);
        a.end_finished(0, EndResult::Ended(1), 1000);
        assert_eq!(order(&a), [1, 2]);
        assert!(a.motion.at(Anim::Row(0)).is_none(), "nothing left to come back to");
        // It was taken while the task was still there.
        a.update(Sample { at: 990, ..sample(three(), Some(1.0)) }, 1010);
        assert_eq!(order(&a), [1, 2]);
        assert_eq!(a.notice.as_ref().unwrap().0, "Ended Alpha.");
        // This time it really is back.
        a.update(Sample { at: 1990, ..sample(three(), Some(1.0)) }, 2000);
        assert_eq!(a.rows.len(), 3);
        assert_eq!(a.notice.as_ref().unwrap().0, "Alpha is running again.");
    }

    #[test]
    fn namesakes_are_told_apart() {
        let mut t = three();
        for (t, folders) in t.iter_mut().zip([r"Games\One\bin", r"Games\Two\bin", r"Games\Two\bin"]) {
            (t.name, t.exe) = ("Launcher".into(), "launcher.exe".into());
            t.folders = folders.into();
        }
        let titles = |t: &[Task]| app(t.to_vec(), Sort::Cpu).rows.iter().map(|t| t.title()).collect::<Vec<_>>();
        t[2].name = "Other".into();
        assert_eq!(titles(&t), ["Launcher in One", "Launcher in Two", "Other"]);
        // Same name, same folder, different file.
        t[2].name = "Launcher".into();
        t[2].exe = "agent.exe".into();
        assert_eq!(titles(&t), ["Launcher in One", "Launcher in Two", "Launcher (agent.exe)"]);
        assert_eq!(titles(&t[1..]), ["Launcher (launcher.exe)", "Launcher (agent.exe)"]);
        assert_eq!(titles(&t[..1]), ["Launcher"]);
        // Any two of these differ somewhere. It has to be where all of them do.
        let all = |paths: &[&'static str]| -> Vec<Option<&'static str>> {
            let others = |i: usize| paths.iter().enumerate().filter(|p| p.0 != i).map(|p| *p.1).collect::<Vec<_>>();
            paths.iter().enumerate().map(|(i, p)| own_folder(p, &others(i))).collect()
        };
        assert_eq!(all(&[r"Servers\darkrp\server", r"Servers\sandbox\server", r"Games\gmod"]), [Some("darkrp"), Some("sandbox"), Some("gmod")]);
        assert_eq!(all(&[r"srv", r"srv\backup"]), [Some("srv"), Some("backup")]);
        assert_eq!(all(&[r"bar\x", r"foo\x", r"foo\bar"]), [Some(r"bar\x"), Some(r"foo\x"), Some("bar")]);
        assert_eq!(all(&["", "x", "y"]), [None, Some("x"), Some("y")]);
        assert_eq!(all(&["same", "same"]), [None, None]);
        assert_eq!(all(&[r"C:\srv", r"D:\srv"]), [Some("C:"), Some("D:")]);
        assert!(within(r"a\bc\d", "bc") && within(r"a\bc\d", r"bc\d") && !within(r"a\bc\d", "b") && !within(r"a\bc\d", "c"));
    }

    #[test]
    fn whoever_was_told_apart_stays_recognizable() {
        let server = |id: u32, folders: &str| Task { name: "srcds".into(), exe: "srcds.exe".into(), folders: folders.into(), ..task(id, 9.0 - id as f32, 1.0, 1.0) };
        let all = [server(0, r"Servers\darkrp\server"), server(1, r"Servers\sandbox\server"), server(2, r"Games\gmod")];
        let titles = |a: &App| a.rows.iter().map(|t| t.title()).collect::<Vec<_>>();
        let mut a = app(all.to_vec(), Sort::Cpu);
        assert_eq!(titles(&a), ["srcds in darkrp", "srcds in sandbox", "srcds in gmod"]);
        a.end_finished(1, EndResult::Ended(1), 1000);
        assert_eq!(a.notice.as_ref().unwrap().0, "Ended srcds in sandbox.");
        a.feed(sample(vec![all[0].clone(), all[2].clone()], None), 2000);
        assert_eq!(titles(&a), ["srcds in darkrp", "srcds in gmod"], "server would do now, but nobody knows it by that");
        a.feed(sample(vec![all[0].clone()], None), 3000);
        assert_eq!(titles(&a), ["srcds in darkrp"]);
        // Unless that isn't true anymore.
        a.feed(sample(vec![all[0].clone(), server(3, r"Backup\darkrp\server")], None), 4000);
        assert_eq!(titles(&a), ["srcds in Servers", "srcds in Backup"]);
        // The same two files in two places.
        let python = |id: u32, exe: &str, at: &str| Task { name: "Python".into(), exe: exe.into(), folders: format!(r"Programs\{at}").into(), ..task(id, 9.0 - id as f32, 1.0, 1.0) };
        let mut b = app(vec![python(0, "python.exe", "3.11"), python(1, "pythonw.exe", "3.11"), python(2, "python.exe", "3.12"), python(3, "pythonw.exe", "3.12")], Sort::Cpu);
        assert_eq!(titles(&b), ["Python (python.exe) in 3.11", "Python (pythonw.exe) in 3.11", "Python (python.exe) in 3.12", "Python (pythonw.exe) in 3.12"]);
        b.end_finished(1, EndResult::Ended(1), 0);
        assert_eq!(b.notice.as_ref().unwrap().0, "Ended Python (pythonw.exe) in 3.11.");
        // Two that only shared a name until the real ones were found.
        a.set_name(0, "Garry's Mod Server".into(), None, 5000);
        assert_eq!(titles(&a), ["Garry's Mod Server", "srcds in Backup"]);
    }

    /// Alpha runs in three processes, Bravo in two and Charlie in one.
    fn split(cpu: [f32; 6]) -> Sample {
        let of = [0, 0, 0, 1, 1, 2];
        let sum = |id: u32| (0..6).filter(|&i| of[i] == id).map(|i| cpu[i]).sum::<f32>();
        let tasks = (0..3).map(|id| Task { count: 3 - id, folders: r"C:\Games".into(), ..task(id, sum(id), 1.0, 0.0) }).collect();
        let part = |i: usize| Part { id: PART | i as u32, of: of[i], pid: 100 + i as u32, created: 7, now: Use { cpu: cpu[i], ram: 1 << 20, gpu: Some(0.0), all: 0.0 }, ..Part::default() };
        Sample { parts: (0..6).map(part).collect(), ..sample(tasks, Some(1.0)) }
    }
    fn opened() -> App {
        let mut a = App::new(Machine::default());
        a.set_sort(Sort::Cpu);
        a.feed(split([1.0, 6.0, 3.0, 4.0, 1.0, 2.0]), 1000);
        a.unfold(0);
        a
    }

    #[test]
    fn a_program_opens_up_into_its_processes() {
        let p = |i: u32| PART | i;
        let mut a = opened();
        assert_eq!(order(&a), [0, p(1), p(2), p(0), 1, 2], "heaviest first, right below it");
        assert_eq!(a.rows[1].title(), "Alpha (PID 101)");
        // Both levels keep their own order, and nobody leaves their program.
        for t in [2000, 3000] {
            a.feed(split([9.0, 0.0, 0.0, 30.0, 1.0, 2.0]), t);
        }
        assert_eq!(order(&a), [1, 0, p(0), p(1), p(2), 2]);
        a.unfold(1);
        assert_eq!(order(&a), [1, p(3), p(4), 0, p(0), p(1), p(2), 2]);
        a.set_sort(Sort::Ram);
        assert_eq!(a.rows.iter().filter(|t| t.of.is_none()).count(), 3);
        assert!(a.rows.windows(2).all(|w| w[1].of.is_none() || w[1].of == Some(w[0].id) || w[1].of == w[0].of));
        // Going back to the program when one that was picked is put away.
        a.selected = Some(p(2));
        a.unfold(0);
        assert_eq!((a.selected, a.open.clone()), (Some(0), vec![1]));
        // There's nothing to open here.
        a.unfold(2);
        a.unfold(p(3));
        a.unfold(77);
        assert_eq!(a.open, [1]);
        // One of the two is gone, and with it the reason to list them.
        let mut s = split([9.0, 0.0, 0.0, 30.0, 1.0, 2.0]);
        s.tasks[1].count = 1;
        s.parts.remove(4);
        a.feed(s, 4000);
        assert!(a.open.is_empty() && a.rows.len() == 3);
    }

    #[test]
    fn closing_a_program_puts_the_list_back() {
        let p = |i: u32| PART | i;
        let mut a = opened();
        a.unfold(0);
        a.visible = 3;
        assert_eq!((order(&a), a.scroll), (vec![0, 1, 2], 0));
        // Its two processes need the room of the row above.
        a.unfold(1);
        assert_eq!((order(&a), a.scroll), (vec![0, 1, p(3), p(4), 2], 1));
        a.unfold(1);
        assert_eq!((order(&a), a.scroll), (vec![0, 1, 2], 0));
        // Not when it was moved since, or there's a new order.
        a.unfold(1);
        a.wheel(1, 5000);
        a.unfold(1);
        assert_eq!(a.scroll, 0, "three rows fit anyway");
        a.visible = 2;
        a.unfold(1);
        assert_eq!(a.scroll, 1);
        a.wheel(-1, 5000);
        a.wheel(2, 5000);
        a.unfold(1);
        assert_eq!(a.scroll, 1, "as far as the list still goes");
        a.set_sort(Sort::Ram);
        assert!(a.made_room.is_empty());
        // One inside the other: closing the first forgets about the second.
        a.set_sort(Sort::Cpu);
        a.visible = 3;
        a.unfold(0);
        a.unfold(1);
        assert_eq!(a.made_room.len(), 2);
        a.unfold(0);
        assert!(a.made_room.is_empty());
        let i = a.place_of(1).unwrap();
        a.unfold(1);
        assert!((a.scroll..a.scroll + 3).contains(&i), "what was closed stays in view");
    }

    #[test]
    fn one_process_ends_without_the_others() {
        let p = |i: u32| PART | i;
        let mut a = opened();
        a.activate(Hit::Row(p(2)), 1000);
        a.activate(Hit::End, 1000);
        assert_eq!(a.activate(Hit::ConfirmEnd, 2000), Some(Cmd::End(p(2))));
        a.end_finished(p(2), EndResult::Ended(1), 2100);
        assert_eq!(a.notice.as_ref().unwrap().0, "Ended Alpha (PID 102).");
        assert_eq!((order(&a), a.rows[0].count), (vec![0, p(1), p(0), 1, 2], 2));
        // A reading from before doesn't bring it back.
        a.update(Sample { at: 2050, ..split([1.0, 6.0, 3.0, 4.0, 1.0, 2.0]) }, 2150);
        assert!(!order(&a).contains(&p(2)));
        a.end_finished(p(1), EndResult::Ended(1), 2200);
        assert_eq!(order(&a), [0, 1, 2], "a list of one says nothing new");
        // Ending the program takes along whatever is listed below it.
        a.unfold(1);
        a.end_finished(1, EndResult::Ended(2), 2300);
        assert_eq!(order(&a), [0, 2]);
        assert!(a.parts.iter().all(|x| x.of != 1));
    }

    #[test]
    fn arrows_lead_in_and_out_of_a_program() {
        let p = |i: u32| PART | i;
        let mut a = opened();
        a.unfold(0);
        let mut press = |k: Key| {
            a.key(k, 5000);
            (a.selected, a.open.len())
        };
        assert_eq!(press(Key::Down), (Some(0), 0));
        assert_eq!(press(Key::Left), (Some(0), 0));
        assert_eq!(press(Key::Right), (Some(0), 1));
        assert_eq!(press(Key::Right), (Some(p(1)), 1));
        assert_eq!(press(Key::Right), (Some(p(1)), 1));
        assert_eq!(press(Key::Left), (Some(0), 1));
        assert_eq!(press(Key::Left), (Some(0), 0));
        // While something is being asked, they pick the answer.
        a.key(Key::Delete, 5000);
        a.key(Key::Left, 5000);
        assert_eq!((a.focus, a.open.len()), (Some(Hit::ConfirmEnd), 0));
    }

    #[test]
    fn a_double_click_opens_and_closes() {
        let mut a = opened();
        a.track = Rect::new(0.0, 0.0, 10.0, 80.0);
        a.hits = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), Hit::Row(0)), (Rect::new(0.0, 10.0, 10.0, 10.0), Hit::Row(2))];
        a.mouse_down(5.0, 5.0, 9000);
        a.mouse_up(5.0, 5.0, 9050);
        a.double_click(5.0, 5.0, 9150);
        assert!(a.open.is_empty());
        a.double_click(5.0, 15.0, 9900);
        assert!(a.open.is_empty() && a.selected == Some(2), "one process, nothing to open");
    }

    #[test]
    fn a_right_click_offers_what_can_be_done() {
        let p = |i: u32| PART | i;
        let mut a = opened();
        a.track = Rect::new(0.0, 0.0, 10.0, 80.0);
        a.hits = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), Hit::Row(0)), (Rect::new(0.0, 10.0, 10.0, 10.0), Hit::Row(p(1))), (Rect::new(0.0, 20.0, 10.0, 10.0), Hit::List)];
        let says = |a: &App| a.acts.iter().map(|x| (x.1, x.2)).collect::<Vec<_>>();
        assert!(!a.context(Some((5.0, 25.0)), 0) && !a.context(None, 0), "nothing there, and nothing picked");
        assert!(a.context(Some((5.0, 5.0)), 9000));
        assert_eq!(says(&a), [("Open file location", true), ("Hide processes", true), ("End task", true)]);
        // The list holds still while it's open.
        a.feed(split([0.0, 0.0, 0.0, 50.0, 1.0, 2.0]), 20_000);
        assert_eq!((a.rows[0].id, a.held), (0, true));
        assert_eq!(a.activate(Hit::Item(0), 20_000), Some(Cmd::Folder(0)));
        // A process shares the file of its program, and ends alone.
        assert!(a.context(Some((5.0, 15.0)), 30_000));
        assert_eq!(says(&a), [("Open file location", true), ("End process", true)]);
        assert_eq!(a.activate(Hit::Item(0), 30_000), Some(Cmd::Folder(0)));
        a.context(None, 30_000);
        a.key(Key::Up, 30_000);
        assert_eq!((a.key(Key::Enter, 30_000), a.asking), (None, Some((p(1), 30_000))), "it still asks");

        // Windows won't say where this one is, and needs it.
        let mut s = split([1.0; 6]);
        s.tasks[2].locked = true;
        s.tasks[2].folders = "".into();
        a.feed(s, 40_000);
        a.selected = Some(2);
        assert!(a.context(None, 40_000));
        assert_eq!(says(&a), [("Open file location", false), ("End task", false)]);
        assert_eq!(a.activate(Hit::Item(1), 40_000), None);
        assert_eq!((a.menu, a.asking), (Some(Menu::Task), None), "a line that does nothing leaves it open");
        // It closes, and so does its menu.
        let mut s = split([1.0; 6]);
        s.tasks.remove(2);
        a.feed(s, 41_000);
        assert_eq!(a.menu, None);
    }

    #[test]
    fn what_happened_is_told_as_it_is() {
        let say = |admin: bool, r: EndResult| {
            let mut a = app(three(), Sort::Cpu);
            a.machine.admin = admin;
            a.end_finished(0, r, 0);
            (a.notice.unwrap().0, a.rows.len())
        };
        assert_eq!(say(false, EndResult::Ended(3)), ("Ended Alpha and its 3 processes.".into(), 2));
        assert_eq!(say(true, EndResult::Denied { ended: 0 }), ("Windows protects Alpha. It's still running.".into(), 3));
        assert_eq!(say(true, EndResult::Denied { ended: 2 }), ("Ended 2 of Alpha's processes. Windows protects the rest.".into(), 3));
        assert_eq!(say(false, EndResult::Denied { ended: 2 }), ("Ended 2 of Alpha's processes. The rest need admin rights.".into(), 3));
        assert_eq!(say(true, EndResult::Others { ended: 0 }), ("Alpha belongs to someone else who's signed in.".into(), 3));
        assert_eq!(say(false, EndResult::Slow), ("Windows is still closing Alpha.".into(), 3));
    }

    #[test]
    fn an_open_question_doesnt_hold_the_list_forever() {
        let mut a = app(three(), Sort::Cpu);
        a.activate(Hit::Row(1), 0);
        a.activate(Hit::End, 0);
        let flipped = || vec![task(0, 0.0, 1.0, 2.0), task(1, 5.0, 20.0, 1.0), task(2, 90.0, 5.0, 60.0)];
        a.feed(sample(flipped(), Some(1.0)), 3000);
        assert_eq!((order(&a)[0], a.held), (0, true));
        a.feed(sample(flipped(), Some(1.0)), 6000);
        assert_eq!((order(&a)[0], a.held, a.asking.map(|x| x.0)), (2, false, Some(1)));
    }

    #[test]
    fn only_a_pointer_that_slows_down_asks_a_chart() {
        let mut a = app(three(), Sort::Cpu);
        a.hits = vec![(Rect::new(0.0, 0.0, 400.0, 400.0), Hit::Chart)];
        let glide = |a: &mut App, from: f32, step: f32, ms: i32| {
            let mut any = false;
            for i in 0..ms / 8 {
                a.motion.now += 8.0;
                a.mouse_move(from + i as f32 * step, 200.0, 0);
                any |= a.scrubs(a.hover == Some(Hit::Chart));
            }
            any
        };
        assert!(!glide(&mut a, 0.0, 8.0, 400), "a pointer on its way somewhere else");
        assert!(glide(&mut a, 390.0, -0.5, 300), "one that looks around");
        assert!(glide(&mut a, 370.0, -8.0, 40), "and from then on at any speed");
        // Left there, it doesn't ask anymore, until it moves again.
        for (rest, asks) in [(9000.0, true), (2000.0, false), (60_000.0, false)] {
            a.motion.now += rest;
            assert_eq!(a.scrubs(true), asks);
        }
        assert!(glide(&mut a, 330.0, 0.5, 16));
        // The window can also move below it, which isn't a question at all.
        a.mouse_leave();
        assert!(!a.scrubs(false));
        a.moved_below(200.0, 200.0);
        assert_eq!((a.hover, a.pointer), (None, (200.0, 200.0)));
    }

    #[test]
    fn themes_take_turns() {
        let mut a = App::new(Machine::default());
        assert_eq!(a.spread(), (0, None));
        a.theme = 1;
        assert_eq!(a.spread(), (1, Some((0, 0.0))));
        a.motion.now = 150.0;
        a.theme = 2;
        let (now, from) = a.spread();
        assert!(now == 1 && from.is_some_and(|f| f.0 == 0 && f.1 > 0.4), "it finishes what it started");
        a.motion.now = 321.0;
        assert_eq!(a.spread(), (2, Some((1, 0.0))));
        a.motion.now = 700.0;
        assert_eq!(a.spread(), (2, None));
        a.motion.off = true;
        a.theme = 4;
        assert_eq!(a.spread(), (4, None));
    }

    #[test]
    fn tasks_that_look_equal_stay_put() {
        let mut a = app(vec![task(0, 1.26, 1.0, 0.0), task(1, 1.25, 1.0, 0.0)], Sort::Cpu);
        for i in 1..9 {
            // Heavier, but both say 1.3%.
            a.feed(sample(vec![task(0, 1.26, 1.0, 0.0), task(1, 1.34, 1.0, 0.0)], Some(1.0)), i * 1000);
            assert_eq!(order(&a), [0, 1]);
        }
        // Two readings with a visible lead are enough.
        for i in 9..14 {
            a.feed(sample(vec![task(0, 1.26, 1.0, 0.0), task(1, 1.42, 1.0, 0.0)], Some(1.0)), i * 1000);
        }
        assert_eq!(order(&a), [1, 0]);
    }

    #[test]
    fn a_task_in_question_is_in_view() {
        let mut a = app((0..4).map(|i| task(i, 9.0 - i as f32, 1.0, 1.0)).collect(), Sort::Cpu);
        a.visible = 2;
        a.key(Key::End, 0);
        a.wheel(-9, 0);
        assert_eq!((a.scroll, a.selected), (0, Some(3)));
        a.activate(Hit::End, 0);
        assert_eq!(a.scroll, 2);
    }

    #[test]
    fn charts_start_over_after_a_long_gap() {
        let mut a = app(three(), Sort::Cpu);
        for i in 1..20 {
            a.record(sample(vec![], Some(1.0)).vitals, i * 1000);
        }
        assert_eq!(a.history.len(), 20);
        a.record(sample(vec![], Some(1.0)).vitals, 19_000 + 3_600_000);
        assert_eq!(a.history.len(), 1);
    }

    #[test]
    fn order_holds_while_pointing_then_catches_up() {
        let mut a = app(three(), Sort::Cpu);
        a.mouse_move(5.0, 5.0, 1000);
        let flipped = || vec![task(0, 0.0, 1.0, 2.0), task(1, 90.0, 20.0, 1.0), task(2, 1.0, 5.0, 60.0)];
        a.feed(sample(flipped(), Some(1.0)), 2000);
        assert_eq!((order(&a), a.held), (vec![0, 1, 2], true));
        a.feed(sample(flipped(), Some(1.0)), 1000 + HOLD_MS);
        assert_eq!((order(&a)[0], a.held), (1, false));
        a.ctrl = true;
        a.feed(sample(three(), Some(1.0)), 9000);
        assert!(a.held, "holding Ctrl freezes the list, like in Task Manager");
    }

    #[test]
    fn ending_needs_a_second_step_and_skips_locked_tasks() {
        let mut t = three();
        t[1].locked = true;
        let mut a = app(t, Sort::Cpu);
        a.activate(Hit::End, 0);
        assert!(a.asking.is_none(), "nothing selected");
        a.activate(Hit::Row(1), 0);
        a.activate(Hit::End, 0);
        assert!(a.asking.is_none(), "locked");
        assert_eq!(a.activate(Hit::ConfirmEnd, 0), None, "nothing was asked");
        a.activate(Hit::Row(0), 0);
        assert_eq!(a.activate(Hit::End, 0), None);
        assert_eq!(a.activate(Hit::ConfirmEnd, 0), Some(Cmd::End(0)));
        a.end_finished(0, EndResult::Ended(1), 0);
        assert_eq!(order(&a), [1, 2]);
        assert!(a.selected.is_none());
    }

    #[test]
    fn moving_on_cancels_the_question() {
        let mut a = app(three(), Sort::Cpu);
        a.key(Key::Down, 0);
        a.key(Key::Delete, 0);
        assert_eq!((a.asking.map(|x| x.0), a.focus), (Some(0), Some(Hit::CancelEnd)));
        a.key(Key::Down, 0);
        // The next task must not be ended by the answer to the last question.
        assert_eq!(a.key(Key::Enter, 0), None);
        assert_eq!((a.selected, a.asking), (Some(1), None));
        a.key(Key::Delete, 0);
        assert_eq!(a.key(Key::Enter, 0), None, "Enter alone means Cancel");
        assert!(a.asking.is_none());
        a.key(Key::Delete, 0);
        a.key(Key::Left, 0);
        assert_eq!(a.key(Key::Enter, 0), Some(Cmd::End(1)));
    }

    #[test]
    fn a_double_click_only_asks() {
        let mut a = app(three(), Sort::Cpu);
        a.activate(Hit::Row(0), 0);
        a.hits.truncate(2);
        a.mouse_down(5.0, 15.0, 1000);
        assert_eq!(a.mouse_up(5.0, 15.0, 1010), None);
        assert!(a.asking.is_some());
        // Second half of the double-click lands on the buttons that appeared.
        a.hits.push((Rect::new(0.0, 0.0, 10.0, 30.0), Hit::ConfirmEnd));
        a.mouse_down(5.0, 15.0, 1100);
        assert_eq!(a.mouse_up(5.0, 15.0, 1110), None);
        assert!(a.asking.is_some(), "the question stays up");
        a.mouse_down(5.0, 15.0, 1500);
        assert_eq!(a.mouse_up(5.0, 15.0, 1510), Some(Cmd::End(0)));
    }

    #[test]
    fn menus_work_from_the_keyboard() {
        let mut a = app(three(), Sort::Cpu);
        a.activate(Hit::Open(Menu::Theme), 0);
        a.key(Key::Down, 0);
        a.key(Key::Down, 0);
        assert_eq!(a.key(Key::Enter, 0), Some(Cmd::Theme));
        assert_eq!((a.theme, a.menu), (2, None));
        a.activate(Hit::Open(Menu::Rate), 0);
        a.key(Key::End, 0);
        assert_eq!(a.key(Key::Enter, 0), Some(Cmd::Rate));
        assert_eq!(RATES[a.rate], 5000);
        a.activate(Hit::Open(Menu::Rate), 0);
        a.activate(Hit::Open(Menu::Rate), 0);
        assert_eq!(a.menu, None, "the button closes what it opened");
    }

    #[test]
    fn typing_a_name_finds_it() {
        let mut a = app(three(), Sort::Cpu);
        a.letter('c', 0);
        a.letter('H', 100);
        assert_eq!(a.selected, Some(2));
        a.letter('b', 2000);
        assert_eq!(a.selected, Some(1));
        // Nothing starts with that, so it's as if nobody had typed.
        for (c, want) in [('c', 2), ('h', 2), ('a', 2), ('x', 1)] {
            a.letter(c, 3500);
            assert_eq!(a.selected, Some(want), "{c}");
        }
        a.key(Key::Escape, 3500);
        a.letter('a', 3500);
        a.letter('z', 3500);
        assert_eq!(a.selected, None);
        assert_eq!(a.letter('2', 5000), Some(Cmd::Sort));
        assert_eq!(a.sort, Sort::Ram);
    }

    #[test]
    fn typing_goes_by_whole_words_and_files_too() {
        let mut t = vec![task(0, 9.0, 1.0, 1.0), task(1, 8.0, 1.0, 1.0), task(2, 7.0, 1.0, 1.0), task(3, 6.0, 1.0, 1.0)];
        for (t, (name, exe)) in t.iter_mut().zip([("Windows Explorer", "explorer.exe"), ("Garry's Mod", "gmod.exe"), ("Discord", "discord.exe"), ("Dota 2", "dota2.exe")]) {
            (t.name, t.exe) = (name.into(), exe.into());
        }
        let typed = |list: &[Task], s: &str| {
            let mut a = app(list.to_vec(), Sort::Cpu);
            s.chars().for_each(|c| drop(a.letter(c, 100)));
            a.selected
        };
        assert_eq!(typed(&t, "dota 2"), Some(3));
        assert_eq!(typed(&t[..3], "dota"), None, "not Win-do-ws");
        assert_eq!(typed(&t, "mod"), Some(1));
        assert_eq!(typed(&t, "s"), None, "the s in Garry's is no word");
        assert_eq!(typed(&t, "gmod"), Some(1));
        assert_eq!(typed(&t, "explorer"), Some(0));
        // The same letter again goes on to the next one.
        assert_eq!([1, 2, 3].map(|n| typed(&t, &"d".repeat(n))), [Some(2), Some(3), Some(2)]);
        let mut a = app(t.clone(), Sort::Cpu);
        let slowly: Vec<_> = (0..3).map(|i| {
            a.letter('d', i * 1500);
            a.selected
        }).collect();
        assert_eq!(slowly, [Some(2), Some(3), Some(2)]);

        // Its real name may only turn up while it's being typed.
        let mut a = app(t, Sort::Cpu);
        "zeb".chars().for_each(|c| drop(a.letter(c, 100)));
        assert_eq!(a.selected, None);
        a.set_name(2, "Zebra Tool".into(), None, 400);
        assert_eq!(a.selected, Some(2));
        a.set_name(1, "Zebra Too".into(), None, 500);
        assert_eq!(a.selected, Some(2), "already found one");
    }

    #[test]
    fn a_frozen_app_goes_first() {
        let mut a = app(three(), Sort::Cpu);
        let mut t = three();
        t[2].hung = true;
        a.feed(sample(t, Some(1.0)), 0);
        assert_eq!(order(&a), [2, 0, 1]);
        a.set_sort(Sort::Ram);
        assert_eq!(order(&a)[0], 2);
    }

    #[test]
    fn history_and_peaks_keep_up() {
        let mut a = App::new(Machine::default());
        for i in 0..HISTORY + 40 {
            let mut v = sample(vec![], Some(1.0)).vitals;
            v.cpu = i as f32;
            v.cpu_temp = Temp::Read(if i == 7 { 91.0 } else { 50.0 });
            a.record(v, i as u64);
        }
        assert_eq!((a.history.len(), a.history[0].cpu, a.peak.0), (HISTORY, 40.0, 91.0));
    }

    #[test]
    fn dragging_the_scrollbar_reaches_both_ends() {
        let mut a = app((0..4).map(|i| task(i, 1.0, 1.0, 1.0)).collect(), Sort::Cpu);
        a.visible = 2;
        a.track = Rect::new(20.0, 0.0, 10.0, 100.0);
        a.hits.push((a.track, Hit::Bar));
        a.mouse_down(25.0, 5.0, 0);
        a.mouse_move(25.0, 500.0, 0);
        assert_eq!(a.scroll, 2);
        a.mouse_move(25.0, -50.0, 0);
        assert_eq!(a.scroll, 0);
        a.mouse_up(25.0, -50.0, 0);
        a.mouse_move(25.0, 90.0, 0);
        assert_eq!(a.scroll, 0, "let go");
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(gigabytes(5 << 20), "0.0");
        assert_eq!(gigabytes(942 << 20), "0.9");
        assert_eq!(gigabytes(4710 << 20), "4.6");
        assert_eq!(own_use((0.034, 9 << 20)), "0.03% CPU and 9 MB");
        assert_eq!(amount(143 << 20), ("143".into(), "MB"));
        assert_eq!(amount(1000 << 20), ("1.0".into(), "GB"));
        assert_eq!(amount(3000), ("1".into(), "MB"));
        assert_eq!((rate_text(500), rate_text(2000)), ("0.5 s".into(), "2 s".into()));
    }

    #[test]
    fn the_layout_menu_asks_only_for_a_change() {
        let mut a = app(Vec::new(), Sort::Cpu);
        for (full, pick, want) in [(false, 1, Some(Cmd::Layout)), (true, 0, Some(Cmd::Layout)), (false, 0, None), (true, 1, None)] {
            a.full = full;
            a.activate(Hit::Open(Menu::Layout), 0);
            assert_eq!((a.menu, a.menu_at), (Some(Menu::Layout), full as usize));
            assert_eq!(a.activate(Hit::Item(pick), 0), want);
            assert_eq!(a.full, pick == 1);
            assert_eq!(a.menu, None);
        }
    }
}
