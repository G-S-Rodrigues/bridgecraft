//! The number of a rename: one for all of them, kept for good, and only typing changes it.
use super::*;
use crate::renaming::{name_all, Named};
use bridgecraft_core::rename::Step;
use eframe::egui::{Key, KeyboardShortcut, Modifiers};

/// The names of the folder on the disk.
fn on_disk(d: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !n.ends_with(".xmp")).collect();
    all.sort();
    all
}
fn photos(names: &[&str]) -> Scratch {
    let d = scratch();
    for n in names { picture(&d.join(n)) }
    d
}
fn all_read(b: &mut Bridge) { until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates()) }
fn app(d: &Path, home: &Path) -> Bridge {
    let mut b = open(&egui::Context::default(), d, home);
    all_read(&mut b);
    b
}
/// Renames all that is shown, and waits for the end.
fn rename(b: &mut Bridge, pattern: &str) {
    all_read(b);
    b.act(Act::SelectAll);
    b.forms.rename.pattern = pattern.into();
    b.act(Act::Rename);
    until(b, "renamed or refused", |b| !b.moving.is_busy());
    all_read(b);
}
fn go(b: &mut Bridge, d: &Path) {
    b.act(Act::Go(Place::Folder(d.to_path_buf())));
    all_read(b);
}
fn undo(b: &mut Bridge) {
    b.act(Act::UndoRename);
    all_read(b);
}
fn escape() -> KeyboardShortcut { KeyboardShortcut::new(Modifiers::NONE, Key::Escape) }

#[test]
fn the_number_goes_on_in_any_folder_and_after_a_restart() {
    let (d, other, home) = (photos(&["a.jpg", "b.jpg", "c.jpg"]), photos(&["d.jpg", "e.jpg"]), scratch());
    let mut b = app(&d, &home);
    rename(&mut b, "n{n}");
    assert_eq!((b.message.as_str(), b.forms.rename.start), ("Renamed 3 files", 4));
    go(&mut b, &other);
    assert_eq!(b.forms.rename.start, 4, "another folder");
    b.forms.rename.keep = true;
    rename(&mut b, "sea {n:4}");
    assert_eq!(on_disk(&other), ["sea 0004.jpg", "sea 0005.jpg"], "{}", b.message);
    drop(b);
    let mut b = app(&other, &home);
    assert_eq!(b.forms.rename.start, 6, "before the first frame");
    rename(&mut b, "sea {n:4}");
    assert_eq!(on_disk(&other), ["sea 0006.jpg", "sea 0007.jpg"], "{}", b.message);
}

#[test]
fn a_rename_without_a_number_leaves_it() {
    let (d, home) = (photos(&["a.jpg", "b.jpg", "c.jpg"]), scratch());
    let mut b = app(&d, &home);
    rename(&mut b, "n{n}");
    assert_eq!(b.forms.rename.start, 4);
    b.act(Act::Pick(0));
    b.forms.rename.pattern = "best".into();
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), b.forms.rename.start), ("Renamed 1 file", 4));
    undo(&mut b);
    assert_eq!((on_disk(&d), b.forms.rename.start), (vec!["n1.jpg".to_owned(), "n2.jpg".into(), "n3.jpg".into()], 4), "the earlier rename's start stays out");
}

#[test]
fn undo_gives_back_a_number_nobody_changed() {
    let (d, other, home) = (photos(&["a.jpg", "b.jpg", "c.jpg"]), scratch(), scratch());
    let mut b = app(&d, &home);
    rename(&mut b, "n{n}");
    undo(&mut b);
    assert_eq!(b.forms.rename.start, 1);
    rename(&mut b, "n{n}");
    go(&mut b, &other);
    undo(&mut b);
    assert_eq!(b.forms.rename.start, 1, "with another folder open by then");
    drop(b);
    let mut b = app(&d, &home);
    assert_eq!(b.forms.rename.start, 1, "after a restart");
    rename(&mut b, "n{n}");
    assert_eq!(b.forms.rename.start, 4);
    b.forms.rename.start = 500;
    undo(&mut b);
    assert_eq!(b.forms.rename.start, 500, "what was typed stays");
}

#[test]
fn a_refused_or_stopped_rename_leaves_the_number() {
    let (d, home) = (photos(&["a.jpg", "b.jpg"]), scratch());
    picture(&d.join("0007.jpg"));
    let mut b = app(&d, &home);
    let three = ["0007.jpg", "a.jpg", "b.jpg"];
    b.forms.rename.start = 7;
    b.act(Act::Pick(1));
    b.forms.rename.pattern = "{n:4}".into();
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), b.forms.rename.start), ("0007.jpg already exists", 7));
    assert_eq!(on_disk(&d), three);
    fs::remove_file(d.join("0007.jpg")).unwrap();
    b.act(Act::Refresh);
    until(&mut b, "listed again", |b| b.files.entries.len() == 2);
    all_read(&mut b);
    // Stop while the names are written.
    b.forms.rename.keep = true;
    b.patience.files = Duration::ZERO;
    b.act(Act::SelectAll);
    b.act(Act::Rename);
    b.moving.stop();
    until(&mut b, "over", |b| !b.moving.is_busy());
    assert_eq!((b.message.as_str(), b.forms.rename.start), ("Stopped. Nothing was renamed", 7));
    all_read(&mut b);
    // A file goes between the press and the rename.
    let two = [d.join("a.jpg"), d.join("b.jpg")];
    let steps = vec![Step { from: two[0].clone(), to: d.join("0007.jpg") }, Step { from: two[1].clone(), to: d.join("0008.jpg") }];
    let named: Named = name_all(&two, steps, (b.history.place.clone(), 7), "{n:4}", None, &Default::default(), &Default::default());
    fs::remove_file(&two[1]).unwrap();
    b.after_names(named, false);
    assert!(b.message.starts_with("Nothing was renamed"), "{}", b.message);
    assert_eq!((on_disk(&d), b.forms.rename.start), (vec!["a.jpg".to_owned()], 7));
    until(&mut b, "listed again", |b| b.files.entries.len() == 1);
    b.forms.rename.keep = false;
    rename(&mut b, "{n:4}");
    assert_eq!((on_disk(&d), b.forms.rename.start), (vec!["0007.jpg".to_owned()], 8), "{}", b.message);
}

#[test]
fn a_number_outgrows_its_digits() {
    let (d, home) = (photos(&["a.jpg", "b.jpg"]), scratch());
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    b.forms.rename.start = 99;
    rename(&mut b, "{n:2}");
    assert_eq!((on_disk(&d), b.forms.rename.start), (vec!["100.jpg".to_owned(), "99.jpg".into()], 101), "{}", b.message);
    b.forms.rename.start = 999_999;
    rename(&mut b, "{n:2}");
    assert_eq!(on_disk(&d), ["1000000.jpg", "999999.jpg"], "{}", b.message);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    s.rest(&mut b);
    assert_eq!(b.forms.rename.start, 1_000_001, "the field doesn't pull it back");
}

#[test]
fn only_typing_changes_the_number() {
    let (d, home) = (photos(&["a.jpg"]), scratch());
    fs::create_dir_all(home.join("config")).unwrap();
    // Nothing else on screen says this.
    fs::write(home.join("config/library.json"), r#"{"next_number": 4321}"#).unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let reopen = |b: &mut Bridge| {
        b.act(Act::SelectAll);
        b.act(Act::Ask(Dialog::Rename));
        b.forms.rename.pattern = "n{n}".into();
        s.rest(b);
    };
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    b.forms.rename.start = 4321;
    reopen(&mut b);
    s.click_text(&mut b, "4321");
    s.frame(&mut b, vec![egui::Event::Text("500".into())]);
    s.press(&mut b, KeyboardShortcut::new(Modifiers::NONE, Key::Enter));
    s.rest(&mut b);
    assert_eq!(b.forms.rename.start, 500, "typed");
    s.press(&mut b, escape());
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::None);
    reopen(&mut b);
    assert_eq!(b.forms.rename.start, 500, "when it opens again");
    s.press(&mut b, escape());
    s.rest(&mut b);
    drop(b);
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    assert_eq!(b.forms.rename.start, 500, "after a restart");
    reopen(&mut b);
    let at = s.rest(&mut b).iter().find(|t| t.text == "500").expect("the field").at.center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    s.frame(&mut b, vec![egui::Event::PointerMoved(at)]);
    s.frame(&mut b, vec![button(at, true)]);
    let far = at + vec2(80.0, 0.0);
    for step in 1..=4 { s.frame(&mut b, vec![egui::Event::PointerMoved(at + vec2(20.0 * step as f32, 0.0))]); }
    s.frame(&mut b, vec![button(far, false)]);
    s.rest(&mut b);
    assert_eq!(b.forms.rename.start, 500, "dragged over");
}

#[test]
fn another_open_copy_is_heeded() {
    let (d, e, home) = (photos(&["a.jpg", "b.jpg", "c.jpg"]), photos(&["d.jpg", "e.jpg"]), scratch());
    let (mut first, mut second) = (app(&d, &home), app(&e, &home));
    let open_window = |b: &mut Bridge| {
        b.act(Act::SelectAll);
        b.act(Act::Ask(Dialog::Rename));
    };
    rename(&mut first, "n{n}");
    open_window(&mut second);
    // The window asked for the saved library once more; drawing takes it into the field.
    let s = Screen::new(vec2(1360.0, 860.0));
    s.rest(&mut second);
    assert_eq!(second.forms.rename.start, 4, "what the other used");
    // The window stays at 4 while the other renames three more.
    rename(&mut first, "m{n}");
    assert_eq!(first.forms.rename.start, 7);
    second.forms.dialog = Dialog::None;
    rename(&mut second, "p{n}");
    assert_eq!((on_disk(&e), second.forms.rename.start), (vec!["p4.jpg".to_owned(), "p5.jpg".into()], 7), "{}", second.message);
    // One renames, the other renames after it, Undo in the first: the other's number stays.
    rename(&mut first, "q{n}");
    let after_first = first.forms.rename.start;
    open_window(&mut second);
    s.rest(&mut second);
    rename(&mut second, "r{n}");
    let after_both = second.forms.rename.start;
    assert!(after_both > after_first, "{after_both} {after_first}");
    undo(&mut first);
    assert_eq!(first.forms.rename.start, after_both, "{}", first.message);
    // Typing in one wins.
    second.forms.rename.start = 2;
    open_window(&mut second);
    s.rest(&mut second);
    second.forms.dialog = Dialog::None;
    s.rest(&mut second);
    drop(second);
    assert_eq!(app(&e, &home).forms.rename.start, 2);
}
