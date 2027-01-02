//! Tools > Contact sheet.
use super::*;
use super::by_date::{facts_at, give, taken_in, three};
use super::timeline::photo_of;
use super::work::handed;
use bridgecraft_core::entry::SortBy;
use bridgecraft_core::library::Source;

fn has(t: &[Text], what: &str) -> bool { t.iter().any(|t| t.text == what) }
fn all_text(t: &[Text]) -> Vec<&str> { t.iter().map(|t| t.text.as_str()).collect() }
const SAVE: &str = "Save contact sheet";

/// Ten photos, one of them with a name in Asian letters, a video, a text and a folder.
fn desk() -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    for n in 0..8 { picture(&d.join(format!("p{n}.png"))) }
    for n in ["写真.png", "z.png"] { picture(&d.join(n)) }
    for n in ["v.mp4", "notes.txt"] { fs::write(d.join(n), "no photo").unwrap() }
    fs::create_dir(d.join("f")).unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    (d, home, s, b)
}
fn pick_named(b: &mut Bridge, which: &[&str]) {
    b.act(Act::SelectNone);
    for n in which {
        let at = names(b).iter().position(|x| x == n).unwrap();
        b.act(Act::Click(at, egui::Modifiers { command: true, ..Default::default() }));
    }
}
fn ask(b: &mut Bridge) {
    assert!(Command::Sheet.enabled(b));
    b.act(Command::Sheet.act(b));
}
fn meant(b: &Bridge) -> Vec<String> { b.sheet_photos().iter().map(|e| e.name.clone()).collect() }

#[test]
fn the_selected_photos_or_all_shown() {
    let (d, _home, s, mut b) = desk();
    pick_named(&mut b, &["p1.png", "p3.png", "z.png"]);
    ask(&mut b);
    let t = s.rest(&mut b);
    assert_eq!(meant(&b), ["p1.png", "p3.png", "z.png"]);
    assert!(has(&t, "3 photos on 1 page") && has(&t, "This place has 10 photos. The others aren't selected or aren't shown.") && has(&t, SAVE), "{:?}", all_text(&t));
    assert!(!t.iter().any(|t| t.text.contains("boxes") || t.text.contains("left out")), "{:?}", all_text(&t));
    let folder = d.file_name().unwrap().to_string_lossy();
    assert!(has(&t, &format!("It is saved in “{folder}” as “Contact sheet.pdf”")), "{:?}", all_text(&t));
    // What is selected while the dialog is open counts.
    b.act(Act::SelectNone);
    let t = s.rest(&mut b);
    assert!(has(&t, "10 photos on 2 pages") && has(&t, "1 name has letters that will be shown as boxes") && has(&t, "2 files that aren't photos are left out"), "{:?}", all_text(&t));
    assert!(!t.iter().any(|t| t.text.starts_with("This place has")), "{:?}", all_text(&t));
    b.act(Act::SelectAll);
    let t = s.rest(&mut b);
    assert!(has(&t, "10 photos on 2 pages") && has(&t, "2 files that aren't photos are left out"), "{:?}", all_text(&t));
    b.act(Act::Ask(Dialog::None));
    // A video alone is no photo, and does not mean all of them.
    pick_named(&mut b, &["v.mp4"]);
    assert!(!Command::Sheet.enabled(&b) && meant(&b).is_empty());
    b.act(Act::SelectNone);
    b.files.filter.text = "p1".into();
    b.files.refilter();
    ask(&mut b);
    let t = s.rest(&mut b);
    assert!(has(&t, "1 photo on 1 page") && has(&t, "This place has 10 photos. The others aren't selected or aren't shown."), "{:?}", all_text(&t));
}

#[test]
fn the_order_is_the_one_shown() {
    let (d, home) = (scratch(), scratch());
    for (n, taken) in [("a.jpg", "2025:06:14 10:00:02"), ("b.jpg", "2025:06:14 10:00:03"), ("c.jpg", "2025:06:14 10:00:01")] { photo_of(&d.join(n), taken, 24, 16) }
    let mut b = open(&egui::Context::default(), &d, &home);
    let read = |b: &mut Bridge| until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates());
    read(&mut b);
    b.act(Act::Sort(SortBy::Name, true));
    assert_eq!(meant(&b), ["c.jpg", "b.jpg", "a.jpg"]);
    b.act(Act::Sort(SortBy::Taken, false));
    read(&mut b);
    assert_eq!(meant(&b), ["c.jpg", "a.jpg", "b.jpg"]);
    b.act(Act::Sort(SortBy::Name, false));
    b.act(Act::Pick(0));
    b.act(Act::Shift(true));
    b.act(Act::SelectNone);
    assert_eq!(meant(&b), ["b.jpg", "a.jpg", "c.jpg"]);
    b.act(Act::SelectAll);
    assert_eq!(meant(&b), ["b.jpg", "a.jpg", "c.jpg"]);
}

/// The dialog says why in place of its button.
fn waits(s: &Screen, b: &mut Bridge, why: &str) {
    ask(b);
    let t = s.rest(b);
    assert!(has(&t, why), "{why}: {:?}", all_text(&t));
    assert!(!has(&t, SAVE), "the button is on while: {why}");
}

#[test]
fn it_waits_until_everything_is_read() {
    let s = Screen::new(vec2(1360.0, 860.0));
    const AGAIN: &str = "Files are being read again. Try again in a moment, or refresh if it stays so";
    // The place couldn't be opened.
    let (_d, _home, mut b) = three();
    b.open.trouble = Some("Can't open it".into());
    waits(&s, &mut b, "Can't open it");
    // Files are still to be read.
    let (_empty, _files, _home, mut b) = handed(&s.ctx, (0..3).map(|i| format!("{i}.jpg")));
    waits(&s, &mut b, "3 files are still to be read. Try again in a moment, or refresh if it stays so");
    // The order by date waits, and the same without that order.
    for (by, why) in [(SortBy::Taken, "Date order is waiting"), (SortBy::Name, AGAIN)] {
        let (_d, _home, mut b) = three();
        b.act(Act::Sort(by, false));
        let files = b.files.entries.iter().map(|e| e.path.clone()).collect();
        b.files.await_dates(files, 100);
        waits(&s, &mut b, why);
    }
    // The filter hasn't taken in the last stars.
    let (_empty, _files, _home, mut b) = handed(&s.ctx, (0..1001).map(|i| format!("{i:04}.jpg")));
    for i in 0..1001 { give(&mut b, &format!("{i:04}.jpg"), 1, facts_at(i)) }
    taken_in(&mut b);
    b.filtered_just_now(Duration::from_secs(3600));
    let first = b.files.entries[0].path.clone();
    b.mark(first, Edit::Rating(1));
    waits(&s, &mut b, AGAIN);

    // The walk through the subfolders was stopped.
    let (d, home) = (scratch(), scratch());
    picture(&d.join("a.png"));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    let found = b.open.listing_by_hand(Source::Deep(d.clone()), b.look.hidden_files, vec![]);
    b.patience.files = Duration::ZERO;
    b.act(Act::Inside(true));
    b.act(Act::StopReading);
    found.send(Ok((vec![bridgecraft_core::entry::load(&d.join("a.png")).unwrap()], None, vec![]))).unwrap();
    until(&mut b, "it ended", |b| b.open.walked().is_none() && b.is_all_read() && b.tagger.pending == 0);
    waits(&s, &mut b, "Not all folders were read. Refresh reads them");
    b.patience.files = WAIT;
    b.act(Act::Refresh);
    until(&mut b, "read again", |b| b.is_all_read() && !b.files.owes_dates());
    let t = s.rest(&mut b);
    assert!(has(&t, SAVE), "{:?}", all_text(&t));
}

#[cfg(unix)]
#[test]
fn closed_folders_are_said() {
    use std::os::unix::fs::PermissionsExt;
    let (d, home) = (scratch(), scratch());
    fs::create_dir(d.join("locked")).unwrap();
    picture(&d.join("a.png"));
    let may = |mode| fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(mode)).unwrap();
    may(0o000);
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    b.act(Act::Inside(true));
    until(&mut b, "all read", |b| b.open.walked().is_none() && b.is_all_read() && b.tagger.pending == 0);
    ask(&mut b);
    let t = s.rest(&mut b);
    may(0o755);
    assert!(has(&t, "1 folder couldn't be opened, so its photos aren't in it") && has(&t, SAVE), "{:?}", all_text(&t));
    // Without the subfolders nothing is missing.
    b.act(Act::Ask(Dialog::None));
    b.act(Act::Inside(false));
    settle_files(&mut b);
    ask(&mut b);
    let t = s.rest(&mut b);
    assert!(!t.iter().any(|t| t.text.contains("couldn't be opened")), "{:?}", all_text(&t));
}
