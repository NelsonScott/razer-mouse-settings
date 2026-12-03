//! The window remembered between runs: one line "<width> <height> <more>"
//! (more: 1 = the More section is open) in
//! `window-size` under the app's data dir (inside the Flatpak that is
//! `~/.var/app/xyz.scottnelson.RazerMouseSettings/data/razer-mouse-settings/`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const MIN_WIDTH: i32 = 400;
pub const MIN_HEIGHT: i32 = 300;
pub const DEFAULT_WIDTH: i32 = 520;
/// Anything larger is a corrupt file, not a window.
const MAX_SIDE: i32 = 10_000;

pub fn file(dir: &Path) -> PathBuf {
    dir.join("window-size")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    pub width: i32,
    pub height: i32,
    /// The "More" section is open.
    pub more: bool,
}

/// "520 700 1" -> 520 x 700, More open. Sizes below the minimum are raised
/// to it; a file from before More ("520 700") reads as closed; garbage
/// gives None.
pub fn parse(text: &str) -> Option<Saved> {
    let mut it = text.split_whitespace().map(|t| t.parse::<i32>().ok());
    let (w, h) = (it.next()??, it.next()??);
    let more = match it.next() {
        None => false,
        Some(Some(0)) => false,
        Some(Some(1)) => true,
        Some(_) => return None,
    };
    if it.next().is_some() || w <= 0 || h <= 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    Some(Saved {
        width: w.max(MIN_WIDTH),
        height: h.max(MIN_HEIGHT),
        more,
    })
}

pub fn load(dir: &Path) -> Option<Saved> {
    parse(&fs::read_to_string(file(dir)).ok()?)
}

pub fn save(dir: &Path, s: Saved) -> io::Result<()> {
    if s.width <= 0 || s.height <= 0 {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let tmp = dir.join("window-size.tmp");
    fs::write(
        &tmp,
        format!("{} {} {}\n", s.width, s.height, u8::from(s.more)),
    )?;
    fs::rename(tmp, file(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(width: i32, height: i32, more: bool) -> Option<Saved> {
        Some(Saved {
            width,
            height,
            more,
        })
    }

    #[test]
    fn parses() {
        assert_eq!(parse("520 700\n"), saved(520, 700, false));
        assert_eq!(parse("520 700 1\n"), saved(520, 700, true));
        assert_eq!(parse("520 700 0"), saved(520, 700, false));
        assert_eq!(parse("  640   480 "), saved(640, 480, false));
        assert_eq!(parse("100 100 1"), saved(MIN_WIDTH, MIN_HEIGHT, true));
        for bad in [
            "",
            "520",
            "a b",
            "520 700 2",
            "520 700 1 1",
            "520 700 x",
            "-5 700",
            "0 700",
            "520 99999",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("mouse-ws-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), None);
        let s = Saved {
            width: 777,
            height: 555,
            more: true,
        };
        save(&dir, s).unwrap();
        assert_eq!(load(&dir), Some(s));
        save(&dir, Saved { width: 0, ..s }).unwrap(); // ignored
        assert_eq!(load(&dir), Some(s));
        fs::remove_dir_all(dir).unwrap();
    }
}
