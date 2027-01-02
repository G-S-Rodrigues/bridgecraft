//! Favorites and collections. Collections only point at files; they never move them.
use crate::words::t;
use crate::tr;
use crate::entry::{self, Entry};
use crate::clock::Instant;
use crate::disk::{self as fs, File, TryLockError};
use crate::{attributes, background, files, fsutil, rename::{self, CutOff, Step}};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Room for about a million files.
pub(crate) const LARGEST: u64 = 256 * 1024 * 1024;
/// How long to wait for another copy of BridgeCraft.
pub const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Library {
    pub favorites: Vec<PathBuf>,
    /// Folders opened lately, newest first.
    pub recent: Vec<PathBuf>,
    pub collections: BTreeMap<String, Vec<PathBuf>>,
    /// Photoshop droplets and other programs that the person added to "Open in".
    pub droplets: Vec<PathBuf>,
    /// Where the color settings are that several computers share.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_folder: Option<PathBuf>,
    /// Favorites that are there from the start and that the person took off the list. It can also
    /// hold the other usual folders, for versions that listed them from the start.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taken_out: Vec<Place>,
    /// The number that the next rename offers. None counts as 1. Its type must never change, or
    /// the whole library would count as damaged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_number: Option<usize>,
    /// Saved rows of the rename window, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub presets: BTreeMap<String, Preset>,
    /// What another version of BridgeCraft saved and this one doesn't know. Written back as it is.
    /// Something new needs a name of its own: a list with a strange thing in it counts as damaged.
    #[serde(flatten)]
    pub later: serde_json::Map<String, serde_json::Value>,
}

/// The rows of a rename under a name. Not the number: there is one for all renames.
///
/// Something that a later version adds to one would be dropped at the next save, since `later` of
/// the library keeps only whole entries. So that needs a name of its own in the library.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Preset { pub pattern: String, /** Each photo's name is written into it first. */ pub keep: bool }

impl Library {
    /// A missing file is an empty library. A damaged one is an error, so the
    /// caller can avoid saving over it.
    pub fn load(file: &Path) -> Result<Library, String> {
        match fsutil::twice(|| files::read(file, LARGEST)) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| tr!("{name} is damaged: {why}", name = fsutil::name_of(file), why = e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Library::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn save(&self, file: &Path) -> Result<(), String> {
        make_home(file)?;
        let b = self.text(LARGEST)?;
        fsutil::replace_private(file, &b).map_err(|e| e.to_string())
    }
    /// What `save` writes. No more than `most` bytes, or the next start couldn't read it.
    fn text(&self, most: u64) -> Result<Vec<u8>, String> {
        let b = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if b.len() as u64 > most { return Err(t("it is too large to read safely").into()) }
        Ok(b)
    }
    /// Makes one change to the saved library and returns all of it. Another copy
    /// of BridgeCraft may have changed it since we last looked, so it is read
    /// again first, and the two take turns.
    pub fn update(file: &Path, change: impl FnOnce(&mut Library)) -> Result<Library, String> { Library::update_within(PATIENCE, file, change) }
    /// The same, with less time to wait for our turn.
    pub fn update_within(patience: Duration, file: &Path, change: impl FnOnce(&mut Library)) -> Result<Library, String> {
        let _turn = turn(file, patience)?;
        let mut library = Library::load(file)?;
        let before = library.clone();
        change(&mut library);
        if library != before { library.save(file)? }
        Ok(library)
    }
    /// Keeps collections and favorites pointing at files after a rename.
    pub fn follow(&mut self, steps: &[Step]) {
        let new: HashMap<&PathBuf, &PathBuf> = steps.iter().map(|s| (&s.from, &s.to)).collect();
        for p in self.favorites.iter_mut().chain(&mut self.droplets).chain(self.collections.values_mut().flatten()) {
            if let Some(to) = new.get(p) { *p = to.to_path_buf() }
        }
    }
    /// Adds the files a collection doesn't have yet, and says how many. Makes the
    /// collection if there is none by that name.
    pub fn add(&mut self, name: &str, files: &[PathBuf]) -> usize {
        let all = self.collections.entry(name.into()).or_default();
        let mut known: HashSet<&PathBuf> = all.iter().collect();
        let new: Vec<PathBuf> = files.iter().filter(|f| known.insert(f)).cloned().collect();
        let added = new.len();
        all.extend(new);
        added
    }
}

/// Makes the folder for one of BridgeCraft's own files. Which folders someone uses is nobody else's business.
pub(crate) fn make_home(file: &Path) -> Result<(), String> {
    let Some(d) = file.parent().filter(|d| !fs::is_dir(d)) else { return Ok(()) };
    fs::create_dir_all(d).map_err(|e| e.to_string())?;
    attributes::close_to_others(d);
    Ok(())
}

/// Waits until no other copy is changing the library. The turn ends when this is
/// dropped, or when the program ends for any reason.
pub(crate) fn turn(file: &Path, patience: Duration) -> Result<Option<File>, String> {
    let start = Instant::now();
    make_home(file)?;
    let (at, mut how) = (file.with_extension("lock"), File::options());
    attributes::for_us_only(how.write(true).create(true).truncate(true));
    let lock = how.open(&at).map_err(|e| e.to_string())?;
    attributes::close_to_others(&at);
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(Some(lock)),
            Err(TryLockError::WouldBlock) if start.elapsed() < patience => background::pause(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => return Err(t("another copy of BridgeCraft is using the library").into()),
            // Some network disks have no locks. Reading it again first still helps there.
            Err(TryLockError::Error(_)) => return Ok(None),
        }
    }
}

/// Somewhere to be: a folder, a collection by name, or the computer, which holds the drives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place { Folder(PathBuf), Collection(String), Computer }

/// How the files of a place are shown.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View { Thumbnails, Filmstrip, Details, List, Map, Timeline }

/// What a place shows: all of a folder, or the files a collection points at.
#[derive(Clone, Debug, PartialEq)]
pub enum Source { Folder(PathBuf), Files(Vec<PathBuf>), /** A folder with the files of all folders inside it. */ Deep(PathBuf) }

impl Place {
    /// Nothing for the computer. Its drives come from `drives`, and only to the window.
    pub fn source(&self, library: &Library) -> Source {
        match self {
            Place::Folder(p) => Source::Folder(p.clone()),
            Place::Collection(n) => Source::Files(library.collections.get(n).cloned().unwrap_or_default()),
            Place::Computer => Source::Files(vec![]),
        }
    }
}

impl Source {
    /// The same as `list`, and a rename that was cut off if this is a folder with one.
    /// `home` is BridgeCraft's own folder.
    pub fn open(&self, with_hidden: bool, home: &Path) -> io::Result<(Vec<Entry>, Option<CutOff>)> {
        let Source::Folder(p) = self else { return self.list(with_hidden).map(|all| (all, None)) };
        entry::list_all(p, with_hidden).map(|(all, ours)| (all, rename::cut_off(p, &ours, home)))
    }
    /// What is there now, in no particular order, and with hidden files if asked for.
    /// A collection skips files that are gone.
    pub fn list(&self, with_hidden: bool) -> io::Result<Vec<Entry>> {
        match self {
            Source::Folder(p) => entry::list(p, with_hidden),
            Source::Deep(p) => crate::deep::list(p, with_hidden, &Default::default(), |_| {}).map(|a| a.0),
            Source::Files(files) => Ok(files.iter().filter_map(|p| entry::load(p)).filter(|e| with_hidden || !e.hidden).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_a_swap() {
        let step = |a: &str, b: &str| Step { from: a.into(), to: b.into() };
        let mut l = Library { favorites: vec!["a".into(), "b".into()], ..Default::default() };
        l.follow(&[step("a", "b"), step("b", "a")]);
        assert_eq!(l.favorites, [PathBuf::from("b"), PathBuf::from("a")]);
    }
    /// Would take minutes if each file were looked for in a list of the others.
    #[test]
    fn a_collection_can_be_very_large() {
        let files: Vec<PathBuf> = (0..100_000).map(|n| format!("/photos/{n}").into()).collect();
        let mut l = Library::default();
        assert_eq!((l.add("All", &files), l.add("All", &files[5..]), l.collections["All"].len()), (100_000, 0, 100_000));
        assert_eq!(l.add("Twice", &["a".into(), "a".into()]), 1);
        l.follow(&files.iter().map(|f| Step { from: f.clone(), to: f.with_extension("jpg") }).collect::<Vec<_>>());
        assert_eq!(l.collections["All"][99_999], Path::new("/photos/99999.jpg"));
    }
    #[test]
    fn what_was_taken_off_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("library.json");
        let taken_out = vec![Place::Computer, Place::Folder("/home/ada/Pictures".into())];
        Library { taken_out: taken_out.clone(), ..Default::default() }.save(&file).unwrap();
        assert_eq!(Library::load(&file).unwrap().taken_out, taken_out);
        // As it was written before there was such a list.
        let before = r#"{
  "favorites": [
    "/a"
  ],
  "recent": [
    "/b"
  ],
  "collections": {
    "Best": [
      "/c"
    ]
  },
  "droplets": [
    "/d"
  ],
  "color_folder": "/e"
}"#;
        std::fs::write(&file, before).unwrap();
        let old = Library::load(&file).unwrap();
        assert_eq!((&old.favorites, &old.recent, &old.collections["Best"]), (&vec![PathBuf::from("/a")], &vec![PathBuf::from("/b")], &vec![PathBuf::from("/c")]));
        assert_eq!((&old.droplets, &old.color_folder, &old.taken_out), (&vec![PathBuf::from("/d")], &Some(PathBuf::from("/e")), &vec![]));
        old.save(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }
    #[test]
    fn the_next_number_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("library.json");
        Library { next_number: Some(175), ..Default::default() }.save(&file).unwrap();
        assert_eq!(Library::load(&file).unwrap().next_number, Some(175));
        // A file from before has none, and is written back letter for letter.
        let before = r#"{
  "favorites": [],
  "recent": [],
  "collections": {},
  "droplets": []
}"#;
        std::fs::write(&file, before).unwrap();
        let old = Library::load(&file).unwrap();
        assert_eq!(old.next_number, None);
        old.save(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        // Beside an entry that nobody knows.
        std::fs::write(&file, r#"{"later_list": [1]}"#).unwrap();
        Library::update(&file, |l| l.next_number = Some(8)).unwrap();
        let saved = Library::load(&file).unwrap();
        assert_eq!((saved.next_number, saved.later.get("later_list")), (Some(8), Some(&serde_json::json!([1]))));
    }
    #[test]
    fn presets_are_kept() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("library.json");
        let presets: BTreeMap<String, Preset> = [("Work".to_string(), Preset { pattern: "Rome_{n:4}".into(), keep: true })].into();
        Library { presets: presets.clone(), ..Default::default() }.save(&file).unwrap();
        assert_eq!(Library::load(&file).unwrap().presets, presets);
        // A preset holds no number.
        assert!(!std::fs::read_to_string(&file).unwrap().contains("next_number"));
        // None writes nothing, and a file from before is written back letter for letter.
        let before = r#"{
  "favorites": [],
  "recent": [],
  "collections": {},
  "droplets": []
}"#;
        std::fs::write(&file, before).unwrap();
        let old = Library::load(&file).unwrap();
        assert!(old.presets.is_empty());
        old.save(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        // A part that a later version has comes back as it was.
        std::fs::write(&file, r#"{"presets": {"Later": {"pattern": "{date}", "keep": false}}}"#).unwrap();
        Library::update(&file, |l| l.favorites.push("/a".into())).unwrap();
        assert_eq!(Library::load(&file).unwrap().presets["Later"].pattern, "{date}");
    }
    #[test]
    fn what_another_version_saved_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("library.json");
        let before = r#"{
  "favorites": [
    "/a"
  ],
  "recent": [
    "/b"
  ],
  "collections": {
    "Best": [
      "/c"
    ]
  },
  "droplets": [
    "/d"
  ],
  "color_folder": "/e",
  "taken_out": [
    "computer",
    {
      "folder": "/f"
    }
  ],
  "later_list": [
    "one",
    2
  ],
  "later_object": {
    "count": 3,
    "name": "two",
    "nothing": null
  }
}"#;
        std::fs::write(&file, before).unwrap();
        Library::load(&file).unwrap().save(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        Library::update(&file, |l| l.favorites.clear()).unwrap();
        let cleared = before.replace("[\n    \"/a\"\n  ]", "[]");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), cleared);
        Library::update(&file, |_| {}).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), cleared);
    }
    /// Skipped, it would be gone at the next save.
    #[test]
    fn a_strange_entry_never_costs_the_library() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("library.json");
        let before = format!(r#"{{"favorites": ["/a"], "later": {}{}}}"#, "[".repeat(200), "]".repeat(200));
        std::fs::write(&file, &before).unwrap();
        let loaded = Library::load(&file);
        assert!(loaded.as_ref().is_err_and(|e| e.contains("damaged")), "{loaded:?}");
        assert!(Library::update(&file, |l| l.favorites.clear()).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }
    #[test]
    fn no_more_is_saved_than_can_be_read() {
        let library: Library = serde_json::from_str(r#"{"later": "entry"}"#).unwrap();
        let refused = library.text(10);
        assert!(refused.as_ref().is_err_and(|e| e.contains("too large")), "{refused:?}");
        assert!(String::from_utf8(library.text(LARGEST).unwrap()).unwrap().contains("\"later\": \"entry\""));
    }
}
