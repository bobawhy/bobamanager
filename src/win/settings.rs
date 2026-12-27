//! A few lines of text in `%APPDATA%\bobamanager\settings.txt`.

use crate::app::{Sort, RATES};
use crate::theme::THEMES;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub sort: Sort,
    /// Position in `RATES`.
    pub rate: usize,
    pub theme: usize,
    pub maximized: bool,
    /// The full layout, not the compact one.
    pub full: bool,
    /// Left, top, right and bottom of the window when it isn't maximized.
    pub place: Option<[i32; 4]>,
    pub on_top: bool,
    /// Open as admin, because the CPU temperature needs it.
    pub admin: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { sort: Sort::Combined, rate: 1, theme: 0, maximized: false, full: false, place: None, on_top: false, admin: false }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("bobamanager").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Settings {
        path().and_then(|p| std::fs::read(p).ok()).map_or(Settings::default(), |b| Settings::parse(&String::from_utf8_lossy(&b)))
    }

    /// Anything missing or odd falls back to its default.
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            match k {
                "sort" => s.sort = v.parse().ok().and_then(|i: usize| Sort::ALL.get(i).copied()).unwrap_or(s.sort),
                // Version 1.0 counted in seconds.
                "rate" => s.rate = v.parse().ok().and_then(|t: u32| RATES.iter().position(|&r| r == t.wrapping_mul(1000))).unwrap_or(s.rate),
                "every" => s.rate = v.parse().ok().and_then(|ms: u32| RATES.iter().position(|&r| r == ms)).unwrap_or(s.rate),
                "theme" => s.theme = THEMES.iter().position(|t| t.key == v).unwrap_or(s.theme),
                "maximized" => s.maximized = v == "1",
                "layout" => s.full = v == "full",
                "place" => {
                    let n: Option<Vec<i32>> = v.split(',').map(|n| n.trim().parse().ok()).collect();
                    s.place = n.and_then(|n| n.try_into().ok()).filter(|[l, t, r, b]: &[i32; 4]| {
                        let big = |a: i32, b: i32| (100..40_000).contains(&(b as i64 - a as i64));
                        big(*l, *r) && big(*t, *b)
                    });
                }
                "ontop" => s.on_top = v == "1",
                "admin" => s.admin = v == "1",
                _ => {}
            }
        }
        s
    }

    fn text(&self) -> String {
        let place = self.place.map_or(String::new(), |[l, t, r, b]| format!("place={l},{t},{r},{b}\n"));
        format!(
            "sort={}\nevery={}\ntheme={}\nlayout={}\nmaximized={}\n{place}ontop={}\nadmin={}\n",
            Sort::ALL.iter().position(|&s| s == self.sort).unwrap_or(3),
            RATES[self.rate],
            THEMES[self.theme].key,
            if self.full { "full" } else { "compact" },
            self.maximized as u8,
            self.on_top as u8,
            self.admin as u8,
        )
    }

    /// Writes a new file and swaps it in, so a crash or a power cut halfway
    /// can't leave a broken one behind.
    pub fn save(&self) {
        let Some(path) = path() else { return };
        let new = path.with_extension("new");
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        let write = || {
            use std::io::Write;
            let mut f = std::fs::File::create(&new)?;
            f.write_all(self.text().as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&new, &path)
        };
        let _: std::io::Result<()> = write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let s = Settings { sort: Sort::Gpu, rate: 3, theme: 4, maximized: true, full: true, place: Some([-1200, 40, -200, 800]), on_top: true, admin: true };
        assert_eq!(Settings::parse(&s.text()), s);
    }

    #[test]
    fn nonsense_falls_back_to_defaults() {
        let d = Settings::default();
        for t in ["", "sort=9\nevery=7\ntheme=Mocha\nplace=1,2,3", "place=0,0,99999999999,5", "=\n==\nsort", "place=5,5,5,5", "\0\u{fffd}"] {
            assert_eq!(Settings::parse(t), d, "{t:?}");
        }
        assert_eq!(Settings::parse("sort=0\r\nplace=0,0,900,700\r\n").place, Some([0, 0, 900, 700]));
    }
}
