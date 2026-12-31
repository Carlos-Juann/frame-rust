//! The playlists live in the full frame-rust's `settings.json`. Only the fields below are
//! touched; everything else in that file is written back as it was read.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

use crate::model::{self, Pending, Playlist};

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
