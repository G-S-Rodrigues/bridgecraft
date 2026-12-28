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

fn key(k: Key, pressed: bool, repeat: bool) -> egui::Event { egui::Event::Key { key: k, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE } }
/// A key pressed and let go again, or else the next press would count as holding it.
fn tap(s: &Screen, b: &mut Bridge, k: KeyboardShortcut) {
    let event = |pressed| egui::Event::Key { key: k.logical_key, physical_key: None, pressed, repeat: false, modifiers: k.modifiers };
    s.frame(b, vec![event(true), event(false)]);
}
const X: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::X);

#[test]
fn x_rejects_and_takes_it_back() {
    let (home, s, mut b) = desk(&["a.png", "b.png"]);
    for view in ["grid", "filmstrip", "review"] {
        match view {
            "filmstrip" => b.act(Act::View(View::Filmstrip)),
            "review" => { b.act(Act::View(View::Thumbnails)); b.act(Act::Review(true)) }
            _ => {}
        }
        pick(&mut b, "a.png");
        s.rest(&mut b);
        for (from, rejected, back) in [(0, -1, 0), (3, -1, 0)] {
            b.act(Act::Tag(Edit::Rating(from)));
            tap(&s, &mut b, X);
            assert_eq!(shown(&home, &b, "a.png"), rejected, "{view}, from {from}");
            tap(&s, &mut b, X);
            assert_eq!(shown(&home, &b, "a.png"), back, "{view}, from {from}");
        }
        tap(&s, &mut b, X);
        tap(&s, &mut b, DIGITS[4]);
        assert_eq!(shown(&home, &b, "a.png"), 4, "{view}: a star on a rejected photo");
        tap(&s, &mut b, KeyboardShortcut::new(Modifiers::NONE, Key::F));
        assert_eq!((shown(&home, &b, "a.png"), b.message.as_str(), b.review), (4, "", view == "review"), "F does nothing");
    }
    assert!(s.rest(&mut b).iter().any(|t| t.text.contains("X reject")), "the hint of the large view");
    // With the keyboard in the search box.
    b.act(Act::Review(false));
    b.act(Act::Find);
    s.rest(&mut b);
    assert!(s.ctx.memory(|m| m.focused().is_some()));
    tap(&s, &mut b, X);
    assert_eq!(shown(&home, &b, "a.png"), 4);
}

/// The ways to reject: the key, the Label menu and the info panel.
fn reject_by(way: &str, s: &Screen, b: &mut Bridge) {
    match way {
        "X" => tap(s, b, X),
        "menu" => {
            s.click_text(b, "Label");
            let t = s.rest(b);
            let row = t.iter().find(|t| t.text == "Reject" && t.at.center().x < 900.0).expect("in the menu");
            s.click(b, row.at.center());
        }
        _ => {
            let t = s.rest(b);
            let row = t.iter().find(|t| t.text == "Reject" && t.at.center().x > 900.0).expect("in the panel");
            s.click(b, row.at.center());
        }
    }
}

#[test]
fn x_on_several_photos_rejects_them_all() {
    let all = ["a.png", "b.png", "c.png"];
    for way in ["X", "menu", "panel"] {
        let (home, s, mut b) = desk_with(&all, |d| { rate_outside(&d.join("a.png"), -1); rate_outside(&d.join("b.png"), 3) });
        pick_all(&mut b, &all);
        assert_eq!(current(&b), "a.png", "the rejected one is the current one");
        s.rest(&mut b);
        reject_by(way, &s, &mut b);
        assert_eq!(all.map(|n| shown(&home, &b, n)), [-1; 3], "{way}");
        settle(&mut b);
        assert_eq!(all.map(|n| saved(&home, n)), [-1; 3], "{way}");
        reject_by(way, &s, &mut b);
        assert_eq!(all.map(|n| shown(&home, &b, n)), [0; 3], "{way}: all were rejected");
        settle(&mut b);
        assert_eq!(all.map(|n| saved(&home, n)), [0; 3], "{way}");
    }
    // Only the selected ones.
    let (home, s, mut b) = desk_with(&all, |d| { rate_outside(&d.join("a.png"), -1); rate_outside(&d.join("b.png"), -1); rate_outside(&d.join("c.png"), 3) });
    pick_all(&mut b, &["a.png", "b.png"]);
    tap(&s, &mut b, X);
    settle(&mut b);
    assert_eq!(all.map(|n| saved(&home, n)), [0, 0, 3]);
}

#[test]
fn holding_x_marks_once() {
    let (home, s, mut b) = desk(&["a.png"]);
    pick(&mut b, "a.png");
    s.frame(&mut b, vec![key(Key::X, true, false)]);
    for _ in 0..3 { s.frame(&mut b, vec![key(Key::X, true, true)]); }
    s.frame(&mut b, vec![key(Key::X, false, false)]);
    assert_eq!(shown(&home, &b, "a.png"), -1);
}

#[test]
fn keys_of_one_frame_count_in_their_order() {
    let (home, s, mut b) = desk(&["a.png", "b.png", "c.png"]);
    let both = |k| [key(k, true, false), key(k, false, false)];
    pick(&mut b, "a.png");
    s.frame(&mut b, [both(Key::ArrowRight), both(Key::X)].concat());
    assert_eq!(["a.png", "b.png", "c.png"].map(|n| shown(&home, &b, n)), [0, -1, 0]);
    s.frame(&mut b, [both(Key::X), both(Key::ArrowRight), both(Key::X)].concat());
    assert_eq!(["a.png", "b.png", "c.png"].map(|n| shown(&home, &b, n)), [0, 0, -1]);
}

/// The assumption of this part, in the app: a photo is replaced while it is decoded.
#[test]
fn a_photo_is_marked_while_it_is_decoded() {
    use crate::thumbs::PREVIEW;
    let names = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"];
    let (home, _s, mut b) = desk_with(&[], |d| for n in names {
        image::RgbImage::from_fn(3000, 2000, |x, y| image::Rgb([(x / 12) as u8, (y / 8) as u8, 90])).save(d.join(n)).unwrap()
    });
    let all = names.map(|n| path(&home, n));
    let mut last = 0;
    let mut mark = |b: &mut Bridge| {
        last = if last == -1 { 0 } else { -1 };
        b.act(Act::SelectAll);
        b.act(Act::Tag(Edit::Rating(last)));
        last
    };
    let mut end;
    for round in 0..6 {
        if round > 0 { b.thumbs.clear_all() }
        for p in &all { b.thumbs.get(p, PREVIEW); }
        end = mark(&mut b);
        until(&mut b, "the pictures", |b| {
            if all.iter().any(|p| matches!(b.thumbs.get(p, PREVIEW), Pic::Loading)) {
                if b.tagger.pending == 0 { end = mark(b) }
                return false;
            }
            b.tagger.pending == 0
        });
        for (p, n) in all.iter().zip(names) { assert!(matches!(b.thumbs.get(p, PREVIEW), Pic::Ready(_)), "round {round}: the picture of {n} failed") }
        assert_eq!(b.message, "", "round {round}");
        for n in names { assert_eq!((shown(&home, &b, n), saved(&home, n)), (end, end), "round {round}: {n}") }
    }
}
