//! State and behaviour: what each button, timer and power change does.

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::desktop::{self, Picture, Wall};
use crate::model::{self, Align, Framing, Library, Pending, Playlist};
use crate::shared::{Document, Store};
use crate::shell::{self, Menu};
use crate::ui::{self, *};
use crate::util::*;
use crate::video::{self, Video};
use crate::{picture, power};

const DATA_FILE: &str = "frame-rust-lite.json";

/// Next to the exe (portable); in the user profile when that folder is read-only.
fn data_path() -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(DATA_FILE)));
    if let Some(path) = beside {
        let writable = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path.with_extension("lock"))
            .is_ok();
        let _ = std::fs::remove_file(path.with_extension("lock"));
        if writable {
            return path;
        }
    }
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join("frame-rust-lite");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(DATA_FILE)
}

fn load(path: &PathBuf) -> Library {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Library::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        // Keep an unreadable file instead of overwriting it.
        let _ = std::fs::rename(path, path.with_extension("json.bak"));
        Library::default()
    })
}

const FULL_IS_OPEN: &str = "frame-rust (la versión completa) está abierta y guardaría encima de este cambio.\nCerrala desde la bandeja del sistema y probá de nuevo.";
const UNREADABLE: &str = "No se puede leer el settings.json de frame-rust, así que no se modifica.";

/// Whether the full version's window process is running; it rewrites its settings from memory.
fn full_version_running() -> bool {
    // SAFETY: the handle is closed right away.
    unsafe {
        OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            w!("Local\\frame-rust-ui-single-instance-v1"),
        )
        .map(|h| {
            let _ = CloseHandle(h);
        })
        .is_ok()
    }
}

/// The settings file of the full version.
fn shared_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("frame-rust").join("settings.json")
}

/// A new playlist id in the shape frame-rust uses.
fn new_id() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("pl_{millis:x}_{:x}", std::process::id())
}

struct App {
    window: HWND,
    library: Library,
    path: PathBuf,
    dirty: bool,
    /// Playlist listed in the window.
    view: String,
    store: Store,
    unreadable: bool,
    walls: Vec<Wall>,
    /// Previous windows, kept until the new video shows its first frame.
    retiring: Vec<Wall>,
    video: Option<Video>,
    generation: usize,
    /// Path on screen, if any.
    showing: Option<String>,
    elapsed: u32,
    pauses: u32,
    failures: usize,
    ticks: u32,
    menu: Menu,
    /// The menu is written once at start, after the playlists have been read.
    menu_ready: bool,
}

impl App {
    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let temp = self.path.with_extension("tmp");
        if let Ok(text) = serde_json::to_string_pretty(&self.library)
            && std::fs::write(&temp, text).is_ok()
            && std::fs::rename(&temp, &self.path).is_ok()
        {
            self.dirty = false;
        }
    }

    fn paused(&self) -> bool {
        self.pauses != 0
    }

    fn len(&self) -> usize {
        self.library
            .playlist(&self.library.active)
            .map_or(0, |p| p.files.len())
    }

    /// Takes everything off the desktop.
    fn clear(&mut self) {
        self.video = None;
        self.generation += 1;
        desktop::destroy(&mut self.walls);
        desktop::destroy(&mut self.retiring);
        self.showing = None;
        trim_memory();
    }

    /// Shows the current file, skipping in `direction` over the ones that cannot be opened.
    fn show_current(&mut self, direction: isize) {
        self.elapsed = 0;
        self.dirty = true;
        if !self.library.playing {
            self.clear();
            self.refresh_controls();
            return;
        }
        for _ in 0..self.len() {
            let Some(path) = self.library.current().map(str::to_string) else {
                break;
            };
            let usable = if model::is_video(&path) {
                std::path::Path::new(&path).is_file()
            } else {
                picture::can_open(&path)
            };
            if usable {
                self.present(path);
                self.refresh_controls();
                return;
            }
            self.library.step(direction);
        }
        self.clear();
        self.refresh_controls();
    }

    fn present(&mut self, path: String) {
        let framing = self.library.framing_of(&path);
        self.video = None;
        self.generation += 1;
        if model::is_video(&path) {
            // A swap chain replaces whatever GDI drew, so videos always get new windows.
            desktop::destroy(&mut self.retiring);
            self.retiring = std::mem::take(&mut self.walls);
            self.walls = desktop::create(None);
            self.video = Some(video::start(
                &self.walls,
                video::Start {
                    path: path.clone(),
                    framing,
                    muted: self.library.muted,
                    paused: self.paused(),
                    generation: self.generation,
                },
            ));
        } else {
            let next = Picture {
                path: path.clone(),
                framing,
            };
            let after_video = self.showing.as_deref().is_none_or(model::is_video);
            if after_video || self.walls.is_empty() {
                let old = std::mem::take(&mut self.walls);
                self.walls = desktop::create(Some(&next));
                desktop::flush(&self.walls);
                let mut old = old;
                desktop::destroy(&mut old);
                desktop::destroy(&mut self.retiring);
            } else {
                for wall in &self.walls {
                    desktop::set_picture(wall, next.clone());
                }
            }
        }
        self.showing = Some(path);
    }

    fn step(&mut self, delta: isize) {
        if self.library.playlist(&self.library.active).is_none() {
            self.activate_view();
        }
        if !self.library.playing {
            self.library.playing = true;
        }
        self.failures = 0;
        self.library.step(delta);
        self.show_current(delta);
        self.select_shown();
    }

    /// Makes the listed playlist the one playing.
    fn activate_view(&mut self) {
        if self.library.active != self.view && self.library.playlist(&self.view).is_some() {
            self.library.active = self.view.clone();
            self.library.index = 0;
        }
    }

    fn play(&mut self) {
        let switching =
            self.library.active != self.view && self.library.playlist(&self.view).is_some();
        if switching || !self.library.playing {
            self.activate_view();
            self.library.playing = true;
            self.failures = 0;
            self.show_current(1);
            self.select_shown();
        }
    }

    fn stop(&mut self) {
        self.library.playing = false;
        self.show_current(1);
    }

    fn refresh_playlists(&mut self) {
        if self.library.playlist(&self.view).is_none() {
            self.view = self
                .library
                .playlists
                .first()
                .map_or_else(String::new, |p| p.id.clone());
        }
        let w = self.window;
        ui::fill_list(
            w,
            ID_PLAYLISTS,
            self.library.playlists.iter().map(|p| p.name.clone()),
        );
        if let Some(i) = self
            .library
            .playlists
            .iter()
            .position(|p| p.id == self.view)
        {
            ui::send(w, ID_PLAYLISTS, LB_SETCURSEL, i, 0);
        }
        self.refresh_files();
    }

    fn refresh_files(&self) {
        let files = self.library.playlist(&self.view).map(|p| &p.files);
        ui::fill_list(
            self.window,
            ID_FILES,
            files
                .into_iter()
                .flatten()
                .map(|f| model::file_name(f).to_string()),
        );
        self.select_shown();
        self.refresh_controls();
    }

    fn select_shown(&self) {
        if self.view == self.library.active && self.showing.is_some() {
            let w = self.window;
            ui::send(w, ID_FILES, LB_SETSEL, 0, -1);
            ui::send(w, ID_FILES, LB_SETSEL, 1, self.library.index as isize);
            ui::send(w, ID_FILES, LB_SETCARETINDEX, self.library.index, 0);
        }
        self.refresh_controls();
    }

    /// Files the framing controls act on: the selection, or else the one on screen.
    fn targets(&self) -> Vec<String> {
        let files = self.library.playlist(&self.view).map(|p| &p.files);
        let chosen: Vec<String> = ui::selected(self.window, ID_FILES)
            .into_iter()
            .filter_map(|i| files.and_then(|f| f.get(i).cloned()))
            .collect();
        if chosen.is_empty() {
            self.showing.iter().cloned().collect()
        } else {
            chosen
        }
    }

    fn refresh_controls(&self) {
        let w = self.window;
        let targets = self.targets();
        let framing = targets.first().map_or_else(
            || self.library.default_framing(),
            |p| self.library.framing_of(p),
        );
        let align = Align::ALL.iter().position(|&a| a == framing.align);
        ui::send(w, ID_ALIGN, CB_SETCURSEL, align.unwrap_or(0), 0);
        let mirror = usize::from(framing.flip_x) + 2 * usize::from(framing.flip_y);
        ui::send(w, ID_MIRROR, CB_SETCURSEL, mirror, 0);
        ui::set_slider(w, ID_X, framing.x);
        ui::set_slider(w, ID_Y, framing.y);
        ui::set_text(w, ID_X_VALUE, &format!("{}%", framing.x));
        ui::set_text(w, ID_Y_VALUE, &format!("{}%", framing.y));
        ui::set_check(w, ID_ALL, self.library.all_on);
        ui::set_check(w, ID_MUTE, self.library.muted);
        ui::set_check(w, ID_SHUFFLE, self.library.shuffle);
        ui::set_check(w, ID_MENU, self.library.context_menu);
        ui::set_check(w, ID_STARTUP, shell::starts_with_windows());
        // Not while it is being typed in.
        if !ui::has_focus(w, ID_TIMER) {
            self.show_timer();
        }
        let editable = self.library.all_on || !targets.is_empty();
        ui::enable(w, &[ID_ALIGN, ID_MIRROR, ID_X, ID_Y], editable);
        let has_list = self.library.playlist(&self.view).is_some();
        ui::enable(w, &[ID_RENAME, ID_DELETE, ID_REMOVE], has_list);

        let status = match (&self.showing, self.library.playlist(&self.library.active)) {
            _ if self.unreadable => UNREADABLE.to_string(),
            _ if !self.library.pending.is_empty() => {
                "frame-rust está abierta: cerrala para guardar lo agregado".to_string()
            }
            _ if self.paused() && self.library.playing => {
                "En pausa: ahorro de energía, pantalla apagada o sesión bloqueada".to_string()
            }
            (Some(path), Some(list)) => format!(
                "{} ({}/{}) · {}",
                model::file_name(path),
                self.library.index + 1,
                list.files.len(),
                list.name
            ),
            _ => "Detenido".to_string(),
        };
        ui::set_text(w, ID_STATUS, &status);
    }

    fn show_timer(&self) {
        let minutes = (self.library.timer_secs / 60).to_string();
        if ui::text_of(self.window, ID_TIMER) != minutes {
            ui::set_text(self.window, ID_TIMER, &minutes);
        }
    }

    /// Reads the framing controls and applies what changed to the targets.
    fn apply_framing(&mut self, id: u16) {
        let w = self.window;
        let targets = self.targets();
        let base = targets.first().map_or_else(
            || self.library.default_framing(),
            |p| self.library.framing_of(p),
        );
        let change = |mut f: Framing| {
            match id {
                ID_ALIGN => {
                    let i = ui::send(w, ID_ALIGN, CB_GETCURSEL, 0, 0).max(0) as usize;
                    f.align = Align::ALL[i.min(Align::ALL.len() - 1)];
                }
                ID_MIRROR => {
                    let i = ui::send(w, ID_MIRROR, CB_GETCURSEL, 0, 0).max(0);
                    f.flip_x = i & 1 != 0;
                    f.flip_y = i & 2 != 0;
                }
                ID_X => f.x = ui::slider_pos(w, ID_X),
                _ => f.y = ui::slider_pos(w, ID_Y),
            }
            f
        };
        if self.library.all_on {
            self.library.set_framing(&[], change(base));
        } else {
            // Each file keeps its other settings.
            for path in &targets {
                let next = change(self.library.framing_of(path));
                self.library.set_framing(std::slice::from_ref(path), next);
            }
        }
        self.dirty = true;
        self.redraw();
        ui::set_text(w, ID_X_VALUE, &format!("{}%", ui::slider_pos(w, ID_X)));
        ui::set_text(w, ID_Y_VALUE, &format!("{}%", ui::slider_pos(w, ID_Y)));
    }

    fn redraw(&self) {
        let Some(path) = &self.showing else { return };
        let framing = self.library.framing_of(path);
        match &self.video {
            Some(video) => video.framing(framing),
            None => {
                for wall in &self.walls {
                    desktop::set_picture(
                        wall,
                        Picture {
                            path: path.clone(),
                            framing,
                        },
                    );
                }
            }
        }
    }

    /// The playlists or the menu option changed: refresh the menu and the window.
    fn playlists_changed(&mut self) {
        self.dirty = true;
        self.menu.update(&mut self.library);
        self.refresh_playlists();
        self.save();
    }

    /// Takes a new version of the shared file and keeps the desktop in step with it.
    fn take(&mut self, document: &Document) {
        self.unreadable = false;
        self.take_framing(document);
        // Files that cannot be written yet are listed and shown all the same.
        let waiting = self.waiting();
        let playlists = if waiting.is_empty() {
            document.playlists()
        } else {
            let mut preview = document.clone();
            preview.apply(&waiting);
            preview.playlists()
        };
        // The full version saves often; most saves do not touch the playlists.
        if self.library.playlists == playlists {
            self.refresh_controls();
            return;
        }
        let menu_entries = |l: &[Playlist]| -> Vec<(String, String)> {
            l.iter().map(|p| (p.id.clone(), p.name.clone())).collect()
        };
        let menu_changed = menu_entries(&self.library.playlists) != menu_entries(&playlists);
        let before = self.showing.clone();
        self.library.set_playlists(playlists);
        if menu_changed && self.menu_ready {
            self.menu.update(&mut self.library);
        }
        self.dirty = true;
        self.refresh_playlists();
        if self.library.playing && self.library.current() != before.as_deref() {
            self.show_current(1);
            self.select_shown();
        }
    }

    fn take_framing(&mut self, document: &Document) {
        let before = (self.library.fixed, self.library.framing.clone());
        let y = self.library.default_framing().y;
        let (fixed, differences) = document.framing(y);
        self.library.adopt(fixed, differences);
        // frame-rust writes the framing of ALL into every file; take the copies out again.
        if document.has_repeats(y) && !full_version_running() {
            self.library.unsaved = true;
        }
        if before != (self.library.fixed, self.library.framing.clone()) {
            self.dirty = true;
            self.redraw();
        }
    }

    /// Writes framing changes, once the full version is closed.
    fn flush_framing(&mut self) {
        if !self.library.unsaved || self.unreadable || full_version_running() {
            return;
        }
        let library = &self.library;
        let written = self.store.edit(|document| {
            document.set_framing(library.default_framing(), library.all_on, &library.framing);
        });
        if let Some(document) = written {
            self.library.unsaved = false;
            self.dirty = true;
            self.take(&document);
        }
    }

    fn reload(&mut self) {
        match self.store.read() {
            Some(document) => self.take(&document),
            None => {
                self.unreadable = true;
                self.refresh_controls();
            }
        }
    }

    /// Writes a change to the shared file, or says why it cannot.
    fn edit(&mut self, change: impl FnOnce(&mut Document)) -> bool {
        if full_version_running() {
            ui::inform(self.window, FULL_IS_OPEN);
            self.refresh_playlists();
            return false;
        }
        self.flush_pending();
        match self.store.edit(change) {
            Some(document) => {
                self.take(&document);
                true
            }
            None => {
                ui::inform(self.window, UNREADABLE);
                false
            }
        }
    }

    /// Everything not yet in the shared file, including lists made by 3.4.0.7.
    fn waiting(&self) -> Vec<Pending> {
        let old = self.library.legacy.iter().map(|l| Pending {
            id: model::legacy_id(l.id.into()),
            name: l.name.clone(),
            files: l.files.clone(),
        });
        self.library.pending.iter().cloned().chain(old).collect()
    }

    /// Writes the files added while the full version was open, once it is closed.
    fn flush_pending(&mut self) {
        let waiting = self.waiting();
        if waiting.is_empty() || full_version_running() {
            return;
        }
        let mut moved = Vec::new();
        let written = self.store.edit(|document| moved = document.apply(&waiting));
        if let Some(document) = written {
            if let Some((_, to)) = moved.iter().find(|(from, _)| *from == self.library.active) {
                self.library.active = to.clone();
            }
            self.library.pending.clear();
            self.library.legacy.clear();
            self.dirty = true;
            self.take(&document);
            self.refresh_controls();
        }
    }

    /// Files chosen in Explorer. An empty `id` asks for a new playlist.
    fn add_files(&mut self, id: String, files: Vec<String>) {
        let new = id.is_empty();
        let (id, name) = if new {
            let names: Vec<&str> = self
                .library
                .playlists
                .iter()
                .map(|p| p.name.as_str())
                .chain(self.library.pending.iter().map(|p| p.name.as_str()))
                .collect();
            let name = (1..)
                .map(|n| format!("Lista {n}"))
                .find(|n| !names.contains(&n.as_str()))
                .unwrap_or_default();
            (new_id(), name)
        } else {
            let name = self
                .library
                .playlist(&id)
                .map_or_else(|| "Lista".to_string(), |p| p.name.clone());
            (id, name)
        };
        let was_empty = self.showing.is_none();
        self.library.pending.push(Pending {
            id: id.clone(),
            name: name.clone(),
            files,
        });
        self.dirty = true;
        self.view = id.clone();
        self.flush_pending();
        let waiting = !self.library.pending.is_empty();
        if waiting {
            self.reload();
            self.save();
        }
        self.refresh_playlists();
        if self.library.playing && self.library.active == id && was_empty && self.showing.is_none()
        {
            self.show_current(1);
        }
        if new {
            ui::show(self.window);
            // A list that is not written yet cannot be renamed.
            if !waiting {
                ui::prompt(self.window, "Nombre de la playlist", &name, Some(id));
            }
        }
    }

    fn command(&mut self, id: u16, code: u16, from_tray: bool) {
        let w = self.window;
        let code = u32::from(code);
        match id {
            ID_PLAYLISTS if code == LBN_SELCHANGE || code == LBN_DBLCLK => {
                let i = ui::send(w, ID_PLAYLISTS, LB_GETCURSEL, 0, 0);
                if let Some(p) = usize::try_from(i)
                    .ok()
                    .and_then(|i| self.library.playlists.get(i))
                {
                    self.view = p.id.clone();
                    if code == LBN_DBLCLK {
                        self.play();
                    } else {
                        self.refresh_files();
                    }
                }
            }
            ID_FILES if code == LBN_SELCHANGE => {
                // A single click shows the file: the desktop is the preview.
                if let [i] = ui::selected(w, ID_FILES)[..] {
                    self.activate_view();
                    self.library.index = i;
                    self.library.playing = true;
                    if self.library.current() != self.showing.as_deref() {
                        self.show_current(1);
                    }
                }
                self.refresh_controls();
            }
            ID_NEW => ui::prompt(w, "Nueva playlist", "", None),
            ID_RENAME => {
                if let Some(p) = self.library.playlist(&self.view) {
                    ui::prompt(w, "Renombrar playlist", &p.name, Some(p.id.clone()));
                }
            }
            ID_DELETE => {
                let id = self.view.clone();
                if let Some(name) = self.library.playlist(&id).map(|p| p.name.clone())
                    && ui::confirm(
                        w,
                        &format!(
                            "¿Borrar la playlist «{name}»?\nTambién se borra en frame-rust. Los archivos no se borran."
                        ),
                    )
                {
                    self.edit(|document| document.delete(&id));
                }
            }
            ID_REMOVE => {
                let id = self.view.clone();
                let Some(list) = self.library.playlist(&id) else {
                    return;
                };
                let stored: Vec<usize> = ui::selected(w, ID_FILES)
                    .into_iter()
                    .filter_map(|i| list.at.get(i).copied())
                    .collect();
                if !stored.is_empty() {
                    self.edit(|document| document.remove(&id, &stored));
                }
            }
            ID_PREV => self.step(-1),
            ID_NEXT => self.step(1),
            ID_PLAY => self.play(),
            ID_STOP => self.stop(),
            ID_MUTE => {
                self.library.muted = if from_tray {
                    !self.library.muted
                } else {
                    ui::checked(w, ID_MUTE)
                };
                if let Some(video) = &self.video {
                    video.mute(self.library.muted);
                }
                self.dirty = true;
                self.refresh_controls();
            }
            ID_SHUFFLE => {
                self.library.shuffle = ui::checked(w, ID_SHUFFLE);
                self.dirty = true;
            }
            ID_TIMER if code == EN_CHANGE => {
                if let Some(secs) = model::timer_from(&ui::text_of(w, ID_TIMER))
                    && secs != self.library.timer_secs
                {
                    self.library.timer_secs = secs;
                    self.elapsed = 0;
                    self.dirty = true;
                }
            }
            ID_TIMER if code == EN_KILLFOCUS => self.show_timer(),
            ID_STARTUP => shell::set_start_with_windows(ui::checked(w, ID_STARTUP)),
            ID_ALIGN | ID_MIRROR if code == CBN_SELCHANGE => self.apply_framing(id),
            ID_ALL => {
                let current = self
                    .targets()
                    .first()
                    .map(|p| self.library.framing_of(p))
                    .unwrap_or_default();
                self.library.set_all(ui::checked(w, ID_ALL), current);
                self.dirty = true;
                self.redraw();
                self.refresh_controls();
            }
            ID_MENU => {
                self.library.context_menu = ui::checked(w, ID_MENU);
                self.playlists_changed();
            }
            ID_OPEN => ui::show(w),
            _ => {}
        }
    }

    /// Returns false when the program must end.
    fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Command(ID_EXIT, _) | Event::Quit => return false,
            // Tray commands carry code 1; control notifications of those ids are BN_CLICKED (0).
            Event::Command(id, code) => {
                let from_tray = id == ID_MUTE && code == 1;
                self.command(id, code, from_tray);
            }
            Event::Slider => {
                let w = self.window;
                let shown = self
                    .targets()
                    .first()
                    .map(|p| self.library.framing_of(p))
                    .unwrap_or_default();
                if ui::slider_pos(w, ID_X) != shown.x {
                    self.apply_framing(ID_X);
                }
                if ui::slider_pos(w, ID_Y) != shown.y {
                    self.apply_framing(ID_Y);
                }
            }
            Event::Tick => self.tick(),
            Event::Pause(reason, on) => {
                let before = self.paused();
                if on {
                    self.pauses |= reason as u32;
                } else {
                    self.pauses &= !(reason as u32);
                }
                if before != self.paused() {
                    if let Some(video) = &self.video {
                        video.pause(self.paused());
                    }
                    self.refresh_controls();
                }
            }
            Event::ShellAdd(id, files) => self.add_files(id, files),
            Event::Named(Some(id), name) => {
                self.edit(|document| document.rename(&id, &name));
            }
            Event::Named(None, name) => {
                let id = new_id();
                let name = match name.trim() {
                    "" => "Lista".to_string(),
                    n => n.to_string(),
                };
                self.view = id.clone();
                self.edit(|document| document.create(&id, &name));
            }
            Event::Show => ui::show(self.window),
            Event::DesktopChanged => self.rebuild(),
            Event::ExplorerRestarted => {
                ui::add_tray(self.window);
                self.rebuild();
            }
            Event::VideoReady(generation) => {
                if generation == self.generation {
                    self.failures = 0;
                    desktop::destroy(&mut self.retiring);
                }
            }
            Event::VideoError(generation) => {
                // Skip a video that cannot play, without looping over a list of broken ones.
                if generation == self.generation {
                    self.failures += 1;
                    self.video = None;
                    if self.failures < self.len() {
                        self.library.step(1);
                        self.show_current(1);
                        self.select_shown();
                    } else {
                        self.clear();
                        ui::set_text(self.window, ID_STATUS, "No se pudo reproducir el video");
                    }
                }
            }
            Event::TrayMenu => ui::tray_menu(self.window, self.library.muted),
        }
        true
    }

    /// Monitors or Explorer changed: the wallpaper windows have to be made again.
    fn rebuild(&mut self) {
        self.video = None;
        desktop::destroy(&mut self.walls);
        desktop::destroy(&mut self.retiring);
        if let Some(path) = self.showing.take() {
            self.present(path);
        }
    }

    fn tick(&mut self) {
        self.save();
        self.flush_pending();
        self.flush_framing();
        // The full version saved its file.
        if self.store.changed() {
            self.reload();
        }
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks.is_multiple_of(5) {
            desktop::keep_behind_icons(&self.walls);
        }
        // Explorer may not have been ready when the windows were last made.
        if self.showing.is_some() && self.walls.is_empty() {
            self.rebuild();
        }
        let timer = self.library.timer_secs;
        if self.library.playing && !self.paused() && timer > 0 && self.len() > 1 {
            self.elapsed += 1;
            if self.elapsed >= timer {
                self.library.step(1);
                self.show_current(1);
                // A selection being built by hand is left alone.
                if self.view == self.library.active
                    && ui::selected(self.window, ID_FILES).len() <= 1
                {
                    self.select_shown();
                }
            }
        }
    }
}

/// Waits for an older copy to leave. `false` if the running one is this version or stays.
fn replace_other_version() -> bool {
    if !ui::close_other_version() {
        return false;
    }
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // SAFETY: the class name is static.
        if unsafe { FindWindowW(w!("FrameRustLiteMain"), None) }.is_err() {
            // Time for the process to finish.
            std::thread::sleep(std::time::Duration::from_millis(1500));
            return true;
        }
    }
    false
}

pub fn run() {
    let from_shell = std::env::args().any(|a| a.eq_ignore_ascii_case("-embedding"));
    // Started by Windows at sign-in: stay in the tray.
    let hidden = from_shell || std::env::args().any(|a| a == "--minimized");
    // SAFETY: process-wide initialisation before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Held until the process ends.
        let _mutex = CreateMutexW(None, false, w!("Local\\FrameRustLite"));
        if GetLastError() == ERROR_ALREADY_EXISTS && (from_shell || !replace_other_version()) {
            if !hidden && let Ok(other) = FindWindowW(w!("FrameRustLiteMain"), None) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(
                    Some(other),
                    WM_APP_SHOW,
                    Default::default(),
                    Default::default(),
                );
            }
            return;
        }
    }

    let path = data_path();
    let mut library = load(&path);
    // Versions before 3.4.0.10 allowed intervals in seconds.
    if library.timer_secs > 0 {
        library.timer_secs = library.timer_secs.max(60);
    }
    // The exe may have moved since the entry was written.
    if shell::starts_with_windows() {
        shell::set_start_with_windows(true);
    }
    desktop::register_class();
    let window = ui::create_main();
    set_main_window(window);
    ui::add_tray(window);
    let mut app = App {
        window,
        view: library.active.clone(),
        store: Store::new(shared_path()),
        unreadable: false,
        library,
        path,
        dirty: false,
        walls: Vec::new(),
        retiring: Vec::new(),
        video: None,
        generation: 0,
        showing: None,
        elapsed: 0,
        pauses: 0,
        failures: 0,
        ticks: 0,
        menu: Menu::default(),
        menu_ready: false,
    };
    // The playlists are read before anything is shown; `reload` must not start playback here.
    let playing = std::mem::take(&mut app.library.playing);
    app.flush_pending();
    app.reload();
    // Explorer may have started this process to use the menu, so it is registered even when
    // nothing changed.
    app.menu.update(&mut app.library);
    app.menu_ready = true;
    app.dirty = true;
    app.library.playing = playing;
    power::register(window);
    if app.library.playing {
        // Each start shows the wallpaper after the last one.
        if app.library.timer_secs > 0 {
            app.library.step(1);
        }
        app.show_current(1);
    }
    app.refresh_playlists();
    if !hidden {
        ui::show(window);
    }
    // SAFETY: standard message loop on the thread that owns the windows.
    unsafe {
        SetTimer(Some(window), 1, 1000, None);
        let mut message = MSG::default();
        'run: while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if !IsDialogMessageW(ui::dialog_for(window, &message), &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            while let Some(event) = pop() {
                if !app.handle(event) {
                    break 'run;
                }
            }
            let mut waiting = MSG::default();
            if !PeekMessageW(&mut waiting, None, 0, 0, PM_NOREMOVE).as_bool() {
                desktop::flush(&app.walls);
            }
        }
    }
    app.dirty = true;
    app.save();
    app.clear();
    ui::remove_tray(window);
}
