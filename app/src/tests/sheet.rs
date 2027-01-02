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

// The job.

const SAVED_10: &str = "Saved 10 photos on 2 pages in “Contact sheet.pdf”";
const BUSY: &str = "The contact sheet is still being made. Try again in a moment.";
const STOPPED: &str = "Stopped. No contact sheet was saved";

fn listing(d: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    all.sort();
    all
}
/// The PDF is in the folder beside what was there, and has this many pages.
fn saved(d: &Path, before: &[String], pages: usize) {
    let mut wanted = before.to_vec();
    wanted.push("Contact sheet.pdf".into());
    wanted.sort();
    assert_eq!(listing(d), wanted);
    let pdf = fs::read(d.join("Contact sheet.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF") && String::from_utf8_lossy(&pdf).contains(&format!("/Count {pages}\n")));
}
fn over(b: &mut Bridge) { until(b, "the sheet is over", |b| !b.moving.is_busy()) }

/// A job that waits before each photo until the test lets it: one worker, so they come one by one.
fn hold(b: &mut Bridge) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel();
    let gate = std::sync::Mutex::new(gate);
    let (asked, first) = std::sync::mpsc::channel();
    b.patience.files = Duration::ZERO;
    // Once the test drops its end, all go.
    b.make_sheet_with(move |_| { let _ = asked.send(()); let _ = gate.lock().unwrap().recv(); 0 }, 1);
    assert!(b.moving.is_busy(), "{}", b.message);
    // The folder is tried with a file of its own first, which must be gone before a test lists it.
    first.recv_timeout(WAIT).expect("the sheet never came to its first photo");
    go
}
/// Two photos that can be turned, and a folder to move them to.
fn two() -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    for (n, t) in [("a.jpg", "2025:06:14 10:00:01"), ("b.jpg", "2025:06:14 10:00:02")] { photo_of(&d.join(n), t, 24, 16) }
    fs::create_dir(d.join("out")).unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    (d, home, s, b)
}
/// One photo that can be shown and one that can't.
fn gap() -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    picture(&d.join("good.png"));
    fs::write(d.join("text.jpg"), "only some words").unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    until(&mut b, "all read", |b| b.is_all_read() && b.tagger.pending == 0);
    (d, home, s, b)
}

#[test]
fn a_sheet_is_saved_beside_the_photos() {
    let (d, _home, s, mut b) = desk();
    let before = listing(&d);
    b.act(Act::SelectAll);
    let picked_before = b.files.selected.clone();
    ask(&mut b);
    s.click_text(&mut b, SAVE);
    over(&mut b);
    assert_eq!(b.message, SAVED_10);
    assert_eq!(b.forms.dialog, Dialog::None);
    assert_eq!(b.files.selected, picked_before);
    saved(&d, &before, 2);
}

#[test]
fn the_count_moves_from_the_first_photo() {
    let (_d, _home, _s, mut b) = two();
    let go = hold(&mut b);
    assert_eq!(b.moving.text().as_deref(), Some("Contact sheet: 0 of 2 photos"));
    go.send(()).unwrap();
    until(&mut b, "one", |b| b.moving.text().as_deref() == Some("Contact sheet: 1 of 2 photos"));
    assert!(b.status_text().contains("Contact sheet: 1 of 2 photos"), "{}", b.status_text());
    drop(go);
    over(&mut b);
}

#[test]
fn those_that_cannot_be_shown_are_asked_about() {
    for save in [true, false] {
        let (d, _home, s, mut b) = gap();
        let before = listing(&d);
        b.act(Act::MakeSheet);
        over(&mut b);
        let t = s.rest(&mut b);
        assert!(has(&t, "1 photo can't be shown") && has(&t, "text.jpg") && has(&t, "Save without them"), "{:?}", all_text(&t));
        assert_eq!(listing(&d), before, "nothing before the answer");
        s.click_text(&mut b, if save { "Save without them" } else { "Cancel" });
        over(&mut b);
        assert_eq!(b.forms.dialog, Dialog::None);
        if save {
            assert_eq!(b.message, "Saved 1 photo on 1 page in “Contact sheet.pdf”");
            saved(&d, &before, 1);
        } else {
            let t = s.rest(&mut b);
            assert!(!has(&t, "Save without them"));
            assert_eq!(listing(&d), before);
        }
    }
    // With none that can be shown there is nothing to save.
    let (d, _home, s, mut b) = gap();
    pick_named(&mut b, &["text.jpg"]);
    b.act(Act::MakeSheet);
    over(&mut b);
    let t = s.rest(&mut b);
    assert!(has(&t, "1 photo can't be shown") && has(&t, "Cancel") && !has(&t, "Save without them"), "{:?}", all_text(&t));
    assert!(!d.join("Contact sheet.pdf").exists());
}

#[test]
fn another_dialog_is_not_replaced() {
    let (_d, _home, s, mut b) = gap();
    let go = hold(&mut b);
    b.act(Act::Ask(Dialog::Keys));
    drop(go);
    over(&mut b);
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::Keys);
    b.act(Act::Ask(Dialog::None));
    until(&mut b, "the question", |b| b.forms.dialog == Dialog::SheetGaps);
    assert!(has(&s.rest(&mut b), "Save without them"));
}

#[test]
fn nothing_changes_photos_meanwhile() {
    let (d, _home, _s, mut b) = two();
    let before = listing(&d);
    let bytes = fs::read(d.join("a.jpg")).unwrap();
    b.act(Act::SelectAll);
    let go = hold(&mut b);
    for act in [Act::Tag(Edit::Rating(3)), Act::Turn(true), Act::Reject, Act::Bin, Act::MoveFiles(d.join("out"), false)] {
        b.message.clear();
        b.act(act);
        assert_eq!(b.message, BUSY);
    }
    b.message.clear();
    b.run_rename(vec![bridgecraft_core::rename::Step { from: d.join("a.jpg"), to: d.join("c.jpg") }], false);
    assert_eq!(b.message, BUSY);
    assert!(!Command::Sheet.enabled(&b) && !Command::MoveFiles.enabled(&b));
    b.message.clear();
    b.act(Act::MakeSheet);
    assert_eq!(b.message, BUSY);
    assert_eq!((listing(&d), fs::read(d.join("a.jpg")).unwrap()), (before, bytes));
    drop(go);
    over(&mut b);
    assert!(b.message.starts_with("Saved 2 photos"), "{}", b.message);
}

#[test]
fn stop_and_closing_leave_nothing() {
    let (d, _home, _s, mut b) = two();
    let before = listing(&d);
    let go = hold(&mut b);
    assert_eq!(b.moving.stop_words(), "Stop the contact sheet");
    b.act(Act::StopMoving);
    drop(go);
    over(&mut b);
    assert_eq!((b.message.as_str(), listing(&d)), (STOPPED, before.clone()));

    let go = hold(&mut b);
    assert!(b.moving.holds_closing(), "held once");
    assert_eq!(b.moving.busy_words(), BUSY);
    // Who closes again means it.
    assert!(!b.moving.holds_closing());
    drop(go);
    b.leave_moving();
    assert!(!b.moving.is_busy());
    assert_eq!((b.message.as_str(), listing(&d)), (STOPPED, before));
}

#[test]
fn a_press_is_asked_again() {
    let s = Screen::new(vec2(1360.0, 860.0));
    let (_empty, files, _home, mut b) = handed(&s.ctx, (0..3).map(|i| format!("{i}.jpg")));
    b.act(Act::MakeSheet);
    assert_eq!(b.message, "3 files are still to be read. Try again in a moment, or refresh if it stays so");
    assert!(!b.moving.is_busy() && !files.join("Contact sheet.pdf").exists());

    let (d, _home, _s, mut b) = two();
    let before = listing(&d);
    b.open.stopped = true;
    b.act(Act::MakeSheet);
    assert_eq!(b.message, "Not all folders were read. Refresh reads them");
    assert!(!b.moving.is_busy());
    assert_eq!(listing(&d), before);
}

#[test]
fn a_rename_before_the_answer_saves_nothing() {
    let (d, _home, s, mut b) = gap();
    b.act(Act::MakeSheet);
    over(&mut b);
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::SheetGaps);
    b.run_rename(vec![bridgecraft_core::rename::Step { from: d.join("good.png"), to: d.join("new.png") }], false);
    until(&mut b, "read again", |b| b.is_all_read() && b.tagger.pending == 0);
    s.rest(&mut b);
    let before = listing(&d);
    s.click_text(&mut b, "Save without them");
    over(&mut b);
    assert_eq!(b.message, "good.png changed while the contact sheet was made. Nothing was saved. Try again.");
    assert_eq!(listing(&d), before);
}

/// A photo under a hidden name isn't in the list, so the sheet would miss it without a word.
#[test]
fn it_waits_while_a_cut_off_rename_hides_photos() {
    let (d, _home, s, mut b) = two();
    fs::rename(d.join("a.jpg"), d.join(".bridgecraft-1-1.a.jpg.tmp")).unwrap();
    bridgecraft_core::rename::QUIET.store(0, std::sync::atomic::Ordering::Relaxed);
    b.act(Act::Refresh);
    settle_files(&mut b);
    assert_eq!(meant(&b), ["b.jpg"]);
    const HIDDEN: &str = "Some files here are hidden, since a rename was cut off.";
    waits(&s, &mut b, HIDDEN);
    b.act(Act::MakeSheet);
    assert_eq!(b.message, HIDDEN);
    assert!(!b.moving.is_busy() && !d.join("Contact sheet.pdf").exists());
}
