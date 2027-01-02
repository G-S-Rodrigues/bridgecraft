//! Marking and rejecting photos, and clearing the rejects. Every window here has a
//! Recycle Bin of its own: no test reaches the real one.
use super::*;
use bridgecraft_core::discard;
use bridgecraft_core::entry::Entry;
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
const R: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::R);

#[test]
fn r_rejects_and_takes_it_back() {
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
            tap(&s, &mut b, R);
            assert_eq!(shown(&home, &b, "a.png"), rejected, "{view}, from {from}");
            tap(&s, &mut b, R);
            assert_eq!(shown(&home, &b, "a.png"), back, "{view}, from {from}");
        }
        tap(&s, &mut b, R);
        tap(&s, &mut b, DIGITS[4]);
        assert_eq!(shown(&home, &b, "a.png"), 4, "{view}: a star on a rejected photo");
        tap(&s, &mut b, KeyboardShortcut::new(Modifiers::NONE, Key::F));
        assert_eq!((shown(&home, &b, "a.png"), b.message.as_str(), b.review), (4, "", view == "review"), "F does nothing");
    }
    // With the keyboard in the search box.
    b.act(Act::Review(false));
    b.act(Act::Find);
    s.rest(&mut b);
    assert!(s.ctx.memory(|m| m.focused().is_some()));
    tap(&s, &mut b, R);
    assert_eq!(shown(&home, &b, "a.png"), 4);
}

/// What one key does, pressed or let go.
fn press_of(k: Key, modifiers: Modifiers, pressed: bool, repeat: bool) -> egui::Event { egui::Event::Key { key: k, physical_key: None, pressed, repeat, modifiers } }

#[test]
fn only_r_rejects() {
    for view in ["grid", "filmstrip", "review"] {
        let (home, s, mut b) = desk(&["a.png", "b.png"]);
        pick(&mut b, "a.png");
        match view {
            "filmstrip" => b.act(Act::View(View::Filmstrip)),
            "review" => b.act(Act::Review(true)),
            _ => {}
        }
        s.rest(&mut b);
        let nothing = |b: &mut Bridge, what: &str| {
            settle(b);
            assert_eq!((shown(&home, b, "a.png"), saved(&home, "a.png"), b.message.as_str()), (0, 0, ""), "{view}: {what}");
        };
        tap(&s, &mut b, KeyboardShortcut::new(Modifiers::NONE, Key::X));
        nothing(&mut b, "X");

        // Ctrl+R lists the folder again.
        b.watcher.rest();
        picture(&path(&home, "new.png"));
        tap(&s, &mut b, keys_of(Command::Refresh));
        settle_files(&mut b);
        assert!(names(&b).contains(&"new.png"), "{view}: Ctrl+R refreshes");
        pick(&mut b, "a.png");
        s.rest(&mut b);
        nothing(&mut b, "Ctrl+R");

        // Held, also when Ctrl is let go first and R goes on.
        s.frame(&mut b, vec![press_of(Key::R, Modifiers::COMMAND, true, false)]);
        s.frame(&mut b, vec![press_of(Key::R, Modifiers::COMMAND, true, true)]);
        for _ in 0..2 { s.frame(&mut b, vec![press_of(Key::R, Modifiers::NONE, true, true)]); }
        s.frame(&mut b, vec![press_of(Key::R, Modifiers::NONE, false, false)]);
        pick(&mut b, "a.png");
        s.rest(&mut b);
        nothing(&mut b, "a held Ctrl+R");
        tap(&s, &mut b, KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::R));
        pick(&mut b, "a.png");
        s.rest(&mut b);
        nothing(&mut b, "Ctrl+Shift+R");

        b.forms.dialog = Dialog::Rename;
        s.rest(&mut b);
        tap(&s, &mut b, R);
        nothing(&mut b, "with the Rename window open");
        b.forms.dialog = Dialog::None;
        s.rest(&mut b);
        s.ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
        egui::Popup::open_id(&s.ctx, egui::Id::unique("a menu"));
        tap(&s, &mut b, R);
        nothing(&mut b, "with a menu open");
        egui::Popup::close_all(&s.ctx);
        s.rest(&mut b);

        s.frame(&mut b, vec![press_of(Key::R, Modifiers::NONE, true, false)]);
        for _ in 0..3 { s.frame(&mut b, vec![press_of(Key::R, Modifiers::NONE, true, true)]); }
        s.frame(&mut b, vec![press_of(Key::R, Modifiers::NONE, false, false)]);
        assert_eq!(shown(&home, &b, "a.png"), -1, "{view}: a held R marks once");

        b.forms.dialog = Dialog::Keys;
        let t = s.rest(&mut b);
        let beside = t.iter().filter(|t| t.text == "Reject").any(|name| t.iter().any(|key| key.text == "R" && (key.at.center().y - name.at.center().y).abs() < 6.0));
        assert!(beside, "{view}: the window with the shortcuts shows R beside Reject");
    }
}

/// The ways to reject: the key, the Label menu and the info panel.
fn reject_by(way: &str, s: &Screen, b: &mut Bridge) {
    match way {
        "R" => tap(s, b, R),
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
fn r_on_several_photos_rejects_them_all() {
    let all = ["a.png", "b.png", "c.png"];
    for way in ["R", "menu", "panel"] {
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
    tap(&s, &mut b, R);
    settle(&mut b);
    assert_eq!(all.map(|n| saved(&home, n)), [0, 0, 3]);
}

#[test]
fn holding_r_marks_once() {
    let (home, s, mut b) = desk(&["a.png"]);
    pick(&mut b, "a.png");
    s.frame(&mut b, vec![key(Key::R, true, false)]);
    for _ in 0..3 { s.frame(&mut b, vec![key(Key::R, true, true)]); }
    s.frame(&mut b, vec![key(Key::R, false, false)]);
    assert_eq!(shown(&home, &b, "a.png"), -1);
}

#[test]
fn keys_of_one_frame_count_in_their_order() {
    let (home, s, mut b) = desk(&["a.png", "b.png", "c.png"]);
    let both = |k| [key(k, true, false), key(k, false, false)];
    pick(&mut b, "a.png");
    s.frame(&mut b, [both(Key::ArrowRight), both(Key::R)].concat());
    assert_eq!(["a.png", "b.png", "c.png"].map(|n| shown(&home, &b, n)), [0, -1, 0]);
    s.frame(&mut b, [both(Key::R), both(Key::ArrowRight), both(Key::R)].concat());
    assert_eq!(["a.png", "b.png", "c.png"].map(|n| shown(&home, &b, n)), [0, 0, -1]);
}

/// The assumption of this part, in the app: a photo is replaced while it is decoded.
/// The PNG shows it, since its decoder reads from the open file as it goes.
#[test]
fn a_photo_is_marked_while_it_is_decoded() {
    use crate::thumbs::PREVIEW;
    let names = ["a.jpg", "b.png"];
    let (home, _s, mut b) = desk_with(&[], |d| for n in names {
        image::RgbImage::from_fn(1200, 800, |x, y| image::Rgb([x as u8, y as u8, 90])).save(d.join(n)).unwrap()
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
    // Writes that came back while the PNG was still decoded.
    let mut during = 0;
    for round in 0..6 {
        if round > 0 { b.thumbs.clear_all() }
        for p in &all { b.thumbs.get(p, PREVIEW); }
        end = mark(&mut b);
        until(&mut b, "the pictures", |b| {
            if b.tagger.pending == 0 {
                // A picture that is still loading now was so when the writes came back.
                b.thumbs.update(&egui::Context::default());
                if matches!(b.thumbs.get(&all[1], PREVIEW), Pic::Loading) { during += 1 }
            }
            if all.iter().any(|p| matches!(b.thumbs.get(p, PREVIEW), Pic::Loading)) {
                if b.tagger.pending == 0 { end = mark(b) }
                return false;
            }
            b.tagger.pending == 0
        });
        for (p, n) in all.iter().zip(names) { assert!(matches!(b.thumbs.get(p, PREVIEW), Pic::Ready(_)), "round {round}: the picture of {n} failed") }
        assert_eq!(b.message, "", "round {round}");
        for n in names { assert_eq!((shown(&home, &b, n), saved(&home, n)), (end, end), "round {round}: {n}") }
        if during > 0 { break }
    }
    assert!(during > 0, "no write came back while the PNG was decoded");
}

fn button_text(n: &str) -> String { format!("Move {n} rejected to the {}", crate::text::trash_name()) }
fn says(t: &[Text], what: &str) -> bool { t.iter().any(|t| t.text == what) }

#[test]
fn the_button_says_how_many_are_rejected() {
    let (home, mut s, mut b) = desk(&["a.png", "b.png", "c.png"]);
    b.look.left_bottom = crate::app::FILTER;
    assert!(!s.rest(&mut b).iter().any(|t| t.text.contains("rejected to the")), "nothing is rejected");
    pick_all(&mut b, &["a.png", "b.png"]);
    b.act(Act::Reject);
    settle(&mut b);
    for size in [vec2(820.0, 520.0), vec2(1360.0, 860.0)] {
        s.size = size;
        // In the smallest window the filters show a few rows at a time, so they are scrolled to it.
        s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(100.0, size.y - 60.0))]);
        let whole = |t: &Text| t.text == button_text("2") && t.clip.expand(0.5).contains_rect(t.at);
        let found = (0..30).any(|_| {
            if s.rest(&mut b).iter().any(whole) { return true }
            s.frame(&mut b, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -12.0), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel }]);
            false
        });
        assert!(found, "no whole button at {size:?}");
    }
    // One's own filter hides them.
    b.files.filter.toggle(Facet::Rating, "0");
    b.files.refilter();
    assert_eq!(names(&b), ["c.png"]);
    assert!(says(&s.rest(&mut b), &button_text("2")));
    b.files.filter.clear();
    b.files.refilter();

    b.act(Act::NewCollection("Best".into()));
    b.act(Act::Go(Place::Collection("Best".into())));
    settle_files(&mut b);
    assert!(!s.rest(&mut b).iter().any(|t| t.text.contains("rejected to the")), "a collection");
    b.act(Act::Back);
    settle_files(&mut b);
    assert!(says(&s.rest(&mut b), &button_text("2")));
    b.act(Act::Inside(true));
    settle_files(&mut b);
    assert!(!s.rest(&mut b).iter().any(|t| t.text.contains("rejected to the")), "with subfolders");
    b.act(Act::Inside(false));
    settle_files(&mut b);

    // One that got damaged since.
    b.files.take_problem(path(&home, "a.png"), u64::MAX / 2, "damaged".into());
    b.files.refilter();
    assert!(says(&s.rest(&mut b), &button_text("1")));

    let one = b.files.entries[0].clone();
    let many: Vec<Entry> = (0..1000).map(|n| Entry { path: path(&home, &format!("{n}.jpg")), name: format!("{n}.jpg"), ..one.clone() }).collect();
    b.files.replace(many.clone());
    for e in &many {
        b.files.take_facts(e.path.clone(), u64::MAX / 2, Default::default());
        b.files.take_tags(e.path.clone(), u64::MAX / 2, bridgecraft_core::xmp::Tags { rating: -1, ..Default::default() });
    }
    b.files.refilter();
    assert!(says(&s.rest(&mut b), &button_text("1\u{a0}000")));
}

#[test]
fn clearing_waits_until_all_is_read_and_saved() {
    let (home, _s, mut b) = desk_with(&["a.png", "b.png"], |d| rate_outside(&d.join("a.png"), -1));
    let all = b.files.entries.clone();
    let mut more = all.clone();
    more.push(Entry { path: path(&home, "new.png"), name: "new.png".into(), ..all[0].clone() });
    b.files.replace(more);
    b.act(Act::AskRejects);
    assert_eq!((b.forms.dialog, b.message.as_str()), (Dialog::None, "1 file is still to be read. Try again in a moment, or refresh if it stays so"));

    b.files.replace(all);
    pick(&mut b, "b.png");
    b.act(Act::Tag(Edit::Rating(2)));
    b.act(Act::AskRejects);
    assert_eq!((b.forms.dialog, b.message.as_str()), (Dialog::None, "Still saving tags. Try again in a moment."));
    settle(&mut b);

    b.patience.files = Duration::ZERO;
    // The new list never comes, so the folder is still being opened when the question is asked.
    let _list = b.open.listing_by_hand(bridgecraft_core::library::Source::Folder(home.join("in")), b.look.hidden_files, vec![]);
    b.act(Act::Refresh);
    b.act(Act::AskRejects);
    assert_eq!(b.forms.dialog, Dialog::None);
    assert!(b.message.starts_with("Opening "), "{}", b.message);
}

#[test]
fn clearing_asks_first() {
    let (home, s, mut b) = desk_with(&["a.png", "b.png", "c.png"], |d| for n in ["a.png", "b.png"] { rate_outside(&d.join(n), -1) });
    b.look.left_bottom = crate::app::FILTER;
    s.click_text(&mut b, &button_text("2"));
    assert_eq!(b.forms.dialog, Dialog::Rejects);
    let t = s.rest(&mut b);
    let question = format!("Move 2 rejected items from in to the {}?", crate::text::trash_name());
    for what in [question.as_str(), "Rejected files that filters hide are included."] { assert!(says(&t, what), "{what}: {:?}", t.iter().map(|t| &t.text).collect::<Vec<_>>()) }
    s.click_text(&mut b, "Cancel");
    assert_eq!(b.forms.dialog, Dialog::None);
    assert!(["a.png", "b.png", "c.png"].iter().all(|n| path(&home, n).exists()));
}

/// Answers the question with yes, and waits for the moving to end. No frame in between, so the
/// window learns of nothing that happened outside.
fn yes(b: &mut Bridge) {
    b.act(Act::BinRejects);
    until(b, "moved", |b| !b.moving.is_busy());
}
fn left(home: &Scratch) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(home.join("in")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| !n.starts_with('.')).collect();
    all.sort();
    all
}

#[test]
fn every_reject_goes_with_its_sidecar() {
    let all = ["a.jpg", "b.png", "c.png", "1.cr3", "1.dng", "2.cr3", "2.jpg"];
    let (home, s, mut b) = desk_with(&all, |d| {
        for n in ["a.jpg", "b.png", "1.cr3", "2.cr3"] { rate_outside(&d.join(n), -1) }
        rate_outside(&d.join("c.png"), 2);
        rate_outside(&d.join("2.jpg"), 3);
    });
    b.look.left_bottom = crate::app::FILTER;
    b.files.filter.toggle(Facet::Rating, "3");
    b.files.refilter();
    assert_eq!(names(&b), ["2.jpg"], "the rejects are hidden");
    s.click_text(&mut b, &button_text("5"));
    // The question's button, under its title of the same words.
    let words = format!("Move to {}", crate::text::trash_name());
    let t = s.rest(&mut b);
    let at = t.iter().rev().find(|t| t.text == words).expect("the button").at.center();
    s.click(&mut b, at);
    until(&mut b, "moved", |b| !b.moving.is_busy());
    assert_eq!(left(&home), ["2.jpg", "c.png"]);
    assert_eq!((saved(&home, "2.jpg"), saved(&home, "c.png")), (3, 2));
    assert_eq!(b.message, format!("Moved 5 items to the {}", crate::text::trash_name()));
}

#[test]
fn only_what_is_still_rejected_goes() {
    let three = |d: &Path| for n in ["a.png", "b.png", "c.png"] { rate_outside(&d.join(n), -1) };
    let gone = format!("Moved 2 items to the {}. 1 stayed: no longer rejected, or can't be read", crate::text::trash_name());
    for refresh in [false, true] {
        let (home, _s, mut b) = desk_with(&["a.png", "b.png", "c.png", "d.png"], three);
        if refresh {
            rate_outside(&path(&home, "c.png"), 4);
            b.act(Act::Refresh);
        }
        b.act(Act::AskRejects);
        assert_eq!((b.forms.dialog, b.forms.rejects.len()), (Dialog::Rejects, 3), "refresh: {refresh}");
        if !refresh { rate_outside(&path(&home, "c.png"), 4) }
        // Rejected after the question: not one of those asked about.
        pick(&mut b, "d.png");
        b.act(Act::Tag(Edit::Rating(-1)));
        let start = Instant::now();
        while b.tagger.pending > 0 { b.collect_tags(); assert!(start.elapsed() < WAIT); std::thread::sleep(Duration::from_millis(1)) }
        yes(&mut b);
        assert_eq!(left(&home), ["c.png", "d.png"], "refresh: {refresh}");
        assert_eq!((saved(&home, "c.png"), saved(&home, "d.png")), (4, -1));
        assert_eq!(b.message, gone, "refresh: {refresh}");
    }
    // Two RAW files that are rejected through one sidecar.
    let (home, _s, mut b) = desk_with(&["1.cr3", "1.dng"], |d| rate_outside(&d.join("1.cr3"), -1));
    b.act(Act::AskRejects);
    assert_eq!(b.forms.rejects.len(), 2);
    rate_outside(&path(&home, "1.dng"), 3);
    yes(&mut b);
    assert_eq!(left(&home), ["1.cr3", "1.dng", "1.xmp"]);
    assert_eq!(b.message, format!("Moved 0 items to the {}. 2 stayed: no longer rejected, or can't be read", crate::text::trash_name()));
}

#[test]
fn a_locked_file_stops_the_clearing() {
    let all = ["a.png", "b.png", "c.png", "d.png"];
    let (home, _s, mut b) = desk_with(&all, |d| for n in all { rate_outside(&d.join(n), -1) });
    b.to_bin = |files| if files[0].ends_with("c.png") { Err("c.png: it is locked".into()) } else { bin(files) };
    b.act(Act::AskRejects);
    yes(&mut b);
    assert_eq!(left(&home), ["c.png", "d.png"]);
    assert_eq!(b.message, format!("Moved 2 items to the {}. Couldn't move c.png: it is locked", crate::text::trash_name()));
}

#[test]
fn going_elsewhere_closes_the_question() {
    let (home, _s, mut b) = desk_with(&["a.png"], |d| { rate_outside(&d.join("a.png"), -1); fs::create_dir(d.join("sub")).unwrap() });
    b.act(Act::AskRejects);
    assert_eq!((b.forms.dialog, b.forms.rejects.len()), (Dialog::Rejects, 1));
    b.act(Act::Go(Place::Folder(path(&home, "sub"))));
    assert_eq!((b.forms.dialog, b.forms.rejects.len()), (Dialog::None, 0));
    b.act(Act::BinRejects);
    settle_files(&mut b);
    assert_eq!(b.message, "");
    assert!(path(&home, "a.png").exists());
}
