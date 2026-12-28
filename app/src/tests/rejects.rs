//! Marking and rejecting photos, and clearing the rejects. Every window here has a
//! Recycle Bin of its own: no test reaches the real one.
use super::*;
use bridgecraft_core::discard;
use egui::{Key, KeyboardShortcut, Modifiers};

/// Removes from the scratch folder what the Recycle Bin would have taken.
fn bin(files: &[PathBuf]) -> Result<(), String> {
    for (file, side) in discard::with_sidecars(files) {
        for p in [Some(file), side].into_iter().flatten() { fs::remove_file(p).map_err(|e| e.to_string())? }
    }
    Ok(())
}

/// The window on a folder with these files. RAW ones are only named, the others are pictures.
fn desk(files: &[&str]) -> (Scratch, Screen, Bridge) { desk_with(files, |_| {}) }
/// The same, after `first` has done something to the folder.
fn desk_with(files: &[&str], first: impl Fn(&Path)) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for n in files {
        if bridgecraft_core::entry::is_raw(&bridgecraft_core::entry::ext_of(Path::new(n))) { fs::write(dir.join(n), "raw").unwrap() } else { picture(&dir.join(n)) }
    }
    first(&dir);
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &dir, &home);
    b.to_bin = bin;
    settle_files(&mut b);
    s.rest(&mut b);
    (home, s, b)
}

fn path(home: &Scratch, name: &str) -> PathBuf { home.join("in").join(name) }
fn index(b: &Bridge, name: &str) -> usize { names(b).iter().position(|n| *n == name).expect("the file is there") }
fn pick(b: &mut Bridge, name: &str) { let i = index(b, name); b.act(Act::Pick(i)) }
/// Selects these. The first one is the current file.
fn pick_all(b: &mut Bridge, all: &[&str]) {
    let i: Vec<usize> = all.iter().map(|n| index(b, n)).collect();
    b.act(Act::PickAll(i.clone(), i[0]))
}
/// The rating that is shown.
fn shown(home: &Scratch, b: &Bridge, name: &str) -> i8 { b.files.tags_of(&path(home, name)).rating }
/// The rating in the file.
fn saved(home: &Scratch, name: &str) -> i8 { meta::read(&path(home, name)).unwrap().rating }
/// Gives the file a rating the way another app would.
fn rate_outside(p: &Path, rating: i8) { meta::edit(p, &[Edit::Rating(rating)]).unwrap(); }

#[test]
fn a_mark_is_there_before_it_is_saved() {
    let (home, _s, mut b) = desk(&["a.png", "b.png"]);
    pick(&mut b, "b.png");
    b.act(Act::Tag(Edit::Rating(-1)));
    assert_eq!((shown(&home, &b, "b.png"), b.tagger.pending), (-1, 1));
    b.files.refilter();
    let rejected = b.files.counts[&Facet::Rating].iter().find(|r| r.0 == "-1").map(|r| r.1);
    assert_eq!(rejected, Some(1), "{:?}", b.files.counts.get(&Facet::Rating));
    b.files.filter.toggle(Facet::Rating, "-1");
    b.files.refilter();
    assert_eq!(names(&b), ["b.png"]);
    settle(&mut b);
    assert_eq!((saved(&home, "b.png"), shown(&home, &b, "b.png"), b.files.waiting_marks()), (-1, -1, 0));
}

#[test]
fn a_failed_write_brings_the_old_mark_back() {
    let (home, _s, mut b) = desk_with(&["a.png", "b.png"], |d| rate_outside(&d.join("b.png"), 3));
    assert_eq!(shown(&home, &b, "b.png"), 3);
    fs::write(path(&home, "b.png"), "not a picture").unwrap();
    pick(&mut b, "b.png");
    b.act(Act::Tag(Edit::Rating(-1)));
    assert_eq!(shown(&home, &b, "b.png"), -1);
    let start = Instant::now();
    while b.tagger.pending > 0 { b.collect_tags(); assert!(start.elapsed() < WAIT); std::thread::sleep(Duration::from_millis(5)) }
    assert_eq!(shown(&home, &b, "b.png"), 3);
    assert!(b.message.starts_with("Couldn't tag b.png"), "{}", b.message);
}

#[test]
fn closing_right_after_marking_saves_every_mark() {
    let all = ["a.jpg", "b.jpg", "c.png", "d.png", "e.cr3", "f.jpg"];
    let (home, _s, mut b) = desk_with(&all, |d| rate_outside(&d.join("e.cr3"), 2));
    for (last, n) in [-1, 1, 2, 3, 4, 5].into_iter().zip(all) {
        pick(&mut b, n);
        for rating in [1, -1, 0, 2, last] { b.act(Act::Tag(Edit::Rating(rating))) }
    }
    drop(b);
    assert_eq!(all.map(|n| saved(&home, n)), [-1, 1, 2, 3, 4, 5]);
}
