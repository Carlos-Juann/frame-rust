//! Playlists, framing and placement. No Windows calls, so it is tested on any system.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "bmp", "webp"];
pub const VIDEO_EXTENSIONS: [&str; 1] = ["mp4"];
/// Timer choices in seconds; 0 means never.
pub const TIMER_CHOICES: [u32; 9] = [0, 10, 30, 60, 300, 900, 1800, 3600, 86400];

fn extension_in(path: &str, list: &[&str]) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, e)| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn is_video(path: &str) -> bool {
    extension_in(path, &VIDEO_EXTENSIONS)
}

pub fn is_supported(path: &str) -> bool {
    is_video(path) || extension_in(path, &IMAGE_EXTENSIONS)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    #[default]
    Cover,
    Contain,
    Stretch,
    Center,
    BestFit,
}

impl Align {
    pub const ALL: [Self; 5] = [
        Self::Cover,
        Self::Contain,
        Self::Stretch,
        Self::Center,
        Self::BestFit,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Framing {
    pub align: Align,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Horizontal and vertical position, 0..=100.
    pub x: u8,
    pub y: u8,
}

impl Default for Framing {
    fn default() -> Self {
        Self {
            align: Align::Cover,
            flip_x: false,
            flip_y: false,
            x: 50,
            y: 50,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Where a `iw` x `ih` picture lands on a `sw` x `sh` screen. The result may stick out of the
/// screen (Cover, Center); the position then pans it, and otherwise moves it inside the bars.
pub fn place(iw: u32, ih: u32, sw: u32, sh: u32, framing: Framing) -> Rect {
    let (iw, ih) = (f64::from(iw.max(1)), f64::from(ih.max(1)));
    let (sw, sh) = (f64::from(sw), f64::from(sh));
    let (rx, ry) = (sw / iw, sh / ih);
    let (w, h) = match framing.align {
        Align::Cover => (iw * rx.max(ry), ih * rx.max(ry)),
        Align::Contain => (iw * rx.min(ry), ih * rx.min(ry)),
        Align::Stretch => (sw, sh),
        Align::Center => (iw, ih),
        Align::BestFit => {
            let s = rx.min(ry).min(1.0);
            (iw * s, ih * s)
        }
    };
    let (w, h) = (w.round().max(1.0), h.round().max(1.0));
    let x = ((sw - w) * f64::from(framing.x.min(100)) / 100.0).round();
    let y = ((sh - h) * f64::from(framing.y.min(100)) / 100.0).round();
    Rect {
        x: x as i32,
        y: y as i32,
        w: w as i32,
        h: h as i32,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub id: u32,
    pub name: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub playlists: Vec<Playlist>,
    pub next_id: u32,
    /// Playlist being shown, and the position inside it.
    pub active: u32,
    pub index: usize,
    pub playing: bool,
    pub muted: bool,
    pub timer_secs: u32,
    pub framing: BTreeMap<String, Framing>,
    /// Set while the ALL box is ticked: one framing for every file.
    pub all: Option<Framing>,
    pub context_menu: bool,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            playlists: Vec::new(),
            next_id: 1,
            active: 0,
            index: 0,
            playing: false,
            muted: true,
            timer_secs: 300,
            framing: BTreeMap::new(),
            all: None,
            context_menu: true,
        }
    }
}

impl Library {
    pub fn playlist(&self, id: u32) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    fn playlist_mut(&mut self, id: u32) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    /// Creates a playlist and returns its id. A blank name gets a numbered one.
    pub fn create(&mut self, name: &str) -> u32 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let name = match name.trim() {
            "" => format!("Lista {id}"),
            n => n.to_string(),
        };
        self.playlists.push(Playlist {
            id,
            name,
            files: Vec::new(),
        });
        id
    }

    pub fn rename(&mut self, id: u32, name: &str) {
        let name = name.trim();
        if !name.is_empty()
            && let Some(p) = self.playlist_mut(id)
        {
            p.name = name.to_string();
        }
    }

    pub fn delete(&mut self, id: u32) {
        self.playlists.retain(|p| p.id != id);
        if self.active == id {
            self.active = 0;
            self.index = 0;
            self.playing = false;
        }
    }

    /// Adds the supported files that are not in the list yet; returns how many went in.
    pub fn add(&mut self, id: u32, files: &[String]) -> usize {
        let Some(p) = self.playlist_mut(id) else {
            return 0;
        };
        let mut added = 0;
        for f in files {
            let lower = f.to_lowercase();
            if is_supported(f) && !p.files.iter().any(|x| x.to_lowercase() == lower) {
                p.files.push(f.clone());
                added += 1;
            }
        }
        added
    }

    /// Removes entries by position. The file shown stays current if it survives.
    pub fn remove(&mut self, id: u32, positions: &[usize]) {
        let index = self.index;
        let active = self.active == id;
        let Some(p) = self.playlist_mut(id) else {
            return;
        };
        let mut i = 0;
        p.files.retain(|_| {
            let keep = !positions.contains(&i);
            i += 1;
            keep
        });
        if active {
            let before = positions.iter().filter(|&&x| x < index).count();
            let len = p.files.len();
            self.index = index.saturating_sub(before).min(len.saturating_sub(1));
        }
    }

    pub fn current(&self) -> Option<&str> {
        self.playlist(self.active)?
            .files
            .get(self.index)
            .map(String::as_str)
    }

    /// Moves `delta` places, wrapping around.
    pub fn step(&mut self, delta: isize) {
        let len = self.playlist(self.active).map_or(0, |p| p.files.len());
        if len > 0 {
            let pos = (self.index.min(len - 1) as isize + delta).rem_euclid(len as isize);
            self.index = pos as usize;
        }
    }

    pub fn framing_of(&self, path: &str) -> Framing {
        self.all
            .or_else(|| self.framing.get(path).copied())
            .unwrap_or_default()
    }

    /// Stores `framing` for these files, or for everything while ALL is ticked.
    pub fn set_framing(&mut self, paths: &[String], framing: Framing) {
        if self.all.is_some() {
            self.all = Some(framing);
        } else {
            for p in paths {
                self.framing.insert(p.clone(), framing);
            }
        }
    }

    /// Ticking ALL replaces what each file had saved; unticking leaves every listed file with it.
    pub fn set_all(&mut self, on: bool, current: Framing) {
        if on {
            self.framing.clear();
            self.all = Some(current);
        } else if let Some(shared) = self.all.take() {
            for p in &self.playlists {
                for f in &p.files {
                    self.framing.insert(f.clone(), shared);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn add_skips_duplicates_and_unsupported_files() {
        let mut lib = Library::default();
        let id = lib.create("  ");
        assert_eq!(lib.playlist(id).unwrap().name, "Lista 1");
        let n = lib.add(
            id,
            &files(&["C:\\a.JPG", "c:\\A.jpg", "b.mp4", "c.txt", "d"]),
        );
        assert_eq!(n, 2);
    }

    #[test]
    fn removing_keeps_the_file_shown() {
        let mut lib = Library::default();
        let id = lib.create("x");
        lib.add(id, &files(&["a.png", "b.png", "c.png"]));
        lib.active = id;
        lib.index = 2;
        lib.remove(id, &[0]);
        assert_eq!(lib.current(), Some("c.png"));
        lib.remove(id, &[1]);
        assert_eq!(lib.current(), Some("b.png"));
        lib.remove(id, &[0]);
        assert_eq!(lib.current(), None);
    }

    #[test]
    fn step_wraps_both_ways_and_delete_stops() {
        let mut lib = Library::default();
        let id = lib.create("x");
        lib.add(id, &files(&["a.png", "b.png"]));
        lib.active = id;
        lib.playing = true;
        lib.step(-1);
        assert_eq!(lib.index, 1);
        lib.step(1);
        assert_eq!(lib.index, 0);
        lib.delete(id);
        assert!(!lib.playing);
        assert_eq!(lib.create("y"), id + 1);
    }

    #[test]
    fn all_replaces_saved_framing_and_stays_after_unticking() {
        let mut lib = Library::default();
        let id = lib.create("x");
        lib.add(id, &files(&["a.png", "b.png"]));
        let mirrored = Framing {
            flip_x: true,
            ..Framing::default()
        };
        lib.set_framing(&files(&["a.png"]), mirrored);
        lib.set_all(true, Framing::default());
        assert_eq!(lib.framing_of("a.png"), Framing::default());
        lib.set_framing(&[], mirrored);
        assert_eq!(lib.framing_of("new.png"), mirrored);
        lib.set_all(false, mirrored);
        assert_eq!(lib.framing_of("b.png"), mirrored);
        assert_eq!(lib.framing_of("new.png"), Framing::default());
    }

    #[test]
    fn placement() {
        let f = |align, x, y| Framing {
            align,
            x,
            y,
            ..Framing::default()
        };
        let r = |x, y, w, h| Rect { x, y, w, h };
        let at = |iw, ih, fr| place(iw, ih, 1920, 1080, fr);
        assert_eq!(at(1000, 1000, f(Align::Cover, 50, 0)), r(0, 0, 1920, 1920));
        assert_eq!(
            at(1000, 1000, f(Align::Cover, 50, 100)),
            r(0, -840, 1920, 1920)
        );
        assert_eq!(
            at(1000, 1000, f(Align::Contain, 0, 50)),
            r(0, 0, 1080, 1080)
        );
        assert_eq!(
            at(1000, 1000, f(Align::Contain, 100, 50)),
            r(840, 0, 1080, 1080)
        );
        assert_eq!(at(10, 10, f(Align::Stretch, 0, 0)), r(0, 0, 1920, 1080));
        assert_eq!(at(20, 10, f(Align::Center, 50, 50)), r(950, 535, 20, 10));
        assert_eq!(at(20, 10, f(Align::BestFit, 50, 50)), r(950, 535, 20, 10));
        assert_eq!(
            at(3840, 2160, f(Align::BestFit, 50, 50)),
            r(0, 0, 1920, 1080)
        );
    }
}
