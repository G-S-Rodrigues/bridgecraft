//! Renaming: the current photo stays the current one, a rename waits for what it goes by,
//! and the photos keep the names they had.
use super::*;
use super::timeline::photo_of;
use bridgecraft_core::entry::SortBy;
use bridgecraft_core::facts::Facts;
use bridgecraft_core::rename::Step;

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
