//! Playlists, framing and placement. No Windows calls, so it is tested on any system.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "bmp", "webp"];
pub const VIDEO_EXTENSIONS: [&str; 1] = ["mp4"];
/// A week; 0 means the picture never changes by itself.
pub const MAX_MINUTES: u32 = 10_080;

/// The interval as typed, in seconds. `None` while there is nothing to read.
pub fn timer_from(minutes: &str) -> Option<u32> {
    let minutes: u32 = minutes.trim().parse().ok()?;
    Some(minutes.min(MAX_MINUTES) * 60)
}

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

/// One spelling per file: Windows ignores case and accepts both slashes.
pub fn key(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    #[serde(deserialize_with = "id_or_number")]
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
}

/// Files that 3.4.0.8 to 3.4.0.10 had not written to their list yet.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
}

fn numbered(n: u64) -> String {
    format!("pl_{n}")
}

/// 3.4.0.7 used numbers as ids.
fn id_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value.as_u64() {
        Some(n) => numbered(n),
        None => value.as_str().unwrap_or_default().to_string(),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub playlists: Vec<Playlist>,
    pub next_id: u32,
    #[serde(skip_serializing)]
    pub pending: Vec<Pending>,
    /// Playlist being shown, and the position inside it.
    #[serde(deserialize_with = "id_or_number")]
    pub active: String,
    pub index: usize,
    pub playing: bool,
    pub muted: bool,
    pub shuffle: bool,
    /// Random order of the positions of the active list, and the generator behind it.
    #[serde(skip)]
    order: Vec<usize>,
    #[serde(skip)]
    seed: u64,
    pub timer_secs: u32,
    /// Only the files that differ from `fixed`, by `shared::key`.
    pub framing: BTreeMap<String, Framing>,
    /// The framing of every other file.
    pub fixed: Framing,
    /// The ALL box: changes apply to `fixed` instead of to the selected files.
    pub all_on: bool,
    /// ALL as 3.4.0.9 and older kept it.
    #[serde(rename = "all", skip_serializing)]
    pub old_all: Option<Framing>,
    pub context_menu: bool,
    /// Menu classes written to the registry, to remove them later.
    pub menu_classes: Vec<u32>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            playlists: Vec::new(),
            next_id: 1,
            pending: Vec::new(),
            active: String::new(),
            index: 0,
            playing: false,
            muted: true,
            shuffle: false,
            order: Vec::new(),
            seed: 0,
            timer_secs: 300,
            framing: BTreeMap::new(),
            fixed: Framing::default(),
            all_on: false,
            old_all: None,
            context_menu: true,
            menu_classes: Vec::new(),
        }
    }
}

impl Library {
    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    pub fn create(&mut self, name: &str) -> String {
        let mut n = self.next_id.max(1);
        while self.playlist(&numbered(n.into())).is_some() {
            n += 1;
        }
        self.next_id = n + 1;
        let id = numbered(n.into());
        let name = match name.trim() {
            "" => (1..)
                .map(|i| format!("Lista {i}"))
                .find(|x| self.playlists.iter().all(|p| p.name != *x))
                .unwrap_or_default(),
            name => name.to_string(),
        };
        self.playlists.push(Playlist {
            id: id.clone(),
            name,
            files: Vec::new(),
        });
        id
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id)
            && !name.is_empty()
        {
            p.name = name.to_string();
        }
    }

    pub fn delete(&mut self, id: &str) {
        self.playlists.retain(|p| p.id != id);
    }

    /// Adds the supported files the list does not have yet.
    pub fn add(&mut self, id: &str, files: &[String]) {
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return;
        };
        let mut known: Vec<String> = p.files.iter().map(|f| key(f)).collect();
        for file in files {
            let k = key(file);
            if is_supported(file) && !known.contains(&k) {
                p.files.push(file.clone());
                known.push(k);
            }
        }
    }

    /// Removes by position, keeping the same file current if it stays.
    pub fn remove(&mut self, id: &str, positions: &[usize]) {
        let active = self.active == id;
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else {
            return;
        };
        let before = positions.iter().filter(|&&i| i < self.index).count();
        let mut i = 0;
        p.files.retain(|_| {
            i += 1;
            !positions.contains(&(i - 1))
        });
        if active {
            self.index = (self.index - before).min(p.files.len().saturating_sub(1));
        }
    }

    /// Brings a file written by an older version up to date.
    pub fn migrate(&mut self) {
        for waiting in std::mem::take(&mut self.pending) {
            let id = match self.playlist(&waiting.id) {
                Some(_) => waiting.id,
                None => self.create(&waiting.name),
            };
            self.add(&id, &waiting.files);
        }
        let old = std::mem::take(&mut self.framing);
        self.framing = old.into_iter().map(|(p, f)| (key(&p), f)).collect();
        if let Some(all) = self.old_all.take() {
            self.set_all(true, all);
        }
        // Unticking ALL used to copy its framing to every file.
        let mut listed = self.playlists.iter().flat_map(|p| &p.files);
        let first = listed
            .next()
            .and_then(|f| self.framing.get(&key(f)).copied());
        if let Some(shared) = first
            && self.playlists.iter().map(|p| p.files.len()).sum::<usize>() > 1
            && listed.all(|f| self.framing.get(&key(f)) == Some(&shared))
        {
            self.fixed = shared;
        }
        let fixed = self.fixed;
        self.framing.retain(|_, f| *f != fixed);
    }

    pub fn current(&self) -> Option<&str> {
        self.playlist(&self.active)?
            .files
            .get(self.index)
            .map(String::as_str)
    }

    /// Moves `delta` places, wrapping around; through a random order when shuffling.
    pub fn step(&mut self, delta: isize) {
        let len = self.playlist(&self.active).map_or(0, |p| p.files.len());
        if len == 0 {
            return;
        }
        let here = self.index.min(len - 1);
        if !self.shuffle {
            self.index = (here as isize + delta).rem_euclid(len as isize) as usize;
            return;
        }
        if self.order.len() != len {
            self.reshuffle(len);
        }
        let at = self.order.iter().position(|&i| i == here).unwrap_or(0);
        let next = at as isize + delta;
        if next >= len as isize {
            // A new round, which must not start with the file on screen.
            self.reshuffle(len);
            if len > 1 && self.order[0] == here {
                self.order.swap(0, len - 1);
            }
            self.index = self.order[0];
        } else {
            self.index = self.order[next.rem_euclid(len as isize) as usize];
        }
    }

    fn reshuffle(&mut self, len: usize) {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64)
                | 1;
        }
        self.order = (0..len).collect();
        for i in (1..len).rev() {
            // xorshift64
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            self.order.swap(i, (self.seed % (i as u64 + 1)) as usize);
        }
    }

    pub fn framing_of(&self, path: &str) -> Framing {
        let own = (!self.all_on)
            .then(|| self.framing.get(&key(path)))
            .flatten();
        own.copied().unwrap_or(self.fixed)
    }

    /// Stores `framing` for these files, or for everything while ALL is ticked. A file equal
    /// to the fixed framing is not stored.
    pub fn set_framing(&mut self, paths: &[String], framing: Framing) {
        if self.all_on {
            self.fixed = framing;
            self.framing.clear();
            return;
        }
        for p in paths {
            if framing == self.fixed {
                self.framing.remove(&key(p));
            } else {
                self.framing.insert(key(p), framing);
            }
        }
    }

    /// Ticking ALL makes `current` the fixed framing and drops every difference.
    pub fn set_all(&mut self, on: bool, current: Framing) {
        self.all_on = on;
        if on {
            self.set_framing(&[], current);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn one(files_: &[&str]) -> Library {
        let mut lib = Library::default();
        lib.active = lib.create("");
        let id = lib.active.clone();
        lib.add(&id, &files(files_));
        lib
    }

    #[test]
    fn playlists_are_created_filled_and_edited() {
        let mut lib = one(&["C:\\a.PNG", "c:/A.png", "b.txt", "b.mp4", "c.jpg"]);
        let id = lib.active.clone();
        assert_eq!(lib.playlists[0].files.len(), 3);
        assert_eq!(lib.playlists[0].name, "Lista 1");
        lib.index = 2;
        lib.remove(&id, &[0]);
        assert_eq!(lib.current(), Some("c.jpg"));
        lib.rename(&id, " Otra ");
        lib.rename(&id, " ");
        assert_eq!(lib.playlists[0].name, "Otra");
        lib.delete(&id);
        assert!(lib.playlists.is_empty());
        assert_ne!(lib.create(""), id);
    }

    #[test]
    fn a_saved_file_reads_back() {
        let lib = one(&["a.png"]);
        let text = serde_json::to_string(&lib).unwrap();
        let back: Library = serde_json::from_str(&text).unwrap();
        assert_eq!(back.current(), Some("a.png"));
    }

    #[test]
    fn step_wraps_both_ways() {
        let mut lib = one(&["a.png", "b.png"]);
        lib.step(-1);
        assert_eq!(lib.index, 1);
        lib.step(1);
        assert_eq!(lib.index, 0);
    }

    #[test]
    fn shuffle_shows_every_file_once_per_round() {
        let names = ["a.png", "b.png", "c.png", "d.png", "e.png", "f.png"];
        let mut lib = one(&names);
        lib.shuffle = true;
        let mut seen = vec![lib.index];
        for _ in 1..names.len() {
            lib.step(1);
            seen.push(lib.index);
        }
        // The round that was under way may repeat the start; any full round may not.
        for _ in 0..3 {
            let mut round = Vec::new();
            for _ in 0..names.len() {
                let before = lib.index;
                lib.step(1);
                assert_ne!(lib.index, before);
                round.push(lib.index);
            }
            assert!(round.iter().all(|&i| i < names.len()));
        }
        let before = lib.index;
        lib.step(1);
        lib.step(-1);
        assert!(lib.index < names.len() && before < names.len());
    }

    #[test]
    fn reads_the_files_of_older_versions() {
        let old = r#"{"playlists":[{"id":1,"name":"x","files":["A.png"]}],"active":1,"next_id":2,
            "all":{"flip_y":true},"pending":[{"id":"pl_zz","name":"y","files":["b.png"]}]}"#;
        let mut lib: Library = serde_json::from_str(old).unwrap();
        lib.migrate();
        assert_eq!(lib.current(), Some("A.png"));
        assert_eq!(lib.playlists.len(), 2);
        assert!(lib.all_on && lib.fixed.flip_y && lib.framing.is_empty());
    }

    #[test]
    fn copies_left_by_all_become_the_fixed_framing() {
        let old = r#"{"playlists":[{"id":1,"name":"x","files":["A.png","b.png"]}],
            "framing":{"A.png":{"flip_x":true},"b.png":{"flip_x":true}}}"#;
        let mut lib: Library = serde_json::from_str(old).unwrap();
        lib.migrate();
        assert!(lib.fixed.flip_x && lib.framing.is_empty());
    }

    #[test]
    fn only_the_differences_from_all_are_kept() {
        let mut lib = one(&["a.png", "b.png"]);
        let mirrored = Framing {
            flip_x: true,
            ..Framing::default()
        };
        lib.set_all(true, mirrored);
        assert!(lib.framing.is_empty());
        lib.set_all(false, mirrored);
        assert!(lib.framing.is_empty());
        lib.set_framing(&files(&["A.png"]), Framing::default());
        assert_eq!(lib.framing.len(), 1);
        assert_eq!(lib.framing_of("a.png"), Framing::default());
        assert_eq!(lib.framing_of("b.png"), mirrored);
        lib.set_framing(&files(&["a.png"]), mirrored);
        assert!(lib.framing.is_empty());
    }

    #[test]
    fn the_interval_is_typed_in_minutes() {
        assert_eq!(timer_from("15"), Some(900));
        assert_eq!(timer_from("0"), Some(0));
        assert_eq!(timer_from("99999"), Some(MAX_MINUTES * 60));
        assert_eq!(timer_from(""), None);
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
