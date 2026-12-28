//! Saved thumbnails go along when BridgeCraft rewrites or renames a photo.
use super::*;
use crate::tagger::Tagger;
use crate::thumbs::SHARP;
use bridgecraft_core::entry;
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
            for side in TIERS { shoot.kept().put(&shoot.at(name), side, &image::RgbaImage::from_pixel(BY_HAND, 60, image::Rgba([9, 9, 9, 255]))) }
        }
        shoot
    }
    fn at(&self, name: &str) -> PathBuf { self.photos.join(name) }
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
    fn shows_the_saved_ones(&self, names: &[&str]) {
        let mut b = self.open();
        for name in names {
            let p = self.at(name);
            let mut width = None;
            until(&mut b, "a thumbnail", |b| { if let Pic::Ready(t) = b.thumbs.get(&p, SHARP) { width = Some(t.resolution()[0] as u32) } width.is_some() });
            assert_eq!(width, Some(BY_HAND), "{name}");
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
    shoot.shows_the_saved_ones(&["a.jpg", "b.png"]);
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
