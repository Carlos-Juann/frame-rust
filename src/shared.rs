//! The playlists live in the full frame-rust's `settings.json`. Only the fields below are
//! touched; everything else in that file is written back as it was read.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

use crate::model::{self, Align, Framing, Pending, Playlist};

/// How frame-rust writes paths in playlists: forward slashes, ASCII lower case.
pub fn key(path: &str) -> String {
    path.trim()
        .trim_end_matches(['\\', '/'])
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// The path with the names as they are on disk, or else as stored.
fn on_disk(stored: &str) -> String {
    let native = if cfg!(windows) {
        stored.replace('/', "\\")
    } else {
        stored.to_string()
    };
    let Ok(real) = fs::canonicalize(&native) else {
        return native;
    };
    let real = real.to_string_lossy();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    // A mapped drive or a link resolves elsewhere; keep what the user knows.
    if key(real) == key(&native) {
        real.to_string()
    } else {
        native
    }
}

/// The picture or video an entry stands for. An entry is a file, or a wallpaper folder whose
/// `project.json` names it. `None` for the kinds only the full version can show.
pub fn media_of(item: &str) -> Option<String> {
    let path = on_disk(item);
    if Path::new(&path).is_dir() {
        let text = fs::read_to_string(Path::new(&path).join("project.json")).ok()?;
        let project: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let file = Path::new(&path).join(project.get("file")?.as_str()?);
        let file = file.to_string_lossy().into_owned();
        (model::is_supported(&file) && Path::new(&file).is_file()).then_some(file)
    } else {
        model::is_supported(&path).then_some(path)
    }
}

fn list<'a>(root: &'a mut Map<String, Value>, name: &str) -> &'a mut Vec<Value> {
    let value = root.entry(name).or_insert_with(|| json!([]));
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("just made an array")
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

const ALIGNMENTS: [(Align, &str); 5] = [
    (Align::Cover, "cover"),
    (Align::Contain, "contain"),
    (Align::Stretch, "stretch"),
    (Align::Center, "center"),
    (Align::BestFit, "best_fit"),
];

/// Framing as stored, both for all files and for one. `y` is used when it has no vertical
/// position of its own.
fn framing_in(value: &Value, y: u8) -> Framing {
    let flag = |name| value.get(name).and_then(Value::as_bool).unwrap_or(false);
    let at = |name, or: u8| {
        value
            .get(name)
            .and_then(Value::as_f64)
            .map_or(or, |v| (v * 100.0).round().clamp(0.0, 100.0) as u8)
    };
    let name = text(value, "alignment");
    Framing {
        align: ALIGNMENTS
            .iter()
            .find(|(_, n)| *n == name)
            .map_or(Align::Cover, |(a, _)| *a),
        flip_x: flag("flip_x"),
        flip_y: flag("flip_y"),
        x: at("position_x", 50),
        y: at("position_y", y),
    }
}

fn put_framing(into: &mut Map<String, Value>, framing: Framing) {
    let name = ALIGNMENTS
        .iter()
        .find(|(a, _)| *a == framing.align)
        .map_or("cover", |(_, n)| n);
    into.insert("alignment".into(), name.into());
    into.insert("flip_x".into(), framing.flip_x.into());
    into.insert("flip_y".into(), framing.flip_y.into());
    into.insert("position_x".into(), (f64::from(framing.x) / 100.0).into());
    into.insert("position_y".into(), (f64::from(framing.y) / 100.0).into());
}

/// Whether an entry holds nothing besides framing: no speed, colour or stop setting.
fn only_framing(entry: &Map<String, Value>) -> bool {
    entry.iter().all(|(name, value)| match name.as_str() {
        "alignment" | "flip_x" | "flip_y" | "position_x" | "position_y" => true,
        "playback_speed" | "saturation" | "brightness" | "contrast" | "gamma" => {
            value.as_f64() == Some(1.0)
        }
        "hue" => value.as_f64() == Some(0.0),
        "stop_after" => value.is_null(),
        _ => false,
    })
}

/// The parsed file.
#[derive(Clone, Default)]
pub struct Document {
    root: Map<String, Value>,
}

impl Document {
    pub fn parse(content: &str) -> Option<Self> {
        let content = content.trim_start_matches('\u{feff}');
        serde_json::from_str(content).ok().map(|root| Self { root })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.root).unwrap_or_default()
    }

    fn entries(&self) -> impl Iterator<Item = &Value> {
        self.root
            .get("playlists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    }

    /// The framing for all files, if set, and the files that differ from it.
    pub fn framing(&self, y: u8) -> (Option<Framing>, BTreeMap<String, Framing>) {
        let fixed = self
            .root
            .get("framing_for_all")
            .filter(|v| v.is_object())
            .map(|v| framing_in(v, y));
        let base = fixed.unwrap_or_default();
        let differences = self
            .root
            .get("wallpaper_display")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(path, entry)| (key(path), framing_in(entry, 50)))
            .filter(|(_, framing)| *framing != base)
            .collect();
        (fixed, differences)
    }

    /// Whether some per-file entry only repeats the framing for all.
    pub fn has_repeats(&self, y: u8) -> bool {
        let base = self.framing(y).0.unwrap_or_default();
        self.root
            .get("wallpaper_display")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .any(|(_, e)| e.as_object().is_some_and(only_framing) && framing_in(e, 50) == base)
    }

    /// Writes the framing for all and keeps per-file entries only for what differs from it.
    /// Speed, colour and stop settings of a file are kept.
    pub fn set_framing(
        &mut self,
        fixed: Framing,
        all_on: bool,
        differences: &BTreeMap<String, Framing>,
    ) {
        // Writing it turns ALL on in frame-rust, so not for an untouched default.
        if all_on || fixed != Framing::default() || self.root.contains_key("framing_for_all") {
            let mut value = Map::new();
            put_framing(&mut value, fixed);
            self.root.insert("framing_for_all".into(), value.into());
        }
        let display = self
            .root
            .entry("wallpaper_display")
            .or_insert_with(|| json!({}));
        if !display.is_object() {
            *display = json!({});
        }
        let display = display.as_object_mut().expect("just made an object");
        let mut missing = differences.clone();
        display.retain(|path, entry| {
            let Some(entry) = entry.as_object_mut() else {
                return false;
            };
            let own = missing.remove(&key(path));
            put_framing(entry, own.unwrap_or(fixed));
            own.is_some() || !only_framing(entry)
        });
        for (path, framing) in missing {
            let mut entry = Map::new();
            put_framing(&mut entry, framing);
            display.insert(path, entry.into());
        }
    }

    /// The playlists as this program shows them.
    pub fn playlists(&self) -> Vec<Playlist> {
        self.entries()
            .filter(|p| !text(p, "id").is_empty())
            .map(|p| {
                let items = p.get("items").and_then(Value::as_array);
                let (at, files) = items
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(i, v)| Some((i, media_of(v.as_str()?)?)))
                    .unzip();
                Playlist {
                    id: text(p, "id").to_string(),
                    name: text(p, "name").to_string(),
                    files,
                    at,
                }
            })
            .collect()
    }

    fn find(&mut self, id: &str) -> Option<&mut Map<String, Value>> {
        list(&mut self.root, "playlists")
            .iter_mut()
            .find(|p| text(p, "id") == id)?
            .as_object_mut()
    }

    pub fn has_name(&self, name: &str) -> Option<String> {
        self.entries()
            .find(|p| text(p, "name") == name)
            .map(|p| text(p, "id").to_string())
    }

    pub fn create(&mut self, id: &str, name: &str) {
        list(&mut self.root, "playlists").push(json!({ "id": id, "name": name, "items": [] }));
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        let name = name.trim();
        // frame-rust drops lists without a name.
        if !name.is_empty()
            && let Some(p) = self.find(id)
        {
            p.insert("name".into(), name.into());
        }
    }

    pub fn delete(&mut self, id: &str) {
        list(&mut self.root, "playlists").retain(|p| text(p, "id") != id);
    }

    /// Removes entries by their position in the stored list.
    pub fn remove(&mut self, id: &str, positions: &[usize]) {
        let Some(p) = self.find(id) else { return };
        let mut i = 0;
        list(p, "items").retain(|_| {
            i += 1;
            !positions.contains(&(i - 1))
        });
    }

    /// Adds the waiting files, creating their lists if needed. Returns the id each one ended
    /// up in: a new list whose name is taken joins the existing one.
    pub fn apply(&mut self, waiting: &[Pending]) -> Vec<(String, String)> {
        waiting
            .iter()
            .map(|p| {
                let exists = self.entries().any(|x| text(x, "id") == p.id);
                let id = match self.has_name(&p.name) {
                    Some(id) if !exists => id,
                    _ => p.id.clone(),
                };
                if !exists && id == p.id {
                    self.create(&id, &p.name);
                }
                self.add(&id, &p.files);
                (p.id.clone(), id)
            })
            .collect()
    }

    /// Adds the supported files the list does not have. frame-rust only shows entries that are
    /// in its library, so files outside its linked folders are also listed as imported.
    pub fn add(&mut self, id: &str, files: &[String]) {
        let shown: Vec<String> = self
            .playlists()
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| p.files.iter().map(|f| key(f)).collect())
            .unwrap_or_default();
        let Some(p) = self.find(id) else { return };
        let items = list(p, "items");
        let mut known: Vec<String> = items.iter().filter_map(Value::as_str).map(key).collect();
        let mut added = Vec::new();
        for file in files {
            let k = key(file);
            if model::is_supported(file) && !known.contains(&k) && !shown.contains(&k) {
                items.push(k.clone().into());
                known.push(k);
                added.push(file);
            }
        }
        self.register(&added);
    }

    fn register(&mut self, files: &[&String]) {
        let linked: Vec<String> = list(&mut self.root, "extra_library_dirs")
            .iter()
            .filter_map(Value::as_str)
            .map(key)
            .collect();
        let imported = list(&mut self.root, "imported_wallpapers");
        for file in files {
            let k = key(file);
            // frame-rust reads a linked folder and one level of subfolders.
            let mut parents = k.rmatch_indices('/').take(2).map(|(i, _)| &k[..i]);
            let listed = imported
                .iter()
                .filter_map(Value::as_str)
                .any(|i| key(i) == k);
            if !listed && !parents.any(|p| linked.iter().any(|l| l == p)) {
                imported.push(file.as_str().into());
            }
        }
        // Adding a file again brings it back if it was hidden from the library.
        let added: Vec<String> = files.iter().map(|f| key(f)).collect();
        list(&mut self.root, "hidden_wallpapers")
            .retain(|h| !h.as_str().is_some_and(|h| added.contains(&key(h))));
    }
}

/// The shared file on disk.
pub struct Store {
    pub path: PathBuf,
    seen: Option<(SystemTime, u64)>,
    backed_up: bool,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            seen: None,
            backed_up: false,
        }
    }

    fn stamp(&self) -> Option<(SystemTime, u64)> {
        let data = fs::metadata(&self.path).ok()?;
        Some((data.modified().ok()?, data.len()))
    }

    pub fn changed(&self) -> bool {
        self.stamp() != self.seen
    }

    /// `None` when the file cannot be understood; it is then left alone.
    pub fn read(&mut self) -> Option<Document> {
        self.seen = self.stamp();
        match fs::read_to_string(&self.path) {
            Ok(content) => Document::parse(&content),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Document::default()),
            Err(_) => {
                // Try again on the next look.
                self.seen = None;
                None
            }
        }
    }

    /// Applies a change to what is on disk now and replaces the file in one step. Returns the
    /// new content, or `None` if nothing was written.
    pub fn edit(&mut self, change: impl FnOnce(&mut Document)) -> Option<Document> {
        let mut document = self.read()?;
        change(&mut document);
        fs::create_dir_all(self.path.parent()?).ok()?;
        // One copy of the file as it was before this run touched it.
        // And one of the file as it was before this program first changed it.
        let original = self.path.with_extension("json.before-lite");
        if !original.exists() && self.path.is_file() {
            fs::copy(&self.path, original).ok()?;
        }
        if !self.backed_up && self.path.is_file() {
            fs::copy(&self.path, self.path.with_extension("json.lite-backup")).ok()?;
        }
        self.backed_up = true;
        let temp = self.path.with_extension("json.lite-tmp");
        fs::write(&temp, document.to_json()).ok()?;
        fs::rename(&temp, &self.path).ok()?;
        self.seen = self.stamp();
        Some(document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"{
        "muted": true,
        "favorites": ["c:/a"],
        "extra_library_dirs": ["C:\\Pics"],
        "hidden_wallpapers": ["d:/x/b.png"],
        "playlists": [{"id": "pl_1", "name": "Uno", "items": ["c:/pics/a.jpg", "c:/we/scene", "c:/pics/v.mp4"]}]
    }"#;

    fn value(d: &Document) -> Value {
        serde_json::from_str(&d.to_json()).unwrap()
    }

    #[test]
    fn shows_only_what_it_can_and_remembers_the_stored_position() {
        let p = &Document::parse(SETTINGS).unwrap().playlists()[0];
        assert_eq!(p.files.len(), 2);
        assert_eq!(p.at, [0, 2]);
    }

    #[test]
    fn edits_keep_the_rest_of_the_file_and_the_hidden_entries() {
        let mut d = Document::parse(SETTINGS).unwrap();
        d.add(
            "pl_1",
            &[
                r"C:\Pics\A.JPG".into(),
                r"C:\Pics\sub\new.png".into(),
                r"D:\x\B.png".into(),
            ],
        );
        d.remove("pl_1", &[2]);
        let v = value(&d);
        assert_eq!(v["muted"], true);
        assert_eq!(v["favorites"][0], "c:/a");
        assert_eq!(
            v["playlists"][0]["items"],
            json!([
                "c:/pics/a.jpg",
                "c:/we/scene",
                "c:/pics/sub/new.png",
                "d:/x/b.png"
            ])
        );
        assert_eq!(v["imported_wallpapers"], json!([r"D:\x\B.png"]));
        assert_eq!(v["hidden_wallpapers"], json!([]));
    }

    #[test]
    fn waiting_files_join_their_list_or_make_it() {
        let mut d = Document::parse(SETTINGS).unwrap();
        let wait = |id: &str, name: &str| Pending {
            id: id.into(),
            name: name.into(),
            files: vec!["c:/pics/new.png".into()],
        };
        let moved = d.apply(&[wait("pl_9", "Uno"), wait("pl_8", "Nueva")]);
        assert_eq!(moved[0].1, "pl_1");
        assert_eq!(moved[1].1, "pl_8");
        assert_eq!(d.playlists().len(), 2);
        assert_eq!(d.playlists()[0].files.len(), 3);
    }

    #[test]
    fn repeated_framing_is_dropped_and_the_rest_kept() {
        let mut d = Document::parse(
            r#"{"framing_for_all":{"alignment":"contain","position_x":0.0},
            "wallpaper_display":{
              "c:/a.png":{"alignment":"contain","position_x":0.0,"playback_speed":1.0,"hue":0.0},
              "c:/b.png":{"alignment":"stretch","position_x":0.0},
              "c:/c.png":{"alignment":"contain","position_x":0.0,"playback_speed":1.5}}}"#,
        )
        .unwrap();
        let (fixed, differences) = d.framing(50);
        assert!(d.has_repeats(50));
        assert_eq!(differences.len(), 1);
        d.set_framing(fixed.unwrap(), false, &differences);
        assert!(!d.has_repeats(50));
        let entries = value(&d)["wallpaper_display"].clone();
        assert_eq!(entries.as_object().unwrap().len(), 2);
        assert_eq!(entries["c:/b.png"]["alignment"], "stretch");
        assert_eq!(entries["c:/c.png"]["playback_speed"], 1.5);
        assert_eq!(d.framing(50), (fixed, differences));
    }

    #[test]
    fn an_untouched_default_does_not_turn_all_on() {
        let mut d = Document::default();
        d.set_framing(Framing::default(), false, &BTreeMap::new());
        assert!(d.framing(50).0.is_none());
    }

    #[test]
    fn create_rename_delete() {
        let mut d = Document::default();
        d.create("pl_2", "Dos");
        d.rename("pl_2", "  ");
        d.rename("pl_2", " Otra ");
        assert_eq!(d.has_name("Otra").as_deref(), Some("pl_2"));
        d.delete("pl_2");
        assert!(d.playlists().is_empty());
        assert!(Document::parse("not json").is_none());
    }

    #[test]
    fn a_wallpaper_folder_stands_for_the_file_in_its_project() {
        let dir = std::env::temp_dir().join(format!("frl-project-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("clip.mp4"), b"x").unwrap();
        fs::write(
            dir.join("project.json"),
            r#"{"type":"video","file":"clip.mp4"}"#,
        )
        .unwrap();
        let folder = dir.to_string_lossy().into_owned();
        assert!(media_of(&folder).unwrap().ends_with("clip.mp4"));
        fs::write(
            dir.join("project.json"),
            r#"{"type":"scene","file":"scene.pkg"}"#,
        )
        .unwrap();
        assert_eq!(media_of(&folder), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
