//! Where tags live: inside JPEGs and PNGs, in an `.xmp` sidecar for everything else.
mod jpeg;
pub(crate) use jpeg::mpf as jpeg_mpf;
pub(crate) mod png;
pub mod turn;

use crate::words::t;
use crate::tr;
use crate::entry::{ext_of, is_raw, stamp, Stamp};
use crate::geo::Spot;
use crate::xmp::{self, Change, Tags};
use crate::{background, disk as fs, files, fsutil};
use crate::fsutil::StaysHidden;
use crate::rename::Look;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::io;

/// RAW uses the common `IMG_1.xmp` form. Other types keep their extension
/// (`art.png.xmp`), so `art.png` and `art.psd` never share one sidecar.
pub fn sidecar(path: &Path) -> PathBuf {
    if is_raw(&ext_of(path)) { return path.with_extension("xmp") }
    let mut s = OsString::from(path.as_os_str());
    s.push(".xmp");
    s.into()
}

/// Which files use each sidecar in a folder. RAW photos of one shot share one.
/// Sidecars that no file uses are left out.
pub fn by_sidecar(dir: &Path) -> HashMap<PathBuf, Vec<PathBuf>> { by_sidecar_of(&all_in(dir)) }

pub fn all_in(dir: &Path) -> Vec<PathBuf> { fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect() }

/// The same for a folder that was read already.
pub fn by_sidecar_of(all: &[PathBuf]) -> HashMap<PathBuf, Vec<PathBuf>> { users_of(all, None, |p| fs::there_is(p), |p| fs::is_file(p)) }

/// `by_sidecar` for the wanted sidecars only, in any case of their letters. Nothing is asked of the
/// disk about another file: in a large folder that takes most of the time.
pub(crate) fn by_sidecar_for(dir: &Path, wanted: &HashSet<PathBuf>) -> HashMap<PathBuf, Vec<PathBuf>> {
    users_of(&all_in(dir), Some(wanted), |p| fs::there_is(p), |p| fs::is_file(p))
}

/// The disk is only asked through `there_is` and `is_file`, so that a test can count the questions.
fn users_of(all: &[PathBuf], wanted: Option<&HashSet<PathBuf>>, there_is: impl Fn(&Path) -> bool, is_file: impl Fn(&Path) -> bool) -> HashMap<PathBuf, Vec<PathBuf>> {
    let (sides, files): (Vec<_>, Vec<_>) = all.iter().partition(|p| ext_of(p) == "xmp");
    // Some disks ignore case, so `A.XMP` can belong to `a.dng`. If so, asking for the other spelling finds it.
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let wanted: Option<HashSet<String>> = wanted.map(|all| all.iter().map(|p| lower(p)).collect());
    let exact: HashSet<&PathBuf> = sides.iter().copied().collect();
    let loose: HashMap<String, &PathBuf> = sides.iter().map(|s| (lower(s), *s)).collect();
    let mut users: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for p in files {
        let side = sidecar(p);
        if wanted.as_ref().is_some_and(|w| !w.contains(&lower(&side))) { continue }
        let found = if exact.contains(&side) { Some(side) } else { loose.get(&lower(&side)).filter(|_| there_is(&side)).map(|s| s.to_path_buf()) };
        if let Some(s) = found.filter(|_| is_file(p)) { users.entry(s).or_default().push(p.clone()) }
    }
    users
}

pub(crate) use png::{with_exif as png_with_exif, START as PNG_START};

fn is_jpeg(path: &Path) -> bool { matches!(ext_of(path).as_str(), "jpg" | "jpeg") }

fn is_png(path: &Path) -> bool { ext_of(path) == "png" }

/// Earlier versions kept PNG tags in a sidecar. Those are what the person last
/// chose, so they come before the file's own until a save moves them inside.
fn read_png(o: &mut Opened) -> Result<Tags, String> {
    let file = BufReader::new(o.file()?);
    let inside = png::find(file, false).and_then(|p| p.map_or(Ok(Change::default()), |p| xmp::present(&p.text)));
    match o.sidecar()? {
        Some(s) => Ok(xmp::present(s)?.or(inside.unwrap_or_default()).into()),
        None => inside.map(Tags::from),
    }
}

/// The packet with the original name, if one is to be added. `None` if it has one.
fn named(text: String, name: Option<&str>) -> Result<Option<String>, String> {
    match name { Some(n) => xmp::with_original_name(&text, n), None => Ok(Some(text)) }
}

fn write_png(path: &Path, change: &Change, name: Option<&str>, was: Stamps) -> Result<Option<(Stamp, Stamp)>, Refused> {
    let b = files::read(path, files::LARGEST).map_err(|e| e.to_string())?;
    let old = png::find(Cursor::new(&b), true)?;
    let side = sidecar_text(path)?;
    let older = side.as_deref().map_or(Ok(Change::default()), xmp::present)?;
    let left = side.as_deref().map(xmp::strip).transpose()?;
    let base = old.as_ref().map(|p| p.text.as_str()).or(side.as_deref()).unwrap_or(xmp::EMPTY);
    let new = xmp::edit(base, &change.clone().or(older))?;
    let Some(new) = named(new, name)? else { return Ok(None) };
    let out = png::with_xmp(&b, old, &new)?;
    let rewritten = was[0].zip(fsutil::replace_unchanged(path, &out, was[0])?);

    // The tags are inside now. Take them out of the sidecar, keep whatever other
    // apps put there, and drop it only if nothing at all is left.
    let (Some(had), Some(left)) = (side, left) else { return Ok(rewritten) };
    let side = sidecar(path);
    let done = if left == xmp::EMPTY && stamp(&side) == was[1] { fs::remove_file(&side) }
        else if left != had { fsutil::replace_unchanged(&side, left.as_bytes(), was[1]).map(drop) }
        else { Ok(()) };
    done.map(|_| rewritten).map_err(|e| {
        let why = tr!("saved in the picture, but {name} still has the old tags: {why}", name = fsutil::name_of(&side), why = e);
        if left_hidden(&e).is_some() { Refused::Inside(why) } else { Refused::Other(why) }
    })
}

fn sidecar_text(path: &Path) -> Result<Option<String>, String> {
    match files::text(&sidecar(path), xmp::MOST_BYTES as u64) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(tr!("its .xmp file can't be used: {why}", why = e)),
    }
}

fn packet(path: &Path, bytes: Option<&[u8]>) -> Result<Option<String>, String> {
    if let Some(b) = bytes {
        if let Some(s) = jpeg::xmp(b)? { return Ok(Some(s)) }
    }
    sidecar_text(path)
}

/// Title, description, creator and copyright. A file that can't be read has none.
pub fn credits(path: &Path) -> Vec<(&'static str, String)> { credits_and_spot(&mut Opened::at(path), false).0 }

/// The same, and where the picture was taken if that is asked for. What the file
/// itself says comes before its sidecar.
pub(crate) fn credits_and_spot(o: &mut Opened, ask: bool) -> (Vec<(&'static str, String)>, Option<Spot>) {
    let inside = if is_jpeg(o.path) { o.header().ok().and_then(|b| jpeg::xmp(b).ok().flatten()) }
        else if is_png(o.path) { o.file().ok().and_then(|f| png::find(BufReader::new(f), false).ok().flatten()).map(|p| p.text) }
        else { None };
    let mut spot = inside.as_deref().filter(|_| ask).and_then(xmp::spot);
    let side = if inside.is_none() || (ask && spot.is_none()) { o.sidecar().ok().flatten() } else { None };
    spot = spot.or_else(|| side.filter(|_| ask).and_then(xmp::spot));
    (inside.as_deref().or(side).and_then(|s| xmp::credits(s).ok()).unwrap_or_default(), spot)
}

/// Enough of a JPEG to hold its header. Most are short; none is over the second limit.
fn header_of(mut f: impl Read) -> io::Result<Vec<u8>> {
    const HEADER: u64 = 512 * 1024;
    const LONGEST: u64 = 32 * 1024 * 1024;
    let mut b = Vec::new();
    f.by_ref().take(HEADER).read_to_end(&mut b)?;
    if jpeg::xmp(&b).is_err() { f.take(LONGEST - HEADER).read_to_end(&mut b)?; }
    Ok(b)
}

#[cfg(test)]
fn jpeg_header(path: &Path) -> io::Result<Vec<u8>> { header_of(files::open(path)?) }

/// A file and its sidecar while tags and facts are read from them. Each is opened when it is
/// first needed, and only once. What went wrong is kept, to be said again.
pub struct Opened<'a> {
    pub(crate) path: &'a Path,
    file: Option<Result<fs::File, String>>,
    header: Option<Result<Vec<u8>, String>>,
    sidecar: Option<Result<Option<String>, String>>,
}

impl<'a> Opened<'a> {
    /// Opens nothing yet.
    pub fn at(path: &'a Path) -> Self { Opened { path, file: None, header: None, sidecar: None } }

    /// The file that is read.
    pub fn path(&self) -> &'a Path { self.path }

    pub fn tags(&mut self) -> Result<Tags, String> {
        if is_png(self.path) { return read_png(self) }
        let inside = if is_jpeg(self.path) { jpeg::xmp(self.header()?)? } else { None };
        match inside.as_deref() {
            Some(s) => xmp::read(s),
            None => self.sidecar()?.map_or(Ok(Tags::default()), xmp::read),
        }
    }

    /// The file, back at its start: a reading that panicked can have left it anywhere.
    pub(crate) fn file(&mut self) -> Result<&mut fs::File, String> {
        let file = self.file.get_or_insert_with(|| files::open(self.path).map_err(|e| e.to_string())).as_mut().map_err(|e| e.clone())?;
        file.rewind().map_err(|e| e.to_string())?;
        Ok(file)
    }

    pub(crate) fn header(&mut self) -> Result<&[u8], String> {
        let header = match self.header.take() {
            Some(h) => h,
            None => self.file().and_then(|f| header_of(f).map_err(|e| e.to_string())),
        };
        self.header.insert(header).as_deref().map_err(|e| e.clone())
    }

    /// The name the photo had before it was renamed, from the file or else its sidecar.
    fn original(&mut self) -> Result<Option<String>, String> {
        let inside = if is_png(self.path) { png::find(BufReader::new(self.file()?), false)?.map(|p| p.text) }
            else if is_jpeg(self.path) { jpeg::xmp(self.header()?)? }
            else { None };
        if let Some(name) = inside.as_deref().map(xmp::original).transpose()?.flatten() { return Ok(Some(name)) }
        Ok(self.sidecar()?.map(xmp::original).transpose()?.flatten())
    }

    pub(crate) fn sidecar(&mut self) -> Result<Option<&str>, String> {
        self.sidecar.get_or_insert_with(|| sidecar_text(self.path)).as_ref().map(Option::as_deref).map_err(|e| e.clone())
    }
}

pub fn read(path: &Path) -> Result<Tags, String> { Opened::at(path).tags() }

/// Whether tags go into the file itself.
pub fn keeps_inside(path: &Path) -> bool { is_jpeg(path) || is_png(path) }

/// The name a photo had before it was renamed, if it or its `.xmp` says one.
pub fn original_name(path: &Path) -> Result<Option<String>, String> {
    here(path)?;
    Opened::at(path).original()
}

/// Why nothing could be written for this file, as far as that shows without trying.
pub fn refusal(path: &Path) -> Option<String> {
    if let Err(why) = here(path) { return Some(why) }
    let written = if keeps_inside(path) { path.to_path_buf() } else { sidecar(path) };
    fs::metadata(&written).is_ok_and(|m| m.permissions().readonly()).then(|| t("the file is locked").into())
}

/// Writes the file's name into it or its `.xmp`, unless one is there. Says how the photo's own
/// file was and is, if that was rewritten.
///
/// `looked` is how the photo was when it was looked at. Nothing is written once it is no longer so,
/// also on another try: a first name stays for good, so none goes into another photo. For a RAW
/// that is checked before each try only, and another photo can still take the name while the small
/// `.xmp` is written.
pub fn keep_name(path: &Path, looked: Option<Stamp>) -> Result<Option<(Stamp, Stamp)>, String> {
    here(path)?;
    // What is kept: the name as it is now, with its ending.
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| t("a file name is not readable text").to_string())?;
    let mut look = None;
    let done = bring_back(path).and_then(|_| {
        look = Look::at(path);
        let mut had = false;
        fsutil::twice(|| match retried(path, &mut had, |was| {
            if was[0] != looked { return Err(Refused::Other(tr!("{name} was changed or given another name meanwhile", name = fsutil::name_of(path)))) }
            if Opened::at(path).original()?.is_some() { return Ok(None) }
            save(path, &Change::default(), Some(name), was)
        }) {
            // As in `edit_seen`, nothing after a file was left hidden. Nor once the photo is another one,
            // or is written: what went wrong is then what there is to say.
            Err(e) if matches!(e, Refused::Hidden(_) | Refused::Inside(_)) || stamp(path) != looked => Ok(Err(e)),
            done => done.map(Ok),
        }).and_then(|done| done)
    });
    noted(path, look, done)
}

pub fn write(path: &Path, change: &Change) -> Result<(), String> { save(path, change, None, stamps(path)).map(drop).map_err(|e| e.to_string()) }

/// How the picture and its sidecar are now. Take these before reading either.
type Stamps = [Option<Stamp>; 2];
fn stamps(path: &Path) -> Stamps { [stamp(path), stamp(&sidecar(path))] }

/// Why tags weren't saved. If another app got there first, it is worth trying again, but never
/// after a save left a file under a hidden name: it would count as none. `Inside`: the picture is saved,
/// but its old `.xmp` stays hidden. Not tried again either, and never put back: its older tags come
/// before those in the picture and would replace them.
enum Refused { Changed, Hidden(StaysHidden), Inside(String), Other(String) }
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self { Refused::Changed => f.write_str(t("another app just changed this file")), Refused::Hidden(h) => h.fmt(f), Refused::Inside(e) | Refused::Other(e) => f.write_str(e) }
    }
}
impl From<String> for Refused { fn from(e: String) -> Self { Refused::Other(e) } }
impl From<&str> for Refused { fn from(e: &str) -> Self { Refused::Other(e.into()) } }
/// What the error of a save says about a file that was left under a hidden name.
fn left_hidden(e: &io::Error) -> Option<&StaysHidden> { e.get_ref()?.downcast_ref() }
impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        if let Some(h) = left_hidden(&e) { return Refused::Hidden(h.clone()) }
        if e.kind() == io::ErrorKind::ResourceBusy { Refused::Changed } else { Refused::Other(e.to_string()) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit { Rating(i8), Label(String), AddKeyword(String), RemoveKeyword(String) }

/// What an edit found and left. `rewritten` is how the photo's own file was and how the one
/// written in its place was, if it was replaced by one with other tags and the same picture.
pub struct Edited { pub old: Tags, pub new: Tags, pub rewritten: Option<(Stamp, Stamp)> }

/// Makes edits in one save and returns all the file's tags. Reads them first, so
/// an edit never undoes another app's, and starts again if one saves meanwhile.
pub fn edit(path: &Path, edits: &[Edit]) -> Result<Tags, String> { edit_from(path, edits).map(|(_, new)| new) }

/// The same, with the tags as they were just before.
pub fn edit_from(path: &Path, edits: &[Edit]) -> Result<(Tags, Tags), String> { edit_seen(path, edits).map(|e| (e.old, e.new)) }

/// The same, and how the photo's file was and is.
pub fn edit_seen(path: &Path, edits: &[Edit]) -> Result<Edited, String> {
    here(path)?;
    let (mut had, mut look) = (false, None);
    let done = bring_back(path).and_then(|_| {
        // Before the save: another photo can have the name by the time it fails.
        look = Look::at(path);
        fsutil::twice(|| match edit_now(path, edits, &mut had) {
            // Ends the looking: with the file away, a second try would save as if there had been none.
            Err(e @ (Refused::Hidden(_) | Refused::Inside(_))) => Ok(Err(e)),
            done => done.map(Ok),
        }).and_then(|done| done)
    });
    noted(path, look, done)
}

fn edit_now(path: &Path, edits: &[Edit], had: &mut bool) -> Result<Edited, Refused> {
    here(path)?;
    retried(path, had, |was| {
        let old = read(path)?;
        let mut tags = old.clone();
        let change = combine(&mut tags, edits);
        if change == Change::default() { return Ok(Edited { old, new: tags, rewritten: None }) }
        let rewritten = save(path, &change, None, was)?;
        Ok(Edited { old, new: tags, rewritten })
    })
}

/// The files that a save of this run left under a hidden name, each with the photo it was saved for
/// and how that one was then.
static HIDDEN: Mutex<Vec<(PathBuf, Option<Look>, StaysHidden)>> = Mutex::new(Vec::new());

fn hidden_files() -> MutexGuard<'static, Vec<(PathBuf, Option<Look>, StaysHidden)>> { HIDDEN.lock().unwrap_or_else(|e| e.into_inner()) }

/// How a mark or a rotation ended. A file that it left hidden is noted for `bring_back`.
fn noted<T>(photo: &Path, look: Option<Look>, done: Result<T, Refused>) -> Result<T, String> {
    if let Err(Refused::Hidden(h)) = &done { remember(photo, look, h) }
    done.map_err(|e| e.to_string())
}

fn remember(photo: &Path, look: Option<Look>, left: &StaysHidden) {
    let mut all = hidden_files();
    // A put-back that failed leaves it as it was noted, with the photo it was saved for.
    if all.iter().any(|(_, _, h)| h.hidden == left.hidden) { return }
    let side = sidecar(photo);
    all.retain(|(p, _, _)| sidecar(p) != side);
    // A photo that is hidden itself isn't there at the next mark either.
    let look = look.filter(|_| fsutil::is_taken(photo));
    all.push((photo.into(), look, left.clone()));
}

/// A file that an earlier save left hidden gets its name back before anything is read or saved,
/// or it would count as gone. Only if the photo is still the same one: a rename can have given its name to another.
fn bring_back(path: &Path) -> Result<(), Refused> {
    let side = sidecar(path);
    let mut all = hidden_files();
    let Some(i) = all.iter().position(|(p, _, _)| sidecar(p) == side) else { return Ok(()) };
    let (photo, look, left) = &all[i];
    // Something else has the name by now, and that is what counts.
    if fsutil::is_taken(&left.file) { all.remove(i); return Ok(()) }
    if Look::at(photo) != *look || !fsutil::is_taken(&left.hidden) { return Ok(()) }
    match fsutil::twice(|| fsutil::rename_new(&left.hidden, &left.file)) {
        Ok(()) => { all.remove(i); Ok(()) }
        // Another one took it just now, such as the recovery.
        Err(_) if !fsutil::is_taken(&left.hidden) => Err(Refused::Changed),
        Err(_) => Err(Refused::Hidden(left.clone())),
    }
}

/// Tries again if another app got there first. `had` says whether a look saw an `.xmp`: one that
/// was there and is away now is being saved or moved, and never counts as none.
fn retried<T>(path: &Path, had: &mut bool, mut once: impl FnMut(Stamps) -> Result<T, Refused>) -> Result<T, Refused> {
    const TRIES: u32 = 5;
    for n in 1.. {
        let was = stamps(path);
        let away = *had && was[1].is_none();
        *had |= was[1].is_some();
        match if away { Err(Refused::Changed) } else { once(was) } {
            Err(Refused::Changed) if n < TRIES => background::pause(std::time::Duration::from_millis(10 * n as u64)),
            done => return done,
        }
    }
    unreachable!()
}

/// Applies the edits to `tags`, and says what that changes in the file.
pub fn combine(tags: &mut Tags, edits: &[Edit]) -> Change {
    let mut change = Change::default();
    for e in edits {
        match e {
            Edit::Rating(r) => { tags.rating = *r; change.rating = Some(*r) }
            Edit::Label(l) => { tags.label = l.clone(); change.label = Some(l.clone()) }
            Edit::AddKeyword(k) if tags.keywords.contains(k) => {}
            Edit::AddKeyword(k) => { tags.keywords.push(k.clone()); change.keywords = Some(tags.keywords.clone()) }
            Edit::RemoveKeyword(k) => { tags.keywords.retain(|x| x != k); change.keywords = Some(tags.keywords.clone()) }
        }
    }
    change
}

/// Nothing is saved for a file that is online only, not even beside it: it may
/// have tags already, and those would be lost.
fn here(path: &Path) -> Result<(), String> {
    if files::is_online_only(path) { return Err(files::online_only().into()) }
    if files::is_online_only(&sidecar(path)) { return Err(t("its .xmp file is online only, so it has to be downloaded first").into()) }
    Ok(())
}

/// Refuses if the file or its sidecar is no longer as it `was`. Says how the photo's own file
/// was and is, if that is what was written.
/// `name` is added as the original one, and if there is one already, nothing is written.
fn save(path: &Path, change: &Change, name: Option<&str>, was: Stamps) -> Result<Option<(Stamp, Stamp)>, Refused> {
    here(path)?;
    if !fs::is_file(path) { return Err(t("only files can be tagged").into()) }
    if is_png(path) { return write_png(path, change, name, was) }
    let bytes = if is_jpeg(path) { Some(files::read(path, files::LARGEST).map_err(|e| e.to_string())?) } else { None };
    let old = packet(path, bytes.as_deref())?;
    let new = xmp::edit(old.as_deref().unwrap_or(xmp::EMPTY), change)?;
    let Some(new) = named(new, name)? else { return Ok(None) };
    let Some(b) = bytes else {
        fsutil::replace_unchanged(&sidecar(path), new.as_bytes(), was[1])?;
        return Ok(None);
    };
    Ok(was[0].zip(fsutil::replace_unchanged(path, &jpeg::with_xmp(&b, &new)?, was[0])?))
}

#[cfg(test)]
mod tests {
    /// With all that makes sidecars awkward.
    fn awkward() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for n in ["x.cr3", "x.nef", "x.xmp", "a.dng", "A.XMP", "d.jpg.xmp", "m.xmp", "r.cr3", "r.jpg", "r.xmp", "r.jpg.xmp"] { std::fs::write(d.path().join(n), n).unwrap() }
        std::fs::create_dir(d.path().join("d.jpg")).unwrap();
        d
    }

    #[test]
    fn the_wanted_sidecars_come_out_as_among_all_of_them() {
        let d = awkward();
        let list = all_in(d.path());
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let names = ["x.xmp", "a.xmp", "d.jpg.xmp", "m.xmp", "r.xmp", "r.jpg.xmp", "gone.xmp"];
        // Also as on a disk that ignores case, where `a.xmp` is there when `A.XMP` is.
        for ignores_case in [false, true] {
            let there = |p: &Path| ignores_case || fs::there_is(p);
            let all = users_of(&list, None, there, |p| fs::is_file(p));
            assert_eq!(all.len(), if ignores_case || cfg!(windows) || cfg!(target_os = "macos") { 4 } else { 3 }, "{all:?}");
            for picked in 0..1 << names.len() {
                let wanted: HashSet<PathBuf> = names.iter().enumerate().filter(|(i, _)| picked & (1 << i) != 0).map(|(_, n)| d.path().join(n)).collect();
                let asked: HashSet<String> = wanted.iter().map(|p| lower(p)).collect();
                let mut of_them = all.clone();
                of_them.retain(|side, _| asked.contains(&lower(side)));
                assert_eq!(users_of(&list, Some(&wanted), there, |p| fs::is_file(p)), of_them, "{wanted:?}");
                if !ignores_case { assert_eq!(by_sidecar_for(d.path(), &wanted).len(), of_them.len(), "{wanted:?}") }
            }
        }
    }

    #[test]
    fn only_the_files_of_wanted_sidecars_are_asked_about() {
        let mut all: Vec<PathBuf> = (0..1000).flat_map(|i| [format!("d/{i}.cr3"), format!("d/{i}.xmp")]).map(PathBuf::from).collect();
        all.extend(["d/7.nef", "d/K.XMP", "d/k.dng"].map(PathBuf::from));
        let wanted = ["d/7.xmp", "d/k.xmp"].map(PathBuf::from).into();
        let asked = std::cell::RefCell::new(vec![]);
        let ask = |p: &Path| { asked.borrow_mut().push(p.to_path_buf()); true };
        let found = users_of(&all, Some(&wanted), ask, ask);
        assert_eq!(found.len(), 2);
        let mut asked = asked.into_inner();
        asked.sort();
        // `K.XMP` is looked for as `k.xmp` first, and then come the photos.
        assert_eq!(asked, ["d/7.cr3", "d/7.nef", "d/k.dng", "d/k.xmp"].map(PathBuf::from));
    }

    use super::*;
    #[test]
    fn a_damaged_photo_is_not_read_to_its_end() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        fs::write(&p, [0xFF, 0xD8, 0, 0]).unwrap();
        fs::File::options().write(true).open(&p).unwrap().set_len(64 * 1024 * 1024).unwrap();
        assert!(jpeg_header(&p).unwrap().len() <= 32 * 1024 * 1024);
        assert!(read(&p).unwrap_err().contains("damaged"));
    }

    /// Every file of a folder with what is in it.
    fn contents(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut all: Vec<_> = all_in(d).into_iter().map(|p| (p.clone(), fs::read(p).unwrap())).collect();
        all.sort();
        all
    }
    /// The names in the photo and in what is beside it.
    fn names_in(p: &Path) -> (Option<String>, Option<String>) {
        let inside = if is_jpeg(p) { jpeg::xmp(&fs::read(p).unwrap()).unwrap() }
            else if is_png(p) { png::find(Cursor::new(fs::read(p).unwrap()), false).unwrap().map(|x| x.text) }
            else { None };
        let name = |text: Option<String>| text.and_then(|t| xmp::original(&t).unwrap());
        (name(inside), name(sidecar_text(p).unwrap()))
    }

    #[test]
    fn a_photo_keeps_its_first_name() {
        let d = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.png", "c.arw", "d.tif", "e.heic"] {
            let p = d.path().join(name);
            let inside = keeps_inside(&p);
            assert_eq!(inside, name == "a.jpg" || name == "b.png", "{name}");
            if inside { image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90])).save(&p).unwrap() }
            else { fs::write(&p, format!("the photo {name}")).unwrap() }
            edit(&p, &[Edit::Rating(3), Edit::AddKeyword("sea".into())]).unwrap();
            let pixels = |p: &Path| image::open(p).unwrap().into_bytes();
            let (bytes, seen) = (fs::read(&p).unwrap(), inside.then(|| pixels(&p)));
            let was = stamp(&p).unwrap();
            let done = keep_name(&p, stamp(&p)).unwrap();
            let own = Some(name.to_owned());
            assert_eq!(names_in(&p), if inside { (own, None) } else { (None, own) }, "{name}");
            let tags = read(&p).unwrap();
            assert_eq!((tags.rating, tags.keywords), (3, vec!["sea".to_string()]), "{name}");
            match seen {
                Some(seen) => assert_eq!((done, pixels(&p)), (Some((was, stamp(&p).unwrap())), seen), "{name}"),
                None => assert_eq!((done, fs::read(&p).unwrap()), (None, bytes), "{name}"),
            }
            // Under another name, the first one stays and nothing is written.
            let other = p.with_file_name(format!("new {name}"));
            fs::rename(&p, &other).unwrap();
            if !inside { fs::rename(sidecar(&p), sidecar(&other)).unwrap() }
            let before = contents(d.path());
            assert_eq!(keep_name(&other, stamp(&other)).unwrap(), None, "{name}");
            assert_eq!(contents(d.path()), before, "{name}");
        }
    }

    #[test]
    fn a_name_beside_a_png_counts() {
        // With XMP inside, which would take another name, and without.
        for tagged in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join("b.png");
            image::RgbImage::new(8, 8).save(&p).unwrap();
            if tagged { edit(&p, &[Edit::Rating(3)]).unwrap(); }
            fs::write(sidecar(&p), xmp::with_original_name(xmp::EMPTY, "IMG_1.png").unwrap().unwrap()).unwrap();
            let before = contents(d.path());
            assert_eq!(keep_name(&p, stamp(&p)), Ok(None), "{tagged}");
            assert_eq!(contents(d.path()), before, "{tagged}");
        }
    }

    #[test]
    fn what_cannot_be_written_is_refused_and_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n);
        image::RgbImage::new(8, 8).save(at("locked.jpg")).unwrap();
        fs::write(at("locked.arw"), "a photo").unwrap();
        fs::write(sidecar(&at("locked.arw")), xmp::EMPTY).unwrap();
        fs::write(at("damaged.jpg"), [0xFF, 0xD8, 0, 0]).unwrap();
        fs::write(at("broken.arw"), "a photo").unwrap();
        fs::write(sidecar(&at("broken.arw")), "<x:xmpmeta").unwrap();
        let lock = |p: PathBuf, locked: bool| {
            let mut may = fs::metadata(&p).unwrap().permissions();
            may.set_readonly(locked);
            fs::set_permissions(p, may).unwrap();
        };
        let locked = [at("locked.jpg"), sidecar(&at("locked.arw"))];
        for p in &locked { lock(p.clone(), true) }
        let before = contents(d.path());
        for name in ["locked.jpg", "locked.arw", "damaged.jpg", "broken.arw"] {
            assert!(keep_name(&at(name), stamp(&at(name))).is_err(), "{name}");
            assert_eq!(refusal(&at(name)).is_some(), name.starts_with("locked"), "{name}");
        }
        // Nothing changed, and nothing was left beside them.
        assert_eq!(contents(d.path()), before);
        for p in locked { lock(p, false) }
    }

    #[test]
    fn a_photo_that_takes_the_name_during_the_save_gets_none() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n);
        let p = at("a.jpg");
        image::RgbImage::new(8, 8).save(&p).unwrap();
        image::RgbImage::new(24, 16).save(at("c.jpg")).unwrap();
        let looked = stamp(&p);
        // Another program gives the name to another photo, just as the new copy is to take its place.
        let (name, first, second) = (p.clone(), at("b.jpg"), at("c.jpg"));
        instead(move |_, _| { fs::rename(&name, first)?; fs::rename(second, &name)?; Err(io::ErrorKind::ResourceBusy.into()) });
        let done = keep_name(&p, looked);
        assert_eq!([names_in(&p), names_in(&at("b.jpg"))], [(None, None), (None, None)], "{done:?}");
        assert_eq!(done, Err("a.jpg was changed or given another name meanwhile".into()));
        // For a RAW only the `.xmp` is compared at the swap.
        let raw = at("a.arw");
        fs::write(&raw, "a photo").unwrap();
        let looked = stamp(&raw);
        fs::write(&raw, "another photo").unwrap();
        let done = keep_name(&raw, looked);
        assert!(done.is_err() && !sidecar(&raw).exists(), "{done:?}");
    }

    #[test]
    fn keeping_a_name_is_tried_again_after_a_short_lock() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        image::RgbImage::new(8, 8).save(&p).unwrap();
        // As a virus scanner or a backup program holds a file for a moment.
        instead(|_, _| Err(io::ErrorKind::PermissionDenied.into()));
        let done = keep_name(&p, stamp(&p));
        assert!(done.is_ok(), "{done:?}");
        assert_eq!(names_in(&p), (Some("a.jpg".into()), None));
    }

    #[test]
    fn keeping_a_name_that_leaves_a_file_hidden_is_not_tried_again() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.cr3");
        fs::write(&p, "a photo").unwrap();
        fs::write(sidecar(&p), DEVELOPED).unwrap();
        instead(stops_halfway);
        let e = keep_name(&p, stamp(&p)).unwrap_err();
        assert!(e.contains(".bridgecraft-") && !sidecar(&p).exists(), "{e}");
        assert_eq!(hidden(d.path(), "a.xmp").len(), 1);
        // The next try puts it back first, and writes the name into it.
        keep_name(&p, stamp(&p)).unwrap();
        let s = fs::read_to_string(sidecar(&p)).unwrap();
        assert_eq!((names_in(&p).1, s.contains("+0.65"), hidden(d.path(), "a.xmp").len()), (Some("a.cr3".into()), true, 0));
    }

    #[test]
    fn a_png_that_is_saved_says_what_went_wrong_after_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.png");
        image::RgbImage::new(8, 8).save(&p).unwrap();
        fs::write(sidecar(&p), xmp::edit(DEVELOPED, &Change { rating: Some(1), ..Change::default() }).unwrap()).unwrap();
        // The picture is swapped in, and then its old `.xmp` can't be.
        instead(|new, old| { instead(|_, _| Err(io::ErrorKind::PermissionDenied.into())); fs::rename(new, old) });
        let e = keep_name(&p, stamp(&p)).unwrap_err();
        assert!(e.contains("saved in the picture"), "{e}");
    }

    #[test]
    fn an_edit_says_how_the_photo_was_and_is() {
        let d = tempfile::tempdir().unwrap();
        let mut names = vec!["a.jpg", "b.png"];
        if cfg!(windows) { names.push("c.jpg") }
        for name in names {
            let p = d.path().join(name);
            image::RgbImage::new(8, 8).save(&p).unwrap();
            // As a downloaded photo, with a second stream that the new file takes over.
            #[cfg(windows)]
            if name == "c.jpg" { std::fs::write(d.path().join("c.jpg:Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap() }
            let before = stamp(&p).unwrap();
            let done = edit_seen(&p, &[Edit::Rating(3)]).unwrap();
            let after = stamp(&p).unwrap();
            assert_ne!(before, after, "{name}");
            assert_eq!((done.old.rating, done.new.rating), (0, 3), "{name}");
            let (was, written) = done.rewritten.expect(name);
            assert_eq!(was, before, "{name}");
            if name == "c.jpg" {
                // Windows may date the new file anew when it takes the second stream over.
                assert_eq!(read(&p).unwrap().rating, 3);
                assert!(std::fs::read_to_string(d.path().join("c.jpg:Zone.Identifier")).unwrap().contains("ZoneId=3"));
                assert_eq!(written.0, after.0);
            } else {
                assert_eq!(written, after, "{name}");
            }
        }
    }

    /// What the next swap of this thread does instead of swapping.
    fn instead(f: impl FnOnce(&Path, &Path) -> io::Result<()> + 'static) { fsutil::INSTEAD.set(Some(Box::new(f))) }

    /// The system's call stops halfway, and the old file can't be put back.
    fn stops_halfway(_new: &Path, old: &Path) -> io::Result<()> {
        let hidden = fsutil::temp_carrying(old);
        fs::rename(old, &hidden)?;
        Err(io::Error::other(fsutil::StaysHidden { file: old.into(), hidden }))
    }

    /// The hidden files of this folder that carry `name`.
    fn hidden(d: &Path, name: &str) -> Vec<PathBuf> { all_in(d).into_iter().filter(|p| p.file_name().and_then(|n| fsutil::carried(n.to_str()?)) == Some(name)).collect() }

    /// An `.xmp` as a raw developer leaves it, with a field that BridgeCraft doesn't write.
    const DEVELOPED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.65"/></rdf:RDF></x:xmpmeta>"#;

    #[test]
    fn a_save_that_leaves_a_file_hidden_is_not_tried_again() {
        let got = ["a.cr3", "b.png", "c.jpg"].map(|name| {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join(name);
            // The file whose swap stops, and whether another one is swapped before it.
            let (file, first) = match name {
                "a.cr3" => (sidecar(&p), false),
                "b.png" => (sidecar(&p), true),
                _ => (p.clone(), false),
            };
            if name == "a.cr3" { fs::write(&p, "a photo").unwrap() } else { image::RgbImage::new(8, 8).save(&p).unwrap() }
            if file != p { fs::write(&file, DEVELOPED).unwrap() }
            let old = fs::read(&file).unwrap();
            if first { instead(|new, old| { instead(stops_halfway); fs::rename(new, old) }) } else { instead(stops_halfway) }
            let done = edit_seen(&p, &[Edit::Rating(3)]).map(|_| ());
            let kept = hidden(d.path(), &fsutil::name_of(&file));
            let said = match (&done, kept.as_slice()) {
                (Ok(()), _) => "saved".to_string(),
                (Err(e), [k]) if e.contains(&fsutil::name_of(k)) => "names the hidden file".into(),
                (Err(e), _) => e.clone(),
            };
            (name, said, file.exists(), kept.len() == 1 && fs::read(&kept[0]).unwrap() == old)
        });
        assert_eq!(got, ["a.cr3", "b.png", "c.jpg"].map(|name| (name, "names the hidden file".to_string(), false, true)));
    }

    #[test]
    fn a_tag_file_that_another_program_is_saving_is_not_taken_for_none() {
        use io::ErrorKind::{NotFound, ResourceBusy};
        // The first two are what the swap says then on Windows and elsewhere.
        let got = [("a.cr3", ResourceBusy), ("a.cr3", NotFound), ("t.nef", ResourceBusy)].map(|(name, kind)| {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join(name);
            let turned = name == "t.nef";
            fs::write(&p, if turned { turn::alone(6) } else { b"a photo".to_vec() }).unwrap();
            let (side, theirs) = (sidecar(&p), d.path().join("theirs"));
            fs::write(&side, DEVELOPED).unwrap();
            let to = theirs.clone();
            instead(move |_, old| { fs::rename(old, to)?; Err(kind.into()) });
            let mark = || if turned { turn::turn(&p, true) } else { edit_seen(&p, &[Edit::Rating(3)]).map(drop) };
            let done = mark();
            let while_away = (done.is_err(), !side.exists(), fs::read_to_string(&theirs).unwrap() == DEVELOPED);
            // The other program is done.
            fs::rename(&theirs, &side).unwrap();
            mark().unwrap();
            let s = fs::read_to_string(&side).unwrap();
            let marked = if turned { xmp::orientation(&s) == Some(3) } else { xmp::read(&s).unwrap().rating == 3 };
            (name, kind, while_away, (marked, s.contains("+0.65")))
        });
        let want = |name, kind| (name, kind, (true, true, true), (true, true));
        assert_eq!(got, [want("a.cr3", ResourceBusy), want("a.cr3", NotFound), want("t.nef", ResourceBusy)]);
    }

    /// A star whose save stops halfway and leaves the file hidden.
    fn stopped_star(p: &Path, stars: i8) {
        instead(stops_halfway);
        assert!(edit(p, &[Edit::Rating(stars)]).unwrap_err().contains(".bridgecraft-"));
    }

    #[test]
    fn the_next_mark_puts_a_hidden_file_back() {
        let got = ["a.cr3", "a.dng", "c.jpg", "t.nef"].map(|name| {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join(name);
            // The photo that the stopped save is for. A DNG shares its `.xmp` with it.
            let first = if name == "a.dng" { d.path().join("a.cr3") } else { p.clone() };
            if name == "c.jpg" {
                let mut plain = Cursor::new(Vec::new());
                image::RgbImage::new(8, 8).write_to(&mut plain, image::ImageFormat::Jpeg).unwrap();
                fs::write(&p, jpeg::with_xmp(plain.get_ref(), DEVELOPED).unwrap()).unwrap();
            } else {
                for f in [&first, &p] { fs::write(f, if name == "t.nef" { turn::alone(6) } else { b"a photo".to_vec() }).unwrap() }
                fs::write(sidecar(&p), DEVELOPED).unwrap();
            }
            stopped_star(&first, 3);
            let done = if name == "t.nef" { turn::turn(&p, true) } else { edit(&p, &[Edit::Label("Red".into())]).map(drop) };
            let s = if name == "c.jpg" { fs::read(&p).ok().and_then(|b| jpeg::xmp(&b).unwrap()) } else { fs::read_to_string(sidecar(&p)).ok() }.unwrap_or_default();
            let marked = if name == "t.nef" { xmp::orientation(&s) == Some(3) } else { xmp::read(&s).is_ok_and(|t| t.label == "Red") };
            let left = [name, "a.xmp", "t.xmp"].iter().map(|n| hidden(d.path(), n).len()).sum::<usize>();
            (name, done, marked, s.contains("+0.65"), left)
        });
        assert_eq!(got, ["a.cr3", "a.dng", "c.jpg", "t.nef"].map(|name| (name, Ok(()), true, true, 0)));
    }

    #[test]
    fn a_hidden_file_never_goes_to_another_photo() {
        let developed = |name: &str| {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join(name);
            fs::write(&p, "a photo").unwrap();
            fs::write(sidecar(&p), DEVELOPED).unwrap();
            stopped_star(&p, 3);
            (d, p)
        };
        let text = |p: &Path| fs::read_to_string(p).unwrap();

        // The photo gets another name, and another photo gets its old one.
        let (d, p) = developed("a.cr3");
        fs::rename(&p, d.path().join("b.cr3")).unwrap();
        fs::write(&p, "another photo").unwrap();
        edit(&p, &[Edit::Rating(2)]).unwrap();
        assert!(!text(&sidecar(&p)).contains("+0.65"), "another photo got its edits");
        assert_eq!(hidden(d.path(), "a.xmp").len(), 1);

        // Another program's file has the name by now. It stays, and the hidden one is forgotten.
        let (d, p) = developed("a.cr3");
        let theirs = xmp::edit(xmp::EMPTY, &Change { label: Some("Blue".into()), ..Change::default() }).unwrap();
        fs::write(sidecar(&p), theirs).unwrap();
        edit(&p, &[Edit::Rating(2)]).unwrap();
        let s = text(&sidecar(&p));
        assert_eq!((xmp::read(&s).unwrap().label, xmp::read(&s).unwrap().rating, s.contains("+0.65")), ("Blue".into(), 2, false));
        fs::remove_file(sidecar(&p)).unwrap();
        edit(&p, &[Edit::Rating(1)]).unwrap();
        assert!(!text(&sidecar(&p)).contains("+0.65"), "a forgotten file came back");
        assert!(matches!(hidden(d.path(), "a.xmp").as_slice(), [h] if text(h).contains("+0.65")));

        // The `.xmp` beside a PNG is older than the picture once the picture is saved.
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.png");
        image::RgbImage::new(8, 8).save(&p).unwrap();
        let older = xmp::edit(DEVELOPED, &Change { rating: Some(1), ..Change::default() }).unwrap();
        fs::write(sidecar(&p), &older).unwrap();
        instead(|new, old| { instead(stops_halfway); fs::rename(new, old) });
        let e = edit(&p, &[Edit::Rating(3)]).unwrap_err();
        assert!(e.contains("saved in the picture") && e.contains(".bridgecraft-"), "{e}");
        assert!(!hidden_files().iter().any(|(photo, _, _)| *photo == p), "it was remembered");
        let tags = edit(&p, &[Edit::Label("Red".into())]).unwrap();
        assert_eq!((tags.rating, tags.label.as_str()), (3, "Red"));
        assert!(matches!(hidden(d.path(), "b.png.xmp").as_slice(), [h] if text(h) == older));
    }

    #[test]
    fn a_photo_that_gets_the_name_during_the_save_gets_no_edits_with_it() {
        // For a star and for a rotation, which notes the photo on its own.
        for turned in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let at = |n: &str| d.path().join(n);
            let p = at("a.cr3");
            // A rotation has to be able to tell which way up the photo was taken.
            for (n, plain) in [("a.cr3", "a photo"), ("c.cr3", "another photo")] {
                fs::write(at(n), if turned { turn::alone(6) } else { plain.into() }).unwrap();
            }
            fs::write(sidecar(&p), DEVELOPED).unwrap();
            let (name, first, second) = (p.clone(), at("b.cr3"), at("c.cr3"));
            instead(move |new, old| { fs::rename(&name, first)?; fs::rename(second, &name)?; stops_halfway(new, old) });
            let done = if turned { turn::turn(&p, true) } else { edit(&p, &[Edit::Rating(3)]).map(drop) };
            assert!(done.unwrap_err().contains(".bridgecraft-"), "turned: {turned}");
            edit(&p, &[Edit::Rating(2)]).unwrap();
            assert!(!fs::read_to_string(sidecar(&p)).unwrap().contains("+0.65"), "another photo got its edits, turned: {turned}");
            assert_eq!(hidden(d.path(), "a.xmp").len(), 1, "turned: {turned}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn older_tags_behind_a_link_never_replace_newer_ones() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.png");
        image::RgbImage::new(8, 8).save(&p).unwrap();
        let real = d.path().join("tags/b.txt");
        fs::create_dir(d.path().join("tags")).unwrap();
        fs::write(&real, xmp::edit(DEVELOPED, &Change { rating: Some(1), ..Change::default() }).unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, sidecar(&p)).unwrap();
        instead(|new, old| { instead(stops_halfway); fs::rename(new, old) });
        assert!(edit(&p, &[Edit::Rating(3)]).unwrap_err().contains(".bridgecraft-"));
        let tags = edit(&p, &[Edit::Label("Red".into())]).unwrap();
        assert_eq!((tags.rating, tags.label.as_str()), (3, "Red"));
    }

    #[test]
    fn a_put_back_that_failed_keeps_the_photo_it_was_noted_for() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n);
        let (cr3, dng) = (at("a.cr3"), at("a.dng"));
        for p in [&cr3, &dng] { fs::write(p, "a photo").unwrap() }
        // It can't get its name back as long as the folder isn't there.
        let left = StaysHidden { file: at("later/a.xmp"), hidden: at("kept.tmp") };
        fs::write(&left.hidden, DEVELOPED).unwrap();
        remember(&cr3, Look::at(&cr3), &left);
        assert!(edit(&dng, &[Edit::Label("Red".into())]).unwrap_err().contains("kept.tmp"));
        assert!(!sidecar(&dng).exists(), "saved as if there had been none");
        // Nothing is in the way any more.
        fs::create_dir(at("later")).unwrap();
        edit(&cr3, &[Edit::Rating(2)]).unwrap();
        assert!(!left.hidden.exists() && left.file.exists(), "the noted photo did not get its file back");
    }

    #[test]
    fn a_hidden_file_that_is_out_of_reach_is_not_forgotten() {
        let d = tempfile::tempdir().unwrap();
        let (trip, away) = (d.path().join("trip"), d.path().join("away"));
        fs::create_dir(&trip).unwrap();
        let p = trip.join("a.cr3");
        fs::write(&p, "a photo").unwrap();
        fs::write(sidecar(&p), DEVELOPED).unwrap();
        stopped_star(&p, 3);
        // As when a network drive is away for a while.
        fs::rename(&trip, &away).unwrap();
        assert!(edit(&p, &[Edit::Label("Red".into())]).is_err());
        fs::rename(&away, &trip).unwrap();
        edit(&p, &[Edit::Label("Red".into())]).unwrap();
        let s = fs::read_to_string(sidecar(&p)).unwrap();
        assert_eq!((xmp::read(&s).unwrap().label.as_str(), s.contains("+0.65"), hidden(&trip, "a.xmp").len()), ("Red", true, 0));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_is_still_held_stays_hidden_and_nothing_is_written() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.cr3");
        fs::write(&p, "a photo").unwrap();
        fs::write(sidecar(&p), DEVELOPED).unwrap();
        stopped_star(&p, 3);
        let kept = hidden(d.path(), "a.xmp").remove(0);
        // Read by others, but neither moved nor removed.
        let program = std::fs::OpenOptions::new().read(true).share_mode(1).open(&kept).unwrap();
        let e = edit(&p, &[Edit::Rating(4)]).unwrap_err();
        assert!(e.contains(&fsutil::name_of(&kept)) && !sidecar(&p).exists(), "{e}");
        drop(program);
        edit(&p, &[Edit::Rating(4)]).unwrap();
        let s = fs::read_to_string(sidecar(&p)).unwrap();
        assert_eq!((xmp::read(&s).unwrap().rating, s.contains("+0.65"), kept.exists()), (4, true, false));
    }

    #[test]
    fn what_is_written_beside_a_photo_does_not_change_it() {
        let d = tempfile::tempdir().unwrap();
        let jpg = d.path().join("c.jpg");
        image::RgbImage::new(8, 8).save(&jpg).unwrap();
        edit(&jpg, &[Edit::AddKeyword("sea".into())]).unwrap();
        for (name, edit) in [("a.cr3", Edit::Rating(3)), ("b.psd", Edit::Rating(3)), ("c.jpg", Edit::AddKeyword("sea".into()))] {
            let p = d.path().join(name);
            if !p.exists() { std::fs::write(&p, "a photo").unwrap() }
            assert_eq!(edit_seen(&p, &[edit]).unwrap().rewritten, None, "{name}");
        }
    }

    /// The app marks photos while other threads decode them, and every save replaces the file.
    #[test]
    fn a_photo_can_be_tagged_while_it_is_being_read() {
        use std::io::Read;
        const FIRST: usize = 4096;
        let d = tempfile::tempdir().unwrap();
        // Noise, so that neither format packs it into one read buffer.
        let img = image::RgbImage::from_fn(640, 480, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(2_246_822_519);
            image::Rgb([(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8])
        });
        for name in ["a.jpg", "b.png"] {
            let p = d.path().join(name);
            img.save(&p).unwrap();
            let old = fs::read(&p).unwrap();
            assert!(old.len() > 64 * 1024, "{name}: {} bytes", old.len());
            let mut reader = files::open(&p).unwrap();
            let mut got = vec![0; FIRST];
            reader.read_exact(&mut got).unwrap();
            edit(&p, &[Edit::Rating(-1)]).unwrap();
            reader.read_to_end(&mut got).unwrap();
            assert!(got == old, "{name}: the reader got something else than the old photo");
            assert_eq!(read(&p).unwrap().rating, -1, "{name}");
        }
    }
}
