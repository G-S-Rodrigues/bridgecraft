//! Saved thumbnails go along when BridgeCraft rewrites or renames a photo.
use super::*;
use crate::tagger::Tagger;
use crate::thumbs::{SHARP, THUMB};
use bridgecraft_core::entry;
use bridgecraft_core::rename::Step;
use bridgecraft_core::kept::{Kept, MOST, TIERS};

/// The photos, and where the app keeps its things. Each photo has a saved thumbnail that was put
/// there by hand, so it is narrower than any made from the photo.
struct Shoot { photos: Scratch, home: Scratch }

/// The width of the thumbnails that were put there by hand. One made from these photos is 360.
const BY_HAND: u32 = 90;

impl Shoot {
    fn new(names: &[&str]) -> Shoot {
        let shoot = Shoot { photos: scratch(), home: scratch() };
        for name in names {
            picture(&shoot.at(name));
            shoot.save_by_hand(name, BY_HAND);
        }
        shoot
    }
    fn at(&self, name: &str) -> PathBuf { self.photos.join(name) }
    fn save_by_hand(&self, name: &str, width: u32) {
        for side in TIERS { self.kept().put(&self.at(name), side, &image::RgbaImage::from_pixel(width, 60, image::Rgba([9, 9, 9, 255]))) }
    }
    fn saved(&self) -> PathBuf { self.home.join("saved") }
    fn kept(&self) -> Kept { Kept::new(self.saved(), MOST) }
    /// How wide what is saved for this photo, as it is now, is.
    fn saved_width(&self, name: &str) -> Option<u32> { self.kept().get(&self.at(name), SHARP).map(|i| i.width()) }
    fn files(&self) -> usize { fs::read_dir(self.saved()).unwrap().count() }
    /// A window on the photos that keeps thumbnails.
    fn open(&self) -> Bridge {
        let setup = Setup { start: Some(self.photos.clone()), home: self.home.clone(), config: self.home.join("config"), thumbnails: Some(self.saved()), web: no_web(), drives: std::sync::Arc::new(NoDrives), updates: updates::none() };
        let mut b = Bridge::new(&egui::Context::default(), setup);
        settle(&mut b);
        b
    }
    /// Opens a window anew: these are shown from what was saved, and nothing is decoded for them.
    fn shows_the_saved_ones(&self, photos: &[(&str, u32)]) {
        let mut b = self.open();
        for &(name, saved) in photos {
            let p = self.at(name);
            let mut width = None;
            until(&mut b, "a thumbnail", |b| { if let Pic::Ready(t) = b.thumbs.get(&p, SHARP) { width = Some(t.resolution()[0] as u32) } width.is_some() });
            assert_eq!(width, Some(saved), "{name}");
        }
        assert_eq!(b.thumbs.decoded(), [], "nothing is decoded");
    }
}

#[test]
fn a_star_keeps_the_saved_thumbnail() {
    let shoot = Shoot::new(&["a.jpg", "b.png"]);
    let mut b = shoot.open();
    for edit in [Edit::Rating(3), Edit::Label("Red".into()), Edit::Rating(-1)] {
        for name in ["a.jpg", "b.png"] { b.mark(shoot.at(name), edit.clone()) }
    }
    settle(&mut b);
    for name in ["a.jpg", "b.png"] { assert_eq!(meta::read(&shoot.at(name)).unwrap().rating, -1, "{name}") }
    drop(b);
    shoot.shows_the_saved_ones(&[("a.jpg", BY_HAND), ("b.png", BY_HAND)]);
    assert_eq!(shoot.files(), 4, "and nothing of how they were before is left");
}

#[test]
fn a_star_given_just_before_closing_keeps_it_too() {
    let shoot = Shoot::new(&["a.jpg"]);
    let mut b = shoot.open();
    b.mark(shoot.at("a.jpg"), Edit::Rating(3));
    drop(b);
    assert_eq!(meta::read(&shoot.at("a.jpg")).unwrap().rating, 3);
    assert_eq!(shoot.saved_width("a.jpg"), Some(BY_HAND));
}

#[test]
fn a_rotated_photo_gets_a_new_one() {
    let shoot = Shoot::new(&["a.jpg"]);
    let mut b = shoot.open();
    b.tagger.turn(shoot.at("a.jpg"), true);
    settle(&mut b);
    assert_eq!(shoot.saved_width("a.jpg"), None);
    assert_eq!(shoot.files(), 0, "what was saved for it as it was is gone");
    drop(b);
    let (mut b, p, mut width) = (shoot.open(), shoot.at("a.jpg"), None);
    until(&mut b, "a new thumbnail", |b| { if let Pic::Ready(t) = b.thumbs.get(&p, THUMB) { width = Some(t.resolution()[0] as u32) } width.is_some() });
    assert_eq!(width, Some(240), "it is made from the photo as it is now");
}

/// The watcher goes by these, so that our own mark isn't taken for a change by another program.
#[test]
fn a_mark_says_what_is_on_the_disk_afterwards() {
    let d = scratch();
    let mut tagger = Tagger::new(&egui::Context::default());
    for name in ["a.jpg", "b.cr3"] {
        let p = d.join(name);
        if name == "a.jpg" { picture(&p) } else { fs::write(&p, "a photo").unwrap() }
        let before = entry::stamp(&p).unwrap();
        assert!(tagger.edit(p.clone(), Edit::Rating(3)));
        let done = tagger.done.recv_timeout(WAIT).unwrap();
        let stamps = done.stamps.unwrap();
        let after = entry::stamp(&p).unwrap();
        assert_eq!(stamps.looked_up, (before, after), "{name}");
        assert_eq!(stamps.written, (name == "a.jpg").then_some((before, after)), "{name}");
    }
}

/// Only Windows dates a downloaded photo anew while it takes the second stream over.
#[cfg(windows)]
#[test]
fn a_mark_on_a_downloaded_photo_says_what_is_on_the_disk_afterwards() {
    let d = scratch();
    let mut tagger = Tagger::new(&egui::Context::default());
    let p = d.join("c.jpg");
    picture(&p);
    fs::write(d.join("c.jpg:Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let before = entry::stamp(&p).unwrap();
    assert!(tagger.edit(p.clone(), Edit::Rating(3)));
    let stamps = tagger.done.recv_timeout(WAIT).unwrap().stamps.unwrap();
    assert_eq!(stamps.looked_up, (before, entry::stamp(&p).unwrap()), "what the watcher goes by");
    // The date of the file as it was written may differ from the one it has now.
    assert_eq!(stamps.written.map(|w| w.0), Some(before));
}

#[test]
fn a_failed_rename_leaves_the_saved_thumbnails() {
    let shoot = Shoot::new(&["a.jpg"]);
    let mut b = shoot.open();
    let steps = [("a.jpg", "b.jpg"), ("missing.jpg", "c.jpg")].map(|(from, to)| Step { from: shoot.at(from), to: shoot.at(to) });
    b.run_rename(steps.to_vec(), false);
    assert!(shoot.at("a.jpg").exists(), "{}", b.message);
    assert_eq!((shoot.saved_width("a.jpg"), shoot.files()), (Some(BY_HAND), 2));
}

#[test]
fn a_rename_keeps_the_saved_thumbnails() {
    let shoot = Shoot::new(&[]);
    // Of different sizes, so that each can be told from the others. So can their thumbnails.
    for (name, size, width) in [("a.png", 40, 90), ("b.png", 50, 91), ("c.png", 60, 92)] {
        image::RgbImage::from_fn(size, size, |x, y| image::Rgb([x as u8, y as u8, 90])).save(shoot.at(name)).unwrap();
        shoot.save_by_hand(name, width);
    }
    let mut b = shoot.open();
    b.mark(shoot.at("b.png"), Edit::Rating(3));
    settle(&mut b);
    let widths = |names: [&str; 3]| names.map(|n| shoot.saved_width(n));
    let each = [Some(90), Some(91), Some(92)];
    let steps = [("a.png", "b.png"), ("b.png", "c.png"), ("c.png", "d.png")].map(|(from, to)| Step { from: shoot.at(from), to: shoot.at(to) });
    b.run_rename(steps.to_vec(), false);
    assert!(shoot.at("d.png").exists() && !shoot.at("a.png").exists(), "{}", b.message);
    assert_eq!(widths(["b.png", "c.png", "d.png"]), each);
    settle_files(&mut b);
    b.act(Act::UndoRename);
    assert!(shoot.at("a.png").exists() && !shoot.at("d.png").exists(), "{}", b.message);
    assert_eq!(widths(["a.png", "b.png", "c.png"]), each);
    drop(b);
    shoot.shows_the_saved_ones(&[("a.png", 90), ("b.png", 91), ("c.png", 92)]);
    assert_eq!(shoot.files(), 6);
}

/// A decoding that began before is told apart by the store's count of changes.
#[test]
fn a_raw_rotation_and_a_failed_rename_are_counted_too() {
    let shoot = Shoot::new(&["a.jpg"]);
    let raw = shoot.at("b.nef");
    // A TIFF header that only says which way up the camera was.
    fs::write(&raw, b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0").unwrap();
    let mut b = shoot.open();
    let kept = b.thumbs.kept.clone().unwrap();
    let before = kept.changes();
    b.tagger.turn(raw.clone(), true);
    settle(&mut b);
    let turned = kept.changes();
    assert_ne!(turned, before, "after the rotation");
    let steps = [("a.jpg", "c.jpg"), ("missing.jpg", "d.jpg")].map(|(from, to)| Step { from: shoot.at(from), to: shoot.at(to) });
    b.run_rename(steps.to_vec(), false);
    assert!(shoot.at("a.jpg").exists(), "{}", b.message);
    assert_ne!(kept.changes(), turned, "after the rename");
}

/// A rotation of a RAW photo is only a note beside it, so its facts tell the window to make it again.
/// Without facts from before there is nothing to compare them with.
#[test]
fn a_raw_photo_rotated_before_it_was_read_is_made_again() {
    let shoot = Shoot::new(&["a.jpg"]);
    let [turned_here, read_first] = ["b.nef", "c.nef"].map(|n| shoot.at(n));
    // A TIFF header that only says which way up the camera was.
    for raw in [&turned_here, &read_first] { fs::write(raw, b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0").unwrap() }
    let mut b = shoot.open();
    for raw in [&turned_here, &read_first] { assert!(matches!(b.thumbs.noted(raw), Some(Some(_))), "noted when it was listed") }

    b.files.facts.clear();
    b.tagger.turn(turned_here.clone(), true);
    settle(&mut b);
    assert_eq!(b.thumbs.noted(&turned_here), Some(None), "made again after the rotation");

    // The folder's reader came after the write and before the writer's report: its facts have the new turn.
    b.files.facts.clear();
    bridgecraft_core::meta::turn::turn(&read_first, true).unwrap();
    b.tagger.reports.read_facts(&read_first);
    b.collect_tags();
    assert!(matches!(b.thumbs.noted(&read_first), Some(Some(_))), "the first facts alone say nothing");
    let done = crate::tagger::Done { path: read_first.clone(), ticket: 0, result: Ok(Default::default()), did: crate::tagger::Did::Turned, stamps: None };
    b.tagger.reports.tags.send(done).unwrap();
    b.collect_tags();
    assert_eq!(b.thumbs.noted(&read_first), Some(None), "made again also with the facts there before the report");
}
