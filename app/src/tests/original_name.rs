//! Renaming: the current photo stays the current one, a rename waits for what it goes by,
//! and the photos keep the names they had.
use super::*;
use super::timeline::photo_of;
use bridgecraft_core::entry::SortBy;
use crate::moving::{Answer, Doing};
use crate::renaming::{look_at, name_all, still_as_noted, write_into, Named, Problem};
use crate::app::Setup;
use crate::thumbs::{SHARP, PREVIEW};
use bridgecraft_core::facts::Facts;
use bridgecraft_core::kept::{Kept, MOST, TIERS};
use bridgecraft_core::rename::Step;
use super::startup::Kept as Settings;

fn steps(d: &Path, names: &[(&str, &str)]) -> Vec<Step> { names.iter().map(|&(from, to)| Step { from: d.join(from), to: d.join(to) }).collect() }

#[test]
fn the_current_photo_stays_after_a_rename_that_shifts_names() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] { picture(&d.join(n)) }
    let mut b = open(&egui::Context::default(), &d, &home);
    settle(&mut b);
    b.act(Act::PickAll(vec![0, 1, 2, 3], 1));
    for large in [false, true] {
        b.act(Act::Review(large));
        b.run_rename(steps(&d, &[("a.jpg", "b.jpg"), ("b.jpg", "c.jpg"), ("c.jpg", "d.jpg"), ("d.jpg", "e.jpg")]), false);
        assert_eq!((b.review, current(&b), picked(&b).len()), (large, "c.jpg", 4), "{}", b.message);
        b.act(Act::UndoRename);
        assert_eq!((b.review, current(&b), picked(&b).len()), (large, "b.jpg", 4), "{}", b.message);
    }
}

/// The names of the folder on the disk.
fn on_disk(d: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}
fn all_read(b: &mut Bridge) { until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates()) }

#[test]
fn a_rename_waits_until_everything_is_read() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.jpg", "b.jpg", "c.jpg"] { picture(&d.join(n)) }
    let mut b = open(&egui::Context::default(), &d, &home);
    // Listed, and nothing that was read is taken in but what is given by hand: all but the last one.
    let start = Instant::now();
    while b.files.entries.len() != 3 { b.collect_news(); assert!(start.elapsed() < WAIT, "never listed"); std::thread::sleep(Duration::from_millis(5)) }
    for e in b.files.entries.clone().iter().take(2) {
        b.files.take_tags(e.path.clone(), 1, Default::default());
        b.files.take_facts(e.path.clone(), 1, Facts::default());
    }
    b.files.refilter();
    b.act(Act::SelectAll);
    b.forms.rename.pattern = "n{n}".into();
    b.act(Act::Rename);
    assert_eq!(b.message, "1 file is still to be read. Try again in a moment, or refresh if it stays so");
    assert_eq!(on_disk(&d), ["a.jpg", "b.jpg", "c.jpg"]);
    all_read(&mut b);
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Renamed 3 files", vec!["n1.jpg".to_owned(), "n2.jpg".into(), "n3.jpg".into()]));
}

#[test]
fn a_rename_waits_for_the_date_order() {
    let (d, home) = (scratch(), scratch());
    // Their dates go the other way than their names.
    for (n, t) in [("a.jpg", "2025:06:14 10:00:03"), ("b.jpg", "2025:06:14 10:00:02"), ("c.jpg", "2025:06:14 10:00:01")] { photo_of(&d.join(n), t, 24, 16) }
    picture(&d.join("z.jpg"));
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "n{n}".into();
    // Read again, with no answer that counts until the test says so.
    let paths: Vec<PathBuf> = b.files.entries.iter().map(|e| e.path.clone()).collect();
    b.files.await_dates(paths.clone(), u64::MAX);
    b.act(Act::Sort(SortBy::Taken, false));
    b.act(Act::Rename);
    assert_eq!(b.message, "Date order is waiting");
    assert_eq!(on_disk(&d), ["a.jpg", "b.jpg", "c.jpg", "z.jpg"]);
    let texts = |b: &mut Bridge| s.rest(b).into_iter().map(|t| t.text).collect::<Vec<_>>();
    let shown = texts(&mut b);
    assert!(shown.iter().any(|t| t == "Date order is waiting") && !shown.iter().any(|t| t == "Rename 4 files"), "{shown:?}");
    // The dates arrive. A photo without one is said, and holds nothing back.
    for p in paths { let f = bridgecraft_core::facts::read(&p); b.files.take_facts(p, u64::MAX, f); }
    all_read(&mut b);
    let shown = texts(&mut b);
    assert!(shown.iter().any(|t| t == "1 photo without a date taken, at the end") && shown.iter().any(|t| t == "Rename 4 files"), "{shown:?}");
    b.act(Act::Rename);
    assert_eq!(b.message, "Renamed 4 files");
    let taken = |n: &str| bridgecraft_core::facts::read(&d.join(n)).taken;
    assert!(taken("n1.jpg") < taken("n2.jpg") && taken("n2.jpg") < taken("n3.jpg") && taken("n4.jpg").is_none(), "numbered by date");
}

/// The names kept in these files of the folder.
fn kept_names(d: &Path, files: &[&str]) -> Vec<Option<String>> { files.iter().map(|f| meta::original_name(&d.join(f)).unwrap()).collect() }
fn some(names: &[&str]) -> Vec<Option<String>> { names.iter().map(|n| Some((*n).to_owned())).collect() }
/// Renames all with the box ticked, and waits for the end.
fn rename_keeping(b: &mut Bridge, pattern: &str) {
    all_read(b);
    b.act(Act::SelectAll);
    b.forms.rename.pattern = pattern.into();
    b.forms.rename.start = 1;
    b.forms.rename.keep = true;
    b.act(Act::Rename);
    until(b, "renamed or refused", |b| !b.moving.is_busy());
}

#[test]
fn a_rename_keeps_the_first_name() {
    let (d, home) = (scratch(), scratch());
    picture(&d.join("a.jpg"));
    fs::write(d.join("b.arw"), "a RAW photo").unwrap();
    let mut b = open(&egui::Context::default(), &d, &home);
    rename_keeping(&mut b, "one {n}");
    assert_eq!(b.message, "Renamed 2 files");
    assert_eq!(kept_names(&d, &["one 1.jpg", "one 2.arw"]), some(&["a.jpg", "b.arw"]));
    rename_keeping(&mut b, "two {n}");
    assert_eq!(kept_names(&d, &["two 1.jpg", "two 2.arw"]), some(&["a.jpg", "b.arw"]), "{}", b.message);
    b.act(Act::UndoRename);
    assert_eq!(on_disk(&d), ["one 1.jpg", "one 2.arw", "one 2.xmp"], "{}", b.message);
    assert_eq!(kept_names(&d, &["one 1.jpg", "one 2.arw"]), some(&["a.jpg", "b.arw"]));
}

/// Three photos, the last of which can't be written to in the way that `spoil` sees to.
fn with_a_last_one_that(spoil: impl Fn(&Path)) -> (Scratch, Scratch, Bridge) {
    let (d, home) = (scratch(), scratch());
    for n in ["a.jpg", "b.jpg", "z.jpg"] { picture(&d.join(n)) }
    spoil(&d.join("z.jpg"));
    let b = open(&egui::Context::default(), &d, &home);
    (d, home, b)
}
fn lock(p: &Path, locked: bool) {
    let mut may = fs::metadata(p).unwrap().permissions();
    may.set_readonly(locked);
    fs::set_permissions(p, may).unwrap();
}
/// Leaves room in the photo's metadata block for less than a name takes.
fn fill_up(p: &Path) {
    let fits = |n: usize| meta::edit(p, &[Edit::Label("x".repeat(n))]).is_ok();
    let n = (64_000..).step_by(32).take_while(|n| fits(*n)).last().unwrap();
    assert!(fits(n) && !fits(n + 32));
}

#[test]
fn one_photo_that_cannot_be_written_stops_the_rename() {
    let contents = |d: &Path| on_disk(d).into_iter().map(|n| (fs::read(d.join(&n)).unwrap(), n)).collect::<Vec<_>>();
    let locked = |p: &Path| lock(p, true);
    let damaged = |p: &Path| fs::write(p, [0xFF, 0xD8, 0, 0]).unwrap();
    for (what, spoil) in [("locked", &locked as &dyn Fn(&Path)), ("damaged", &damaged)] {
        let (d, _home, mut b) = with_a_last_one_that(spoil);
        let before = contents(&d);
        rename_keeping(&mut b, "n{n}");
        assert!(b.message.starts_with("Nothing was renamed: 1 photo can't be written to. The first is z.jpg: "), "{what}: {}", b.message);
        assert_eq!(contents(&d), before, "{what}");
        if what == "locked" { lock(&d.join("z.jpg"), false) }
    }
    // It shows only when it is written, so those before it hold their names by then.
    let (d, _home, mut b) = with_a_last_one_that(fill_up);
    let last = fs::read(d.join("z.jpg")).unwrap();
    rename_keeping(&mut b, "n{n}");
    assert_eq!(b.message, "Nothing was renamed: z.jpg: this photo's metadata block is full");
    assert_eq!(on_disk(&d), ["a.jpg", "b.jpg", "z.jpg"]);
    assert_eq!(kept_names(&d, &["a.jpg", "b.jpg"]), some(&["a.jpg", "b.jpg"]));
    assert_eq!(fs::read(d.join("z.jpg")).unwrap(), last);
}

/// Two photos that can be told apart by their sizes.
fn two() -> (Scratch, Vec<PathBuf>) {
    let d = scratch();
    let photos = vec![d.join("a.jpg"), d.join("b.jpg")];
    picture(&photos[0]);
    image::RgbImage::new(24, 16).save(&photos[1]).unwrap();
    (d, photos)
}

#[test]
fn a_photo_changed_meanwhile_stops_the_job() {
    let (count, stop) = (Default::default(), Default::default());
    // Two photos swap their names between the look and the write.
    let (d, photos) = two();
    let mut all = look_at(&photos, &stop).unwrap();
    for (from, to) in [("a.jpg", "c.jpg"), ("b.jpg", "a.jpg"), ("c.jpg", "b.jpg")] { fs::rename(d.join(from), d.join(to)).unwrap() }
    let done = write_into(&mut all, None, &mut vec![], &count, &stop);
    assert_eq!(kept_names(&d, &["a.jpg", "b.jpg"]), [None, None], "{done:?}");
    assert_eq!(done, Err("a.jpg was changed or given another name meanwhile".into()));
    // One changes after its name is written.
    let (d, photos) = two();
    let mut all = look_at(&photos, &stop).unwrap();
    write_into(&mut all, None, &mut vec![], &count, &stop).unwrap();
    let steps = [("a.jpg", "n1.jpg"), ("b.jpg", "n2.jpg")].map(|(from, to)| Step { from: d.join(from), to: d.join(to) });
    assert_eq!(still_as_noted(&all, &steps, "n{n}", 1), Ok(()));
    image::RgbImage::new(32, 32).save(d.join("a.jpg")).unwrap();
    assert_eq!(still_as_noted(&all, &steps, "n{n}", 1), Err("a.jpg was changed or given another name meanwhile".into()));
}

/// What the thread comes back with for `a.jpg` and `b.jpg`, without a thread.
fn answer(b: &Bridge, d: &Path, names: &[(&str, &str)]) -> Named {
    let photos = [d.join("a.jpg"), d.join("b.jpg")];
    name_all(&photos, steps(d, names), (b.history.place.clone(), 1), "n{n}", None, &Default::default(), &Default::default())
}

#[test]
fn the_job_looks_at_the_plan_again() {
    let (d, home) = (two().0, scratch());
    let b = open(&egui::Context::default(), &d, &home);
    // The plan that was pressed is no longer the one that the pattern gives.
    let named = answer(&b, &d, &[("a.jpg", "x.jpg"), ("b.jpg", "n2.jpg")]);
    assert_eq!(said(&named), Some("a.jpg was changed or given another name meanwhile"));
    assert_eq!(said(&answer(&b, &d, &[("a.jpg", "n1.jpg"), ("b.jpg", "n2.jpg")])), None);
}
fn said(named: &Named) -> Option<&str> { match &named.problem { Some(Problem::Said(why)) => Some(why), _ => None } }

/// Presses Rename with all selected and the box ticked, and leaves the answer where it is.
fn set_off_keeping(b: &mut Bridge, pattern: &str) {
    all_read(b);
    b.act(Act::SelectAll);
    b.forms.rename.pattern = pattern.into();
    b.forms.rename.keep = true;
    b.patience.files = Duration::ZERO;
    b.act(Act::Rename);
    b.patience.files = WAIT;
}
/// Waits for the thread to have written these, without taking in its answer.
fn written(d: &Path, files: &[&str]) {
    let start = Instant::now();
    // On Windows a file has no name for a moment in the swap: a look that fails is "not yet".
    while files.iter().map(|f| meta::original_name(&d.join(f)).ok().flatten()).collect::<Vec<_>>() != some(files) { assert!(start.elapsed() < WAIT, "never written"); std::thread::sleep(Duration::from_millis(5)) }
}

#[test]
fn what_is_selected_meanwhile_stays_selected() {
    for elsewhere in [false, true] {
        let (d, home) = (scratch(), scratch());
        for n in ["a.jpg", "b.jpg", "c.jpg"] { picture(&d.join(n)) }
        let other = scratch();
        for n in ["x.jpg", "y.jpg"] { picture(&other.join(n)) }
        let mut b = open(&egui::Context::default(), &d, &home);
        set_off_keeping(&mut b, "n{n}");
        written(&d, &["a.jpg", "b.jpg", "c.jpg"]);
        if elsewhere { b.act(Act::Go(Place::Folder(other.to_path_buf()))) }
        b.act(Act::Pick(1));
        b.act(Act::Ask(Dialog::About));
        until(&mut b, "renamed", |b| !b.moving.is_busy());
        assert_eq!(b.message, "Renamed 3 files");
        assert_eq!(on_disk(&d), ["n1.jpg", "n2.jpg", "n3.jpg"]);
        assert_eq!((picked(&b), b.forms.dialog), (vec![if elsewhere { "y.jpg" } else { "n2.jpg" }], Dialog::About), "elsewhere: {elsewhere}");
    }
}

#[test]
fn an_answer_that_waited_is_checked_again() {
    let (d, home) = (two().0, scratch());
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    let named = answer(&b, &d, &[("a.jpg", "n1.jpg"), ("b.jpg", "n2.jpg")]);
    // The window was closed to the tray, and meanwhile another photo got the name.
    image::RgbImage::new(32, 32).save(d.join("a.jpg")).unwrap();
    b.after_names(named, false);
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Nothing was renamed: a.jpg was changed or given another name meanwhile", vec!["a.jpg".to_owned(), "b.jpg".into()]));
}

#[test]
fn a_stopped_job_renames_nothing() {
    let (d, photos) = two();
    let stop = std::sync::atomic::AtomicBool::new(true);
    let mut all: Vec<_> = photos.iter().map(|p| (p.clone(), bridgecraft_core::entry::stamp(p))).collect();
    write_into(&mut all, None, &mut vec![], &Default::default(), &stop).unwrap();
    assert_eq!(kept_names(&d, &["a.jpg", "b.jpg"]), [None, None]);
    // An answer that says all is written, and arrives after Stop or the window's closing.
    let home = scratch();
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    let steps = vec![Step { from: d.join("a.jpg"), to: d.join("c.jpg") }];
    b.patience.files = Duration::ZERO;
    b.set_off(PathBuf::new(), 1, Doing::Names, move |_, stop| {
        while !stop.load(std::sync::atomic::Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(1)) }
        Answer::Named(Named { steps, ..Default::default() })
    });
    b.moving.stop();
    until(&mut b, "over", |b| !b.moving.is_busy());
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Stopped. Nothing was renamed", vec!["a.jpg".to_owned(), "b.jpg".into()]));
    // A write that failed is still said, since the photo can be under a hidden name by now.
    b.after_names(Named { stopped: true, problem: Some(Problem::Said("the save stopped halfway".into())), ..Default::default() }, true);
    assert_eq!(b.message, "Nothing was renamed: the save stopped halfway");
}

#[test]
fn a_name_that_would_share_tags_is_refused_before_writing() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.cr3", "b.dng"] { fs::write(d.join(n), n).unwrap() }
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    b.act(Act::Pick(0));
    b.forms.rename.pattern = "b".into();
    b.forms.rename.keep = true;
    b.act(Act::Rename);
    until(&mut b, "refused", |b| !b.moving.is_busy());
    assert!(b.message.starts_with("b would share its tags with b.dng"), "{}", b.message);
    assert_eq!(on_disk(&d), ["a.cr3", "b.dng"]);
    // An earlier rename here was cut off.
    let (d, home) = (scratch(), scratch());
    for n in ["x.jpg", "y.jpg", "z.jpg"] { picture(&d.join(n)) }
    let steps = [("x.jpg", "x2.jpg"), ("y.jpg", "y2.jpg")].map(|(from, to)| Step { from: d.join(from), to: d.join(to) });
    bridgecraft_core::rename::stop_after(1, &steps, &home.join("config")).unwrap();
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    let at = names(&b).iter().position(|n| *n == "z.jpg").unwrap();
    b.act(Act::Pick(at));
    b.forms.rename.pattern = "new".into();
    b.forms.rename.keep = true;
    let before = fs::read(d.join("z.jpg")).unwrap();
    b.act(Act::Rename);
    until(&mut b, "refused", |b| !b.moving.is_busy());
    assert!(b.message.starts_with("Nothing was renamed: ") && b.message.contains("cut off"), "{}", b.message);
    assert_eq!(fs::read(d.join("z.jpg")).unwrap(), before, "no name was written");
}

#[test]
fn closing_waits_for_the_names() {
    let (d, home) = (scratch(), scratch());
    picture(&d.join("a.jpg"));
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    b.patience.files = Duration::ZERO;
    b.set_off(PathBuf::new(), 2, Doing::Names, |_, stop| {
        while !stop.load(std::sync::atomic::Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(1)) }
        Answer::Named(Named::default())
    });
    let said = "Writing original names, 1 of 2…";
    assert!(b.status_text().starts_with(said), "{}", b.status_text());
    b.act(Act::Rename);
    assert_eq!(b.message, "Original names are still being written. Try again in a moment.");
    assert!(b.moving.holds_closing(), "the first try");
    assert!(b.status_text().starts_with(said), "going on");
    // Whoever closes again means it: from then on no rename starts.
    assert!(!b.moving.holds_closing());
    assert_eq!(b.moving.text().as_deref(), Some("Stopping after this file…"));
    until(&mut b, "over", |b| !b.moving.is_busy());
}

/// How wide the thumbnail is that is saved for the photo as it is now.
fn saved_width(saved: &Path, p: &Path) -> Option<u32> { Kept::new(saved.into(), MOST).get(p, SHARP).map(|i| i.width()) }
/// Waits for these photos' pictures.
fn pictured(b: &mut Bridge, d: &Path, files: &[&str]) {
    for n in files {
        for side in [SHARP, PREVIEW] {
            until(b, "a picture", |b| matches!(b.thumbs.get(&d.join(n), side), Pic::Ready(_)));
        }
    }
}

#[test]
fn thumbnails_and_pictures_follow_names_and_rename() {
    let (d, home) = (scratch(), scratch());
    // PNG keeps its name inside, so every one of them is written anew. A thumbnail put there by hand
    // tells them apart: one made from a photo is 360 wide.
    let saved = home.join("saved");
    let kept = Kept::new(saved.clone(), MOST);
    for (n, size, width) in [("a.png", 40, 90), ("b.png", 50, 91), ("c.png", 60, 92)] {
        let p = d.join(n);
        image::RgbImage::from_fn(size, size, |x, y| image::Rgb([x as u8, y as u8, 90])).save(&p).unwrap();
        for side in TIERS { kept.put(&p, side, &image::RgbaImage::from_pixel(width, 60, image::Rgba([9, 9, 9, 255]))) }
    }
    let setup = Setup { start: Some(d.to_path_buf()), home: home.to_path_buf(), config: home.join("config"), thumbnails: Some(saved.clone()), web: no_web(), drives: std::sync::Arc::new(NoDrives), updates: updates::none() };
    let mut b = Bridge::new(&egui::Context::default(), setup);
    all_read(&mut b);
    pictured(&mut b, &d, &["a.png", "b.png", "c.png"]);
    let before = b.thumbs.decoded().len();
    // a and b swap their names, and c gets a free one.
    let paths = ["a.png", "b.png", "c.png"].map(|n| d.join(n));
    let mut all = look_at(&paths, &Default::default()).unwrap();
    let mut written = vec![];
    write_into(&mut all, b.thumbs.kept.as_deref(), &mut written, &Default::default(), &Default::default()).unwrap();
    assert_eq!(written.len(), 3);
    let steps = [("a.png", "b.png"), ("b.png", "a.png"), ("c.png", "d.png")].map(|(from, to)| Step { from: d.join(from), to: d.join(to) }).to_vec();
    b.after_names(Named { steps, written, ..Default::default() }, false);
    assert_eq!(b.message, "Renamed 3 files");
    assert_eq!(["b.png", "a.png", "d.png"].map(|n| saved_width(&saved, &d.join(n))), [Some(90), Some(91), Some(92)], "the store finds each under its new name");
    all_read(&mut b);
    pictured(&mut b, &d, &["b.png", "a.png", "d.png"]);
    assert_eq!(b.thumbs.decoded().len(), before, "nothing is decoded again");
}

#[test]
fn the_rename_dialog_is_remembered() {
    let (d, home, mut kept) = (scratch(), scratch(), Settings::default());
    let recalled = |kept: &Settings| {
        let mut b = open(&egui::Context::default(), &d, &home);
        b.recall_look(kept);
        b
    };
    let mut b = recalled(&kept);
    let usual = b.forms.rename.pattern.clone();
    assert!(!b.forms.rename.keep, "not ticked the first time");
    for (pattern, keep) in [("sea {n:4}", true), ("{name} {n}", false)] {
        b.forms.rename.pattern = pattern.into();
        b.forms.rename.keep = keep;
        eframe::App::save(&mut b, &mut kept);
        b = recalled(&kept);
        assert_eq!((b.forms.rename.pattern.as_str(), b.forms.rename.keep), (pattern, keep));
    }
    // An empty pattern counts as none.
    b.forms.rename.pattern.clear();
    eframe::App::save(&mut b, &mut kept);
    assert_eq!(recalled(&kept).forms.rename.pattern, usual);
}

#[test]
fn the_next_rename_goes_on_counting() {
    for keep in [false, true] {
        let (d, home, other) = (scratch(), scratch(), scratch());
        for n in ["a.jpg", "b.jpg", "c.jpg"] { picture(&d.join(n)) }
        let mut b = open(&egui::Context::default(), &d, &home);
        let rename = |b: &mut Bridge| {
            all_read(b);
            b.act(Act::SelectAll);
            b.forms.rename.pattern = "n{n}".into();
            b.forms.rename.keep = keep;
            b.act(Act::Rename);
            until(b, "renamed", |b| !b.moving.is_busy());
            assert_eq!(b.message, "Renamed 3 files");
        };
        rename(&mut b);
        assert_eq!(b.forms.rename.start, 4, "keep: {keep}");
        b.act(Act::UndoRename);
        assert_eq!(b.forms.rename.start, 1, "undone, keep: {keep}");
        rename(&mut b);
        b.act(Act::Go(Place::Folder(other.to_path_buf())));
        assert_eq!(b.forms.rename.start, 4, "another folder, keep: {keep}");
        // Taking it back from there gives the start of that rename again.
        b.act(Act::UndoRename);
        assert_eq!((b.forms.rename.start, on_disk(&d).first().map(String::as_str)), (1, Some("a.jpg")), "keep: {keep}");
    }
    // A number typed while the names are written stays.
    let (d, home) = (two().0, scratch());
    let mut b = open(&egui::Context::default(), &d, &home);
    all_read(&mut b);
    let named = answer(&b, &d, &[("a.jpg", "n1.jpg"), ("b.jpg", "n2.jpg")]);
    b.forms.rename.start = 500;
    b.after_names(named, false);
    assert_eq!((b.message.as_str(), b.forms.rename.start), ("Renamed 2 files", 500));
}

#[test]
fn ticking_the_box_makes_the_plan_again() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.cr3", "b.dng"] { fs::write(d.join(n), n).unwrap() }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    b.act(Act::Pick(0));
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "b".into();
    let shows = |b: &mut Bridge, start: &str| s.rest(b).iter().any(|t| t.text.starts_with(start));
    assert!(shows(&mut b, "a.cr3  to  b.cr3"));
    s.click_text(&mut b, "Keep the original name in the photo");
    assert!(b.forms.rename.keep);
    assert!(shows(&mut b, "b would share its tags with b.dng") && !shows(&mut b, "a.cr3  to  b.cr3"));
}
