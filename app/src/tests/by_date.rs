//! The order by date taken, on made-up photos.
use super::*;
use super::startup::Kept;
use super::timeline::photo_of;
use super::work::handed;
use bridgecraft_core::entry::SortBy;
use bridgecraft_core::facts::Facts;

/// Names that go against the dates, two of the same second, and seconds apart.
const FIVE: [(&str, &str); 5] = [("a.jpg", "2025:06:14 10:00:03"), ("b.jpg", "2025:06:14 10:00:01"), ("c.jpg", "2025:06:14 10:00:05"), ("d.jpg", "2025:06:14 10:00:02"), ("e.jpg", "2025:06:14 10:00:02")];

/// The five, a photo without a date, a text and a folder, all read.
fn desk() -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    for (n, t) in FIVE { photo_of(&d.join(n), t, 24, 16) }
    picture(&d.join("z.png"));
    fs::write(d.join("notes.txt"), "no photo").unwrap();
    fs::create_dir(d.join("f")).unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    read(&mut b);
    (d, home, s, b)
}
/// Also waits for the date order, since a second reading leaves everything counted as read.
fn read(b: &mut Bridge) { until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates()) }
/// The files are listed, and nothing that was read of them is taken in.
fn listed(b: &mut Bridge, what: impl Fn(&Bridge) -> bool) {
    let start = Instant::now();
    while !what(b) {
        b.collect_news();
        assert!(start.elapsed() < WAIT, "never listed");
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// A photo's facts, as if it were taken at this second.
pub(super) fn facts_at(second: usize) -> Facts { Facts { taken: Some(format!("2025-06-14 10:{:02}:{:02}", second / 60, second % 60)), ..Default::default() } }
/// What a reading that started at `ticket` gives for this file.
pub(super) fn give(b: &mut Bridge, name: &str, ticket: u64, facts: Facts) {
    let p = b.files.entries.iter().find(|e| e.name == name).unwrap().path.clone();
    b.files.take_tags(p.clone(), ticket, Default::default());
    b.files.take_facts(p, ticket, facts);
}
/// Takes in what was given by hand, as a frame would.
pub(super) fn taken_in(b: &mut Bridge) {
    b.files.refilter();
    b.collect_tags();
}
fn pick_named(b: &mut Bridge, names_of: &[&str]) {
    for (i, n) in names_of.iter().enumerate() {
        let at = (0..b.files.shown.len()).find(|&i| b.files.at(i).unwrap().name == *n).unwrap();
        b.act(if i == 0 { Act::Pick(at) } else { Act::Click(at, egui::Modifiers { command: true, ..Default::default() }) });
    }
}

const BY_NAME: [&str; 8] = ["f", "a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg", "notes.txt", "z.png"];
const EARLIEST: [&str; 8] = ["f", "b.jpg", "d.jpg", "e.jpg", "a.jpg", "c.jpg", "notes.txt", "z.png"];
const LATEST: [&str; 8] = ["f", "c.jpg", "a.jpg", "d.jpg", "e.jpg", "b.jpg", "notes.txt", "z.png"];

#[test]
fn photos_go_by_the_date_taken() {
    let (_d, _home, s, mut b) = desk();
    assert_eq!(names(&b), BY_NAME);
    b.act(Act::View(View::Timeline));
    let timeline = names(&b).join(" ");
    b.act(Act::View(View::Thumbnails));
    b.act(Act::Sort(SortBy::Taken, false));
    assert_eq!(names(&b), EARLIEST);
    b.act(Act::Sort(SortBy::Taken, true));
    assert_eq!(names(&b), LATEST);
    b.act(Act::Sort(SortBy::Name, false));
    // The list in the toolbar, which stands above the other places that say "Name".
    let t = s.rest(&mut b);
    let list = t.iter().filter(|t| t.text == "Name").map(|t| t.at.center()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    s.click(&mut b, list);
    s.click_text(&mut b, "Date taken");
    assert_eq!((b.files.sort, names(&b)), ((SortBy::Taken, false), EARLIEST.to_vec()));
    b.act(Act::View(View::Timeline));
    assert_eq!(names(&b).join(" "), timeline);
    b.act(Act::View(View::Thumbnails));
    assert_eq!(names(&b), EARLIEST);
}

#[test]
fn the_cursor_stays_on_its_photo() {
    let (d, home) = (scratch(), scratch());
    for (n, t) in FIVE { photo_of(&d.join(n), t, 24, 16) }
    fs::write(d.join("notes.txt"), "no photo").unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    // Chosen before anything is read.
    let start = |filter: &str| {
        let mut b = open(&s.ctx, &d, &home);
        listed(&mut b, |b| b.files.entries.len() == 6);
        b.files.filter.text = filter.into();
        b.files.refilter();
        pick_named(&mut b, &["a.jpg", "c.jpg", "d.jpg"]);
        b.act(Act::Sort(SortBy::Taken, false));
        b
    };
    let chosen = |b: &Bridge| (current(b).to_owned(), { let mut p = picked(b); p.sort(); p.join(" ") });
    for filter in ["", ".jpg"] {
        let mut b = start(filter);
        let before = chosen(&b);
        assert_eq!((names(&b)[0], before.1.as_str()), ("a.jpg", "a.jpg c.jpg d.jpg"));
        read(&mut b);
        assert_eq!(names(&b)[..5], ["b.jpg", "d.jpg", "e.jpg", "a.jpg", "c.jpg"], "{filter}");
        assert_eq!(chosen(&b), before, "{filter}");
    }
    // In review, where the right arrow goes on by date.
    let mut b = start("");
    b.act(Act::Review(true));
    read(&mut b);
    assert_eq!(current(&b), "d.jpg");
    s.press(&mut b, egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::ArrowRight));
    assert_eq!(current(&b), "e.jpg");
    drop(b);
    // Files of subfolders, one with the name of another.
    fs::create_dir(d.join("sub")).unwrap();
    photo_of(&d.join("sub").join("a.jpg"), "2025:06:14 10:00:00", 24, 16);
    let mut b = open(&s.ctx, &d, &home);
    listed(&mut b, |b| b.files.entries.len() == 7);
    b.act(Act::Inside(true));
    // As many files as before, two of them of one name.
    listed(&mut b, |b| b.files.entries.iter().filter(|e| e.name == "a.jpg").count() == 2);
    pick_named(&mut b, &["c.jpg"]);
    b.act(Act::Sort(SortBy::Taken, false));
    read(&mut b);
    assert_eq!((names(&b)[..3].to_vec(), current(&b)), (vec!["a.jpg", "b.jpg", "d.jpg"], "c.jpg"));
    drop(b);

    // So many that the chosen one moves far out of sight.
    let (_empty, _files, _home, mut b) = handed(&s.ctx, (0..300).map(|i| format!("{i:03}.png")));
    b.act(Act::Pick(5));
    b.act(Act::Sort(SortBy::Taken, false));
    s.rest(&mut b);
    for i in 0..300 { give(&mut b, &format!("{i:03}.png"), 1, facts_at(299 - i)) }
    b.files.refilter();
    let shown = s.rest(&mut b);
    assert_eq!((current(&b), b.files.cursor), ("005.png", 294));
    // Its neighbour, since the panels name the chosen one wherever it is.
    assert!(shown.iter().any(|t| t.text == "006.png" && t.clip.contains(t.at.center())), "not on screen");
}

#[test]
fn the_status_says_what_the_date_order_waits_for() {
    let ctx = egui::Context::default();
    let (_empty, _files, _home, mut b) = handed(&ctx, (0..6).map(|i| format!("{i}.jpg")));
    let all = |b: &Bridge| b.files.entries.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
    b.act(Act::Sort(SortBy::Taken, false));
    let says = |b: &Bridge, what: &str| assert!(b.status_text().ends_with(what), "{}", b.status_text());
    let silent = |b: &Bridge| assert!(!["Date order", "without a date", "can't be read"].iter().any(|w| b.status_text().contains(w)), "{}", b.status_text());
    b.files.refilter();
    says(&b, "0 of 6 read. Date order is waiting for 6 files. Refresh reads them now");
    let files = all(&b);
    b.files.await_dates(files, 1);
    says(&b, "0 of 6 read. Date order is waiting");
    for i in 0..3 { give(&mut b, &format!("{i}.jpg"), 1, facts_at(i)) }
    taken_in(&mut b);
    assert_eq!(b.status_text(), "6 items. 3 of 6 read. Date order is waiting");
    b.act(Act::View(View::Timeline));
    silent(&b);
    b.act(Act::View(View::Thumbnails));
    for i in 3..6 { give(&mut b, &format!("{i}.jpg"), 1, facts_at(i)) }
    taken_in(&mut b);
    silent(&b);
    // A newcomer that stays unread.
    fs::write(_files.join("new.jpg"), "x").unwrap();
    let mut entries = b.files.entries.clone();
    entries.push(bridgecraft_core::entry::load(&_files.join("new.jpg")).unwrap());
    b.files.replace(entries);
    says(&b, "6 of 7 read. Date order is waiting for 1 file. Refresh reads it now");

    let (_empty, _files, _home, mut b) = handed(&ctx, (0..1003).map(|i| format!("{i:04}.jpg")));
    let mut entries = b.files.entries.clone();
    entries[1].online_only = true;
    b.files.replace(entries);
    b.act(Act::Sort(SortBy::Taken, false));
    give(&mut b, "0000.jpg", 1, facts_at(1));
    give(&mut b, "0002.jpg", 1, Facts { unreadable: true, ..Default::default() });
    for i in 3..1003 { give(&mut b, &format!("{i:04}.jpg"), 1, Facts::default()) }
    taken_in(&mut b);
    says(&b, "1\u{a0}000 photos without a date taken, at the end. 2 photos can't be read, so their dates aren't known");
    b.files.filter.text = "0000.jpg".into();
    b.files.refilter();
    silent(&b);
    b.files.filter.text = "0003.jpg".into();
    b.files.refilter();
    says(&b, "1 photo without a date taken, at the end");
    b.files.filter.text = "0002.jpg".into();
    b.files.refilter();
    says(&b, "1 photo can't be read, so its date isn't known");
    b.files.filter.text.clear();
    b.files.refilter();
    b.act(Act::View(View::Timeline));
    silent(&b);
    b.act(Act::View(View::Thumbnails));
    b.act(Act::Sort(SortBy::Name, false));
    silent(&b);
}

/// Three photos in a folder, in the order of their dates.
pub(super) fn three() -> (Scratch, Scratch, Bridge) {
    let (d, home) = (scratch(), scratch());
    for (n, t) in [("a.jpg", "2025:06:14 10:00:01"), ("b.jpg", "2025:06:14 10:00:02"), ("c.jpg", "2025:06:14 10:00:03")] { photo_of(&d.join(n), t, 24, 16) }
    let mut b = open(&egui::Context::default(), &d, &home);
    b.act(Act::Sort(SortBy::Taken, false));
    read(&mut b);
    assert_eq!(names(&b), ["a.jpg", "b.jpg", "c.jpg"]);
    (d, home, b)
}

#[test]
fn a_refresh_sorts_once_by_the_new_dates() {
    let (d, _home, mut b) = three();
    photo_of(&d.join("a.jpg"), "2025:06:14 10:00:09", 24, 16);
    photo_of(&d.join("b.jpg"), "2025:06:14 10:00:08", 24, 16);
    b.act(Act::Refresh);
    b.take_opened(WAIT);
    // What was read before still counts as read.
    assert!(b.is_all_read());
    assert_eq!(names(&b), ["a.jpg", "b.jpg", "c.jpg"]);
    assert!(b.status_text().ends_with("Date order is waiting"), "{}", b.status_text());
    let mut seen = vec![names(&b).join(" ")];
    until(&mut b, "sorted by the new dates", |b| {
        let now = names(b).join(" ");
        if seen.last() != Some(&now) { seen.push(now) }
        !b.files.waits_for_dates()
    });
    assert_eq!(seen, ["a.jpg b.jpg c.jpg", "c.jpg b.jpg a.jpg"]);
}

#[test]
fn a_rename_after_a_refresh_uses_the_right_dates() {
    let (d, _home, mut b) = three();
    b.act(Act::Refresh);
    let step = |from: &str, to: &str| bridgecraft_core::rename::Step { from: d.join(from), to: d.join(to) };
    b.run_rename(vec![step("a.jpg", "b.jpg"), step("b.jpg", "c.jpg"), step("c.jpg", "d.jpg")], false);
    until(&mut b, "sorted", |b| b.is_all_read() && !b.files.waits_for_dates());
    let mut want: Vec<_> = ["b.jpg", "c.jpg", "d.jpg"].iter().map(|n| (bridgecraft_core::timeline::said(&bridgecraft_core::facts::read(&d.join(n))).unwrap(), *n)).collect();
    want.sort();
    assert_eq!(names(&b), want.iter().map(|w| w.1).collect::<Vec<_>>());
}

#[test]
fn the_date_order_is_remembered() {
    let (d, home, mut kept) = (scratch(), scratch(), Kept::default());
    for (n, t) in FIVE { photo_of(&d.join(n), t, 24, 16) }
    let ctx = egui::Context::default();
    let language = |code| crate::lang::set(crate::lang::ALL.iter().find(|l| l.code == code).unwrap());
    let mut b = open(&ctx, &d, &home);
    language("de");
    b.act(Act::Sort(SortBy::Taken, true));
    eframe::App::save(&mut b, &mut kept);
    drop(b);
    language("fr");
    let mut b = open(&ctx, &d, &home);
    b.recall_look(&kept);
    assert_eq!(b.files.sort, (SortBy::Taken, true));
    listed(&mut b, |b| b.files.entries.len() == 5);
    let mut seen = vec![names(&b).join(" ")];
    assert_eq!(seen, ["a.jpg b.jpg c.jpg d.jpg e.jpg"]);
    until(&mut b, "read", |b| {
        let now = names(b).join(" ");
        if seen.last() != Some(&now) { seen.push(now) }
        b.is_all_read() && !b.files.waits_for_dates()
    });
    assert_eq!(seen, ["a.jpg b.jpg c.jpg d.jpg e.jpg", "c.jpg a.jpg d.jpg e.jpg b.jpg"]);
}

/// The heading of the List view's date column, with its colour, and what the cells below it say.
fn date_column(s: &Screen, b: &mut Bridge) -> (String, bool, Vec<String>, egui::Pos2) {
    s.rest(b);
    let found: Vec<_> = s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape {
        egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()), t.galley.job.sections.first().map(|s| s.format.color))),
        _ => None,
    }).collect();
    let level = |a: &Rect, b: &Rect| (a.center().y - b.center().y).abs() < 1.0;
    let has = |word: &str, at: &Rect| found.iter().any(|f| f.0 == word && level(&f.1, at));
    let head = found.iter().find(|f| (f.0 == "Date modified" || f.0 == "Date taken") && has("Size", &f.1) && has("Type", &f.1)).expect("the headings");
    let cells = found.iter().filter(|f| (f.1.min.x - head.1.min.x).abs() < 1.0 && f.1.min.y > head.1.max.y && !f.0.is_empty()).map(|f| f.0.clone()).collect();
    (head.0.clone(), head.2 == Some(color::GOLD), cells, head.1.center())
}

#[test]
fn the_list_shows_the_date_it_is_sorted_by() {
    let s = Screen::new(vec2(1360.0, 860.0));
    let (_empty, _files, _home, mut b) = handed(&s.ctx, ["a.jpg", "b.jpg", "c.jpg", "d.jpg"].into_iter().map(String::from));
    let mut entries = b.files.entries.clone();
    // The files' own days, in another order than those taken. Noon, so that no time zone turns them into another day.
    for (e, day) in entries.iter_mut().zip([3, 1, 2, 4]) { e.modified = Some(std::time::UNIX_EPOCH + Duration::from_secs(1_577_880_000 + day * 86_400)) }
    b.files.replace(entries);
    b.act(Act::View(View::List));
    let taken = |day: u32| Facts { taken: Some(format!("2025-06-{day:02} 12:00:00")), ..Default::default() };
    let all = [("a.jpg", taken(12)), ("b.jpg", taken(13)), ("c.jpg", taken(11)), ("d.jpg", Facts::default())];
    b.act(Act::Sort(SortBy::Modified, false));
    b.act(Act::Sort(SortBy::Taken, false));
    for (n, f) in &all[..3] { give(&mut b, n, 1, f.clone()) }
    b.files.refilter();
    let (head, marked, cells, _) = date_column(&s, &mut b);
    assert_eq!((head.as_str(), marked), ("Date modified", true));
    assert_eq!(cells, ["2020-01-02", "2020-01-03", "2020-01-04", "2020-01-05"]);
    give(&mut b, "d.jpg", 1, all[3].1.clone());
    b.files.refilter();
    let days = ["2025-06-11", "2025-06-12", "2025-06-13"];
    let by_date = |s: &Screen, b: &mut Bridge| {
        let (head, marked, cells, at) = date_column(s, b);
        assert_eq!((head.as_str(), marked), ("Date taken", true));
        (cells, at)
    };
    assert_eq!(by_date(&s, &mut b).0, days);
    assert_eq!(names(&b), ["c.jpg", "a.jpg", "b.jpg", "d.jpg"]);
    // As during a Refresh.
    let files = b.files.entries.iter().map(|e| e.path.clone()).collect();
    b.files.await_dates(files, 100);
    assert_eq!(by_date(&s, &mut b).0, days);
    for (n, f) in &all { give(&mut b, n, 100, f.clone()) }
    b.files.refilter();
    let at = by_date(&s, &mut b).1;
    s.click(&mut b, at);
    assert_eq!(by_date(&s, &mut b).0, ["2025-06-13", "2025-06-12", "2025-06-11"]);
    assert_eq!(names(&b), ["b.jpg", "a.jpg", "c.jpg", "d.jpg"]);
    b.act(Act::Sort(SortBy::Name, false));
    let (head, marked, cells, _) = date_column(&s, &mut b);
    assert_eq!((head.as_str(), marked), ("Date modified", false));
    assert_eq!(cells, ["2020-01-04", "2020-01-02", "2020-01-03", "2020-01-05"]);
}

#[test]
fn assistants_are_told_an_order_they_know() {
    let ctx = egui::Context::default();
    let (_empty, _files, home, mut b) = handed(&ctx, ["a.jpg", "b.jpg"].into_iter().map(String::from));
    b.act(Act::Assistants(true));
    let at = bridgecraft_core::link::windows(&home.join("config")).pop().unwrap();
    let told = |b: &mut Bridge| {
        let at = at.clone();
        let asking = std::thread::spawn(move || bridgecraft_core::link::ask(&at, &bridgecraft_core::link::Request::State));
        while !asking.is_finished() { b.answer_assistants(&ctx); std::thread::sleep(Duration::from_millis(2)) }
        asking.join().unwrap().unwrap().0.sort
    };
    b.act(Act::Sort(SortBy::Size, true));
    give(&mut b, "a.jpg", 1, facts_at(2));
    b.act(Act::Sort(SortBy::Taken, false));
    b.files.refilter();
    assert_eq!(told(&mut b), (SortBy::Size, true));
    give(&mut b, "b.jpg", 1, facts_at(1));
    b.files.refilter();
    assert_eq!(told(&mut b), (SortBy::Manual, false));
    assert_eq!(names(&b), ["b.jpg", "a.jpg"]);
    b.act(Act::Sort(SortBy::Name, false));
    assert_eq!(told(&mut b), (SortBy::Name, false));
}

/// How long the window says it may sleep before it draws again.
fn sleeps(s: &Screen, b: &mut Bridge) -> Duration {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), s.size)), ..Default::default() };
    let mut delay = Duration::ZERO;
    // What scrolls takes some frames to come to rest.
    for _ in 0..100 {
        let mut out = s.ctx.run_ui(input.clone(), |ui| b.frame(ui));
        out.textures_delta.clear();
        delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        if !delay.is_zero() { break }
    }
    delay
}

#[test]
fn dates_rewritten_by_another_program_change_the_order_once() {
    let s = Screen::new(vec2(1360.0, 860.0));
    let all = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"];
    let (_empty, files, _home, mut b) = handed(&s.ctx, all.into_iter().map(String::from));
    b.act(Act::Sort(SortBy::Taken, false));
    for (i, n) in all.iter().enumerate() { give(&mut b, n, 1, facts_at(i)) }
    taken_in(&mut b);
    assert_eq!(names(&b), all);
    // So long that no frame of this test outlasts it.
    let hour = Duration::from_secs(3600);
    b.files.calm = Some(hour);
    // One by one, as the watcher reads them, with a frame after each.
    let mut seen = vec![names(&b).join(" ")];
    for (i, n) in all.iter().enumerate() {
        give(&mut b, n, 10 + i as u64, facts_at(20 - i));
        taken_in(&mut b);
        if seen.last() != Some(&names(&b).join(" ")) { seen.push(names(&b).join(" ")) }
    }
    assert_eq!(seen, ["a.jpg b.jpg c.jpg d.jpg"]);
    assert!(b.waits_for_dates());
    // Asleep until the time is up.
    let left = sleeps(&s, &mut b);
    assert!(left <= hour && left > hour / 2, "{left:?}");
    // The usual time again, which is soon up.
    b.files.calm = None;
    until(&mut b, "sorted once they stop", |b| {
        let now = names(b).join(" ");
        if seen.last() != Some(&now) { seen.push(now) }
        !b.waits_for_dates()
    });
    assert_eq!(seen, ["a.jpg b.jpg c.jpg d.jpg", "d.jpg c.jpg b.jpg a.jpg"]);
    assert_eq!(sleeps(&s, &mut b), Duration::MAX);

    // The owner's own choice doesn't wait.
    b.files.calm = Some(hour);
    give(&mut b, "a.jpg", 30, facts_at(0));
    taken_in(&mut b);
    assert_eq!(names(&b), ["d.jpg", "c.jpg", "b.jpg", "a.jpg"]);
    b.act(Act::Sort(SortBy::Taken, true));
    assert_eq!(names(&b), ["b.jpg", "c.jpg", "d.jpg", "a.jpg"]);
    // Nor does a new file.
    fs::write(files.join("e.jpg"), "x").unwrap();
    let mut entries = b.files.entries.clone();
    entries.push(bridgecraft_core::entry::load(&files.join("e.jpg")).unwrap());
    b.files.replace(entries);
    give(&mut b, "e.jpg", 40, facts_at(30));
    taken_in(&mut b);
    assert_eq!(names(&b), ["e.jpg", "b.jpg", "c.jpg", "d.jpg", "a.jpg"]);
    // Nor a Refresh, also while rewritten dates are waiting.
    give(&mut b, "a.jpg", 50, facts_at(40));
    taken_in(&mut b);
    assert!(b.waits_for_dates());
    let paths = b.files.entries.iter().map(|e| e.path.clone()).collect();
    b.files.await_dates(paths, 100);
    for (i, n) in ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"].iter().enumerate() { give(&mut b, n, 100, facts_at(i)) }
    taken_in(&mut b);
    assert_eq!(names(&b), ["e.jpg", "d.jpg", "c.jpg", "b.jpg", "a.jpg"]);
    assert!(!b.waits_for_dates());
}

#[test]
fn the_timeline_waits_for_the_new_dates_too() {
    let (d, _home, mut b) = three();
    b.act(Act::Sort(SortBy::Name, false));
    b.act(Act::View(View::Timeline));
    photo_of(&d.join("a.jpg"), "2025:06:14 10:00:09", 24, 16);
    b.act(Act::Refresh);
    b.take_opened(WAIT);
    assert!(b.is_all_read() && b.waits_for_dates());
    until(&mut b, "the timeline by the new dates", |b| !b.waits_for_dates());
    // Newest first.
    assert_eq!(names(&b), ["a.jpg", "c.jpg", "b.jpg"]);
}

#[test]
fn the_timeline_waits_while_its_order_is_rationed() {
    let (_empty, _files, _home, mut b) = handed(&egui::Context::default(), (0..1001).map(|i| format!("{i:04}.jpg")));
    b.act(Act::View(View::Timeline));
    for i in 0..1001 { give(&mut b, &format!("{i:04}.jpg"), 1, facts_at(i)) }
    taken_in(&mut b);
    assert!(!b.waits_for_dates());
    // News that a large folder is not yet filtered again for.
    b.filtered_just_now(Duration::from_secs(3600));
    let first = b.files.entries[0].path.clone();
    b.mark(first, Edit::Rating(1));
    assert!(b.is_all_read() && b.waits_for_dates());
    b.filtered_just_now(Duration::ZERO);
    b.collect_tags();
    assert!(!b.waits_for_dates());
}

#[test]
fn the_filmstrips_row_follows_a_later_sort() {
    let s = Screen::new(vec2(1360.0, 860.0));
    let (_empty, files, _home, mut b) = handed(&s.ctx, (0..300).map(|i| format!("{i:03}.png")));
    b.act(Act::View(View::Filmstrip));
    b.act(Act::Pick(150));
    b.act(Act::Sort(SortBy::Taken, false));
    for i in 0..300 { give(&mut b, &format!("{i:03}.png"), 1, facts_at(1000 + i)) }
    b.files.refilter();
    s.rest(&mut b);
    // A hundred more, all taken before these.
    let mut entries = b.files.entries.clone();
    for i in 0..100 {
        let p = files.join(format!("x{i:02}.png"));
        fs::write(&p, "x").unwrap();
        entries.push(bridgecraft_core::entry::load(&p).unwrap());
    }
    b.files.replace(entries);
    for i in 0..100 { give(&mut b, &format!("x{i:02}.png"), 5, facts_at(i)) }
    b.files.refilter();
    let shown = s.rest(&mut b);
    assert_eq!((current(&b), b.files.cursor), ("150.png", 250));
    // Its neighbour, since the panels name the chosen one wherever the row is.
    assert!(shown.iter().any(|t| t.text == "151.png" && t.clip.contains(t.at.center())), "not on screen");
}
