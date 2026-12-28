//! Finished thumbnails, kept on this computer so that a folder seen before is quick to show.
//! They are small JPEGs that only this user can read. Their names don't say what they show,
//! and a photo that changes gets a new one, unless BridgeCraft made the change and the picture is
//! the same: then its thumbnails are carried along. The oldest go when there are too many.
use crate::disk as fs;
use crate::entry::{ext_of, is_raw, stamp, Stamp};
use crate::rename::Step;
use crate::{files, fsutil, library, meta::turn, pictures};
use image::{ImageFormat, RgbaImage};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::RwLock;
use std::time::SystemTime;

/// About 10,000 large thumbnails.
pub const MOST: u64 = 500 << 20;
/// How often to look whether there are too many.
const EVERY: u32 = 300;
const LARGEST: u64 = 4 << 20;
/// Goes up when pictures are made another way, so that old ones aren't used any more.
const VERSION: u32 = 2;

pub const THUMB: u32 = 360;
/// For large thumbnails and high-density screens.
pub const SHARP: u32 = 720;
/// The sizes that are kept.
pub const TIERS: [u32; 2] = [THUMB, SHARP];

/// `changes`: how often names or pictures changed, and whether names are changing right now.
pub struct Kept { dir: PathBuf, most: u64, made: AtomicU32, changes: RwLock<(u64, bool)> }
/// Names are changing until this is dropped, and nothing is saved meanwhile.
pub struct Renaming<'a>(&'a Kept);
impl Drop for Renaming<'_> { fn drop(&mut self) { self.0.count(Some(false)) } }

fn hash(what: &impl Hash) -> u64 { let mut h = DefaultHasher::new(); what.hash(&mut h); h.finish() }
/// All those of a photo begin the same, also when it was changed in between.
fn start(path: &Path) -> String { format!("{:016x}", hash(&(VERSION, path))) }
/// What a picture of this photo is called, made when it had this stamp and was to be turned so.
fn name(path: &Path, stamp: Stamp, turns: u8, side: u32) -> String {
    format!("{}{:016x}.jpg", start(path), hash(&(VERSION, path, stamp, turns, side)))
}
/// The quarter turns that a name of this photo can stand for: only a RAW photo is turned by asking.
fn turns_of(path: &Path) -> std::ops::Range<u8> { 0..if is_raw(&ext_of(path)) { 4 } else { 1 } }
fn ours(p: &Path) -> bool { p.extension().is_some_and(|e| e == "jpg") && p.file_stem().is_some_and(|s| s.len() == 32 && s.to_string_lossy().bytes().all(|b| b.is_ascii_hexdigit())) }

impl Kept {
    pub fn new(dir: PathBuf, most: u64) -> Kept { Kept { dir, most, made: AtomicU32::new(0), changes: RwLock::default() } }

    fn file(&self, path: &Path, side: u32) -> Option<PathBuf> { Some(self.dir.join(name(path, stamp(path)?, turn::beside(path), side))) }

    pub fn get(&self, path: &Path, side: u32) -> Option<RgbaImage> {
        let b = files::read(&self.file(path, side)?, LARGEST).ok()?;
        image::load_from_memory_with_format(&b, ImageFormat::Jpeg).ok().map(|i| i.into_rgba8())
    }

    /// Not one with see-through parts, which a JPEG can't have.
    pub fn put(&self, path: &Path, side: u32, img: &RgbaImage) {
        let Some(stamp) = stamp(path) else { return };
        self.put_with(path, stamp, turn::beside(path), side, img, self.changes())
    }

    /// To be asked before a photo is opened, and given to `put_with` with the picture made of it.
    pub fn changes(&self) -> u64 { self.changes.read().unwrap_or_else(|e| e.into_inner()).0 }

    /// Call it before a rename, and keep what it gives until the rename and `follow` are done.
    pub fn renaming(&self) -> Renaming<'_> { self.count(Some(true)); Renaming(self) }

    /// Waits for what is being written now, so that it is on the disk before anything is looked at.
    fn count(&self, renaming: Option<bool>) {
        let mut c = self.changes.write().unwrap_or_else(|e| e.into_inner());
        *c = (c.0 + 1, renaming.unwrap_or(c.1));
    }

    /// Keeps a picture made from the photo when it had this stamp. `turns` is what
    /// `turn::beside` said then, and `since` what `changes` said. Nothing is kept if a name or a
    /// picture changed after that, since the picture may be another one's.
    pub fn put_with(&self, path: &Path, stamp: Stamp, turns: u8, side: u32, img: &RgbaImage, since: u64) {
        if img.pixels().any(|p| p.0[3] < 255) { return }
        let file = self.dir.join(name(path, stamp, turns, side));
        let Ok(b) = pictures::jpeg(img.clone(), LARGEST as usize) else { return };
        if library::make_home(&file).is_err() { return }
        {
            // Held while writing: what counts a change waits, and then finds the file.
            let now = self.changes.read().unwrap_or_else(|e| e.into_inner());
            if *now != (since, false) { return }
            // Without room on the disk, it is made again next time.
            let _ = fsutil::replace_private(&file, &b);
        }
        if self.made.fetch_add(1, Ordering::Relaxed).is_multiple_of(EVERY) { self.tidy() }
    }

    /// BridgeCraft changed the file and not the picture: its thumbnails get their new names.
    pub fn carry(&self, from: (&Path, Stamp), to: (&Path, Stamp)) {
        // With a coarse clock and the same size there is nothing to do.
        if from == to { return }
        for side in TIERS {
            for turns in turns_of(from.0) {
                // What isn't there is skipped, and what can't be renamed is made again.
                let _ = fs::rename(self.dir.join(name(from.0, from.1, turns, side)).as_path(), self.dir.join(name(to.0, to.1, turns, side)).as_path());
            }
        }
    }

    /// These photos have new names. Call it after the rename.
    pub fn follow(&self, steps: &[Step]) {
        let steps: Vec<&Step> = steps.iter().filter(|s| s.from != s.to).collect();
        if steps.is_empty() { return }
        self.count(None);
        let starts: HashSet<String> = steps.iter().flat_map(|s| [start(&s.from), start(&s.to)]).collect();
        let there: HashSet<String> = fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| ours(p))
            .filter_map(|p| p.file_name()?.to_str().map(str::to_owned)).filter(|n| starts.contains(&n[..16])).collect();
        let saved: HashSet<&str> = there.iter().map(|n| &n[..16]).collect();
        let new_names: HashSet<&Path> = steps.iter().map(|s| s.to.as_path()).collect();
        let mut moves = Vec::new();
        for s in steps {
            // A photo without a thumbnail costs no look at the disk.
            if !saved.contains(start(&s.from).as_str()) { continue }
            let Some(stamp) = stamp(&s.to) else { continue };
            // Another photo has the old name now and looks the same from outside: whose thumbnail it is
            // can't be told, so it goes.
            if new_names.contains(s.from.as_path()) && crate::entry::stamp(&s.from) == Some(stamp) { continue }
            for side in TIERS {
                for turns in turns_of(&s.from) {
                    let old = name(&s.from, stamp, turns, side);
                    if there.contains(&old) { moves.push((old, name(&s.to, stamp, turns, side))) }
                }
            }
        }
        // Everything else under these names goes first. No new name is an old one now.
        let stays: HashSet<&String> = moves.iter().map(|m| &m.0).collect();
        for n in there.iter().filter(|n| !stays.contains(n)) { let _ = fs::remove_file(self.dir.join(n).as_path()); }
        for (old, new) in &moves { let _ = fs::rename(self.dir.join(old).as_path(), self.dir.join(new).as_path()); }
    }

    /// The photo was rotated: what was saved for it with these stamps isn't right any more. Of a
    /// RAW photo, whose turns are part of the names, nothing has to go.
    pub fn turned(&self, path: &Path, stamps: [Stamp; 2]) {
        self.count(None);
        if is_raw(&ext_of(path)) { return }
        for stamp in stamps {
            for side in TIERS { for turns in turns_of(path) { let _ = fs::remove_file(self.dir.join(name(path, stamp, turns, side)).as_path()); } }
        }
    }

    /// Only files of ours, whatever else is in the folder.
    fn all(&self) -> Vec<(SystemTime, u64, PathBuf)> {
        fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| ours(p))
            .filter_map(|p| { let (len, when) = stamp(&p)?; Some((when?, len, p)) }).collect()
    }
    fn tidy(&self) {
        let mut all = self.all();
        let mut total: u64 = all.iter().map(|a| a.1).sum();
        if total <= self.most { return }
        all.sort();
        for (_, len, p) in all {
            if total <= self.most / 10 * 9 { break }
            if fs::remove_file(&p).is_ok() { total -= len }
        }
    }
    /// Removes all of these photos', which left their place.
    pub fn forget(&self, photos: &[PathBuf]) {
        if photos.is_empty() { return }
        let gone: HashSet<String> = photos.iter().map(|p| start(p)).collect();
        for (_, _, p) in self.all() { if p.file_name().and_then(|n| n.to_str()?.get(..16)).is_some_and(|n| gone.contains(n)) { let _ = fs::remove_file(&p); } }
    }
    /// Removes all of them, and says how many bytes that was.
    pub fn clear(&self) -> u64 { self.all().into_iter().filter(|(_, _, p)| fs::remove_file(p).is_ok()).map(|a| a.1).sum() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn photo(p: &Path, shade: u8) -> RgbaImage { let i = RgbaImage::from_pixel(90, 60, image::Rgba([shade, 0, 0, 255])); image::DynamicImage::from(i.clone()).to_rgb8().save(p).unwrap(); i }

    #[test]
    fn a_thumbnail_is_there_again_until_the_photo_changes() {
        let d = tempfile::tempdir().unwrap();
        let (p, k) = (d.path().join("a.png"), Kept::new(d.path().join("kept"), MOST));
        let i = photo(&p, 200);
        assert!(k.get(&p, 90).is_none());
        k.put(&p, 90, &i);
        let again = Kept::new(d.path().join("kept"), MOST);
        assert!(again.get(&p, 90).unwrap().get_pixel(5, 5).0[0].abs_diff(200) < 4);
        assert!(again.get(&p, 360).is_none() && again.get(&d.path().join("b.png"), 90).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&d.path().join("kept")), mode(&k.all()[0].2)), (0o700, 0o600));
        }
        // One from before it was changed, and one of another photo.
        std::fs::write(&p, [std::fs::read(&p).unwrap(), vec![0, 0]].concat()).unwrap();
        k.put(&p, 90, &i);
        let other = d.path().join("other.png");
        k.put(&other, 90, &photo(&other, 9));
        assert_eq!(k.all().len(), 3);
        std::fs::remove_file(&p).unwrap();
        again.forget(std::slice::from_ref(&p));
        assert!(k.all().len() == 1 && k.get(&other, 90).is_some(), "nothing of a photo that is gone");
        std::fs::remove_file(&other).unwrap();
        again.forget(&[other]);
        photo(&p, 200);
        std::fs::write(&p, [std::fs::read(&p).unwrap(), vec![0]].concat()).unwrap();
        assert!(again.get(&p, 90).is_none());
        k.put(&p, 90, &RgbaImage::new(9, 9));
        assert!(k.get(&p, 90).is_none(), "a see-through one isn't kept");
    }

    fn store(d: &tempfile::TempDir) -> Kept { Kept::new(d.path().join("kept"), MOST) }
    /// A photo file of this many bytes, last changed at the same moment as every other one, with a
    /// thumbnail of this shade.
    fn shot(k: &Kept, p: &Path, bytes: usize, shade: u8) {
        std::fs::write(p, vec![0; bytes]).unwrap();
        dated(p);
        for side in TIERS { k.put(p, side, &RgbaImage::from_pixel(90, 60, image::Rgba([shade, 0, 0, 255]))) }
    }
    fn dated(p: &Path) { std::fs::File::options().write(true).open(p).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000)).unwrap() }
    /// The shade of its thumbnails, which both sizes have to agree on.
    fn shade(k: &Kept, p: &Path) -> Option<u8> {
        let [small, large] = TIERS.map(|side| k.get(p, side).map(|i| i.get_pixel(5, 5).0[0]));
        assert_eq!(small, large);
        small.map(|s| (s + 5) / 10 * 10)
    }
    fn step(d: &Path, from: &str, to: &str) -> Step { Step { from: d.join(from), to: d.join(to) } }
    /// As a rename does, so that two photos can change places.
    fn renamed(steps: &[Step]) {
        for (n, s) in steps.iter().enumerate() { std::fs::rename(&s.from, s.from.with_file_name(format!("on the way {n}"))).unwrap() }
        for (n, s) in steps.iter().enumerate() { std::fs::rename(s.from.with_file_name(format!("on the way {n}")), &s.to).unwrap() }
    }

    #[test]
    fn a_thumbnail_goes_along_with_a_new_stamp() {
        let d = tempfile::tempdir().unwrap();
        let (k, p) = (store(&d), d.path().join("a.jpg"));
        shot(&k, &p, 10, 100);
        let before = stamp(&p).unwrap();
        std::fs::write(&p, [1; 20]).unwrap();
        k.carry((&p, before), (&p, stamp(&p).unwrap()));
        assert_eq!((shade(&k, &p), k.all().len()), (Some(100), 2));
        // A coarse clock can give the same stamp: then nothing happens, and nothing is lost.
        let now = stamp(&p).unwrap();
        k.carry((&p, now), (&p, now));
        assert_eq!((shade(&k, &p), k.all().len()), (Some(100), 2));
    }

    #[test]
    fn a_raw_photo_keeps_its_turn() {
        let d = tempfile::tempdir().unwrap();
        let (k, p, to) = (store(&d), d.path().join("a.nef"), d.path().join("b.nef"));
        std::fs::write(&p, turn::alone(1)).unwrap();
        turn::turn(&p, true).unwrap();
        assert_eq!(turn::beside(&p), 1);
        k.put(&p, THUMB, &RgbaImage::from_pixel(9, 9, image::Rgba([9, 9, 9, 255])));
        renamed(&[step(d.path(), "a.nef", "b.nef"), step(d.path(), "a.xmp", "b.xmp")]);
        k.follow(&[step(d.path(), "a.nef", "b.nef")]);
        assert!(k.get(&to, THUMB).is_some());
    }

    #[test]
    fn thumbnails_follow_a_swap_and_a_row() {
        let d = tempfile::tempdir().unwrap();
        let k = store(&d);
        let at = |n: &str| d.path().join(n);
        for (name, bytes, shade) in [("a.jpg", 10, 30), ("b.jpg", 20, 60), ("c.jpg", 30, 90), ("d.jpg", 40, 120)] { shot(&k, &at(name), bytes, shade) }
        let steps = [("a.jpg", "b.jpg"), ("b.jpg", "a.jpg"), ("c.jpg", "d.jpg"), ("d.jpg", "e.jpg")].map(|(from, to)| step(d.path(), from, to));
        renamed(&steps);
        k.follow(&steps);
        let shades = |names: [&str; 4]| names.map(|n| shade(&k, &at(n)));
        assert_eq!(shades(["a.jpg", "b.jpg", "d.jpg", "e.jpg"]), [Some(60), Some(30), Some(90), Some(120)]);
        let back = crate::rename::undo(&steps);
        renamed(&back);
        k.follow(&back);
        assert_eq!(shades(["a.jpg", "b.jpg", "c.jpg", "d.jpg"]), [Some(30), Some(60), Some(90), Some(120)]);
        assert_eq!(k.all().len(), 8);
    }

    #[test]
    fn photos_that_look_alike_from_outside_get_none() {
        let d = tempfile::tempdir().unwrap();
        let (k, a, b) = (store(&d), d.path().join("a.jpg"), d.path().join("b.jpg"));
        shot(&k, &a, 10, 30);
        shot(&k, &b, 10, 60);
        let steps = [step(d.path(), "a.jpg", "b.jpg"), step(d.path(), "b.jpg", "a.jpg")];
        renamed(&steps);
        k.follow(&steps);
        assert_eq!((shade(&k, &a), shade(&k, &b), k.all().len()), (None, None, 0));
    }

    #[test]
    fn a_picture_saved_during_a_rename_is_not_given_to_another_photo() {
        let d = tempfile::tempdir().unwrap();
        let k = store(&d);
        let at = |n: &str| d.path().join(n);
        for n in ["a.jpg", "b.jpg"] { std::fs::write(at(n), [0; 10]).unwrap(); dated(&at(n)) }
        let steps = [step(d.path(), "a.jpg", "b.jpg"), step(d.path(), "b.jpg", "c.jpg")];
        renamed(&steps);
        // A decoder finishes the photo that is called b by now, before the store hears of the rename.
        for side in TIERS { k.put(&at("b.jpg"), side, &RgbaImage::from_pixel(90, 60, image::Rgba([30, 0, 0, 255]))) }
        k.follow(&steps);
        assert_eq!(shade(&k, &at("c.jpg")), None);
    }

    #[test]
    fn nothing_is_left_of_a_name() {
        let d = tempfile::tempdir().unwrap();
        let k = store(&d);
        let at = |n: &str| d.path().join(n);
        // A photo that was deleted, one that was changed since its thumbnail, and two that stay.
        shot(&k, &at("b.jpg"), 10, 30);
        std::fs::remove_file(at("b.jpg")).unwrap();
        shot(&k, &at("a.jpg"), 20, 60);
        shot(&k, &at("a.jpg"), 25, 90);
        shot(&k, &at("other.jpg"), 30, 120);
        shot(&k, &at("same.jpg"), 40, 150);
        assert_eq!(k.all().len(), 10);
        let steps = [step(d.path(), "a.jpg", "b.jpg")];
        renamed(&steps);
        k.follow(&[steps[0].clone(), step(d.path(), "same.jpg", "same.jpg")]);
        assert_eq!((shade(&k, &at("b.jpg")), shade(&k, &at("other.jpg")), shade(&k, &at("same.jpg"))), (Some(90), Some(120), Some(150)));
        assert_eq!(k.all().len(), 6);
    }

    #[test]
    fn a_picture_is_kept_for_the_photo_it_was_made_from() {
        let d = tempfile::tempdir().unwrap();
        let (k, p) = (store(&d), d.path().join("a.jpg"));
        let img = RgbaImage::from_pixel(9, 9, image::Rgba([9, 9, 9, 255]));
        std::fs::write(&p, "old").unwrap();
        let old = stamp(&p).unwrap();
        std::fs::write(&p, "the new one").unwrap();
        k.put_with(&p, old, 0, THUMB, &img, k.changes());
        assert!(k.get(&p, THUMB).is_none(), "made from the file as it was");
        k.put_with(&p, stamp(&p).unwrap(), 1, THUMB, &img, k.changes());
        assert!(k.get(&p, THUMB).is_none(), "made while it was to be turned another way");
        k.put_with(&p, stamp(&p).unwrap(), 0, THUMB, &img, k.changes());
        assert!(k.get(&p, THUMB).is_some());
    }

    #[test]
    fn a_rotation_within_one_tick_of_the_clock() {
        let d = tempfile::tempdir().unwrap();
        let (k, p, other) = (store(&d), d.path().join("a.jpg"), d.path().join("b.jpg"));
        shot(&k, &p, 10, 30);
        shot(&k, &other, 10, 60);
        let before = stamp(&p).unwrap();
        std::fs::write(&p, [7; 10]).unwrap();
        dated(&p);
        k.turned(&p, [before, stamp(&p).unwrap()]);
        assert_eq!((shade(&k, &p), shade(&k, &other), k.all().len()), (None, Some(60), 2));
    }

    /// Saves as a decoder does that began when the store had counted `since` changes, and says
    /// whether the picture is there.
    fn saves(k: &Kept, p: &Path, since: u64) -> bool {
        k.put_with(p, stamp(p).unwrap(), turn::beside(p), THUMB, &RgbaImage::from_pixel(9, 9, image::Rgba([9, 9, 9, 255])), since);
        let there = k.get(p, THUMB).is_some();
        k.clear();
        there
    }

    #[test]
    fn what_was_decoded_before_a_rotation_or_a_rename_is_not_saved() {
        let d = tempfile::tempdir().unwrap();
        let (k, p, raw) = (store(&d), d.path().join("a.jpg"), d.path().join("a.nef"));
        for p in [&p, &raw] { std::fs::write(p, [0; 10]).unwrap(); dated(p) }
        // Within one tick of the clock the stamp stays. A RAW photo's stays always.
        for p in [&p, &raw] {
            let since = k.changes();
            k.turned(p, [stamp(p).unwrap(); 2]);
            assert_eq!((saves(&k, p, since), saves(&k, p, k.changes())), (false, true), "{p:?}");
        }
        let since = k.changes();
        k.follow(&[step(d.path(), "b.jpg", "c.jpg")]);
        assert_eq!((saves(&k, &p, since), saves(&k, &p, k.changes())), (false, true));
    }

    #[test]
    fn nothing_is_saved_while_names_change() {
        let d = tempfile::tempdir().unwrap();
        let (k, p) = (store(&d), d.path().join("a.jpg"));
        std::fs::write(&p, [0; 10]).unwrap();
        let before = k.changes();
        let renaming = k.renaming();
        let during = k.changes();
        assert!(!saves(&k, &p, during), "the names may be on their way");
        drop(renaming);
        assert_eq!([before, during, k.changes()].map(|since| saves(&k, &p, since)), [false, false, true]);
    }

    #[test]
    fn the_oldest_go_first_and_nothing_else_does() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("kept");
        let k = Kept::new(dir.clone(), 4000);
        std::fs::create_dir(&dir).unwrap();
        for n in ["mine.jpg", "0123456789abcdef0123456789abcdef.txt"] { std::fs::write(dir.join(n), vec![0; 9000]).unwrap() }
        for n in 0..6u64 {
            let f = dir.join(format!("{n:032x}.jpg"));
            std::fs::write(&f, vec![0; 1000]).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + n)).unwrap();
        }
        k.tidy();
        let mut left: Vec<String> = k.all().iter().map(|a| a.2.file_stem().unwrap().to_string_lossy()[30..].to_owned()).collect();
        left.sort();
        assert_eq!(left, ["03", "04", "05"]);
        assert_eq!((k.clear(), k.all().len(), std::fs::read_dir(&dir).unwrap().count()), (3000, 0, 2));
    }
}
