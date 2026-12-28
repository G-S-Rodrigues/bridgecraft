//! Photos further away, kept ready while there is memory for them.
use super::*;
use crate::ahead;
use crate::tagger::{Did, Stamps};
use crate::thumbs::PREVIEW;
use bridgecraft_core::entry::SortBy;
use bridgecraft_core::library::Source;
use bridgecraft_core::rename::Step;
use bridgecraft_core::xmp::Tags;

const G: u64 = 1 << 30;

/// The window on so many photos, each cheap to decode and to enlarge, before the grid was ever drawn.
fn folder(many: usize) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for i in 0..many { image::RgbImage::from_fn(360, 4, |x, _| image::Rgb([x as u8, 90, 90])).save(dir.join(format!("p{i:03}.png"))).unwrap() }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    (home, s, b)
}

/// Frames until `ok`.
fn frames(s: &Screen, b: &mut Bridge, what: &str, mut ok: impl FnMut(&mut Bridge) -> bool) {
    let start = Instant::now();
    loop {
        s.frame(b, vec![]);
        if ok(b) { return }
        assert!(start.elapsed() < WAIT, "never happened: {what}, with {} kept", b.thumbs.kept_photos());
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// Frames until no picture is on its way, then a few more.
fn loaded(s: &Screen, b: &mut Bridge) {
    frames(s, b, "all loaded", |b| b.thumbs.loading() == 0);
    s.rest(b);
}
/// The first photo in review, with memory for all of them.
fn review_with_room(b: &mut Bridge) {
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    b.thumbs.say_free(64 * G);
}
/// The large pictures that were decoded, or begun, each photo's as often as it was.
fn large(b: &Bridge) -> Vec<PathBuf> { b.thumbs.decoded().into_iter().filter(|d| d.1 == PREVIEW).map(|d| d.0).collect() }
fn each_once(b: &Bridge) -> bool {
    let all = large(b);
    all.iter().collect::<std::collections::HashSet<_>>().len() == all.len()
}

#[test]
fn with_free_memory_the_whole_folder_becomes_ready() {
    for view in [None, Some(View::Filmstrip)] {
        let (_home, s, mut b) = folder(60);
        b.act(Act::Pick(0));
        match view { Some(v) => b.act(Act::View(v)), None => b.act(Act::Review(true)) }
        b.thumbs.say_free(64 * G);
        loaded(&s, &mut b);
        assert_eq!(b.thumbs.kept_photos(), 60, "{}", if view.is_some() { "in the Filmstrip view" } else { "in review" });
        assert!(each_once(&b) && large(&b).len() == 60, "each decoded once");
    }
}

#[test]
fn stars_and_dates_come_first() {
    let (_home, s, mut b) = folder(60);
    // As while one file has not been read yet.
    b.files.progress.read -= 1;
    review_with_room(&mut b);
    loaded(&s, &mut b);
    let first = b.thumbs.kept_photos();
    assert!(first <= 12, "only the neighbours and what the bar shows: {first}");
    b.files.progress.read += 1;
    frames(&s, &mut b, "the rest, though nothing else changes", |b| b.thumbs.kept_photos() == 60);
}

#[test]
fn going_back_decodes_nothing() {
    let (_home, s, mut b) = folder(60);
    review_with_room(&mut b);
    frames(&s, &mut b, "all kept", |b| b.thumbs.kept_photos() == 60 && b.thumbs.loading() == 0);
    let step = |b: &mut Bridge, by| {
        b.act(Act::Step(by));
        s.frame(b, vec![]);
        let at = b.files.current().unwrap().path.clone();
        assert!(b.thumbs.state_of(&at, b.look.thumb).0, "ready in the frame of the step, at {at:?}");
    };
    for _ in 0..40 { step(&mut b, 1) }
    loaded(&s, &mut b);
    let before = b.thumbs.decoded();
    for _ in 0..40 { step(&mut b, -1) }
    loaded(&s, &mut b);
    assert_eq!(b.thumbs.decoded(), before, "nothing on the way back");
    assert!(each_once(&b));
}

#[test]
fn the_grid_stops_it_and_space_goes_on() {
    let (_home, s, mut b) = folder(60);
    b.thumbs.hold_far(true);
    review_with_room(&mut b);
    // The neighbours are decoded as ever, however long that takes here.
    frames(&s, &mut b, "the neighbours are kept", |b| b.thumbs.kept_photos() >= 9);
    assert!(b.thumbs.waiting_to_be_kept() > 0);
    b.act(Act::Review(false));
    s.rest(&mut b);
    assert_eq!(b.thumbs.waiting_to_be_kept(), 0, "nothing waits in the grid");
    let kept = b.thumbs.kept_photos();
    assert!(kept >= 9, "what is there stays: {kept}");
    b.thumbs.hold_far(false);
    b.act(Act::Review(true));
    frames(&s, &mut b, "the rest is made after coming back", |b| b.thumbs.kept_photos() == 60);
}

#[test]
fn another_order_or_filter_counts_at_once() {
    let (_home, s, mut b) = folder(60);
    review_with_room(&mut b);
    b.act(Act::Pick(30));
    frames(&s, &mut b, "all kept", |b| b.thumbs.kept_photos() == 60 && b.thumbs.loading() == 0);
    b.act(Act::Sort(SortBy::Name, true));
    loaded(&s, &mut b);
    let at = b.files.cursor;
    assert_eq!(b.files.at(at).unwrap().name, "p030.png");
    // Three ahead and then one behind, in the order shown now.
    let ranks: Vec<_> = [at + 9, at + 10, at + 11, at - 4].map(|i| b.thumbs.rank_of(&b.files.at(i).unwrap().path)).into();
    assert!(ranks.iter().all(Option::is_some) && ranks.is_sorted() && ranks[0] <= Some(12), "{ranks:?}");
    assert!(each_once(&b));
}

/// The first of 60 photos, or another, in review, with all of them kept.
fn all_kept(at: usize) -> (Scratch, Screen, Bridge) {
    let (home, s, mut b) = folder(60);
    b.act(Act::Pick(at));
    b.act(Act::Review(true));
    b.thumbs.keep_at_most(1 << 40);
    frames(&s, &mut b, "all kept", |b| b.thumbs.kept_photos() == 60 && b.thumbs.loading() == 0);
    s.rest(&mut b);
    (home, s, b)
}
/// Two readings with so little free that about half of what is kept has to go.
fn say_little(b: &mut Bridge) {
    let free = 2 * G - b.thumbs.kept_bytes() / 2;
    for _ in 0..2 { b.thumbs.say_free(free) }
}
fn texture(b: &mut Bridge) -> egui::TextureId {
    let at = b.files.current().unwrap().path.clone();
    match b.thumbs.get(&at, PREVIEW) { Pic::Ready(t) => t.id(), _ => panic!("the photo in sight is gone") }
}

#[test]
fn little_free_memory_gives_the_furthest_up() {
    let (_home, s, mut b) = all_kept(0);
    let shown = texture(&mut b);
    say_little(&mut b);
    s.frame(&mut b, vec![]);
    let left = b.thumbs.kept_photos();
    assert!((12..45).contains(&left), "about half is left: {left}");
    let at = |b: &mut Bridge, name: &str| b.files.entries.iter().find(|e| e.name == name).unwrap().path.clone();
    let (near, far) = (at(&mut b, "p001.png"), at(&mut b, "p059.png"));
    assert!(b.thumbs.is_kept(&near) && !b.thumbs.is_kept(&far), "the furthest went first");
    let before = b.thumbs.decoded();
    for frame in 0..50 {
        s.frame(&mut b, vec![]);
        assert_eq!(texture(&mut b), shown, "frame {frame}");
    }
    assert_eq!((b.thumbs.decoded(), b.thumbs.kept_photos()), (before, left), "and nothing is made again");
}

#[test]
fn it_comes_back_when_memory_does() {
    let (_home, s, mut b) = all_kept(0);
    say_little(&mut b);
    s.frame(&mut b, vec![]);
    let left = b.thumbs.kept_photos();
    assert!(left < 45, "given up first: {left}");
    for _ in 0..9 { b.thumbs.say_free(64 * G) }
    s.rest(&mut b);
    assert_eq!(b.thumbs.kept_photos(), left, "not yet");
    b.thumbs.say_free(64 * G);
    frames(&s, &mut b, "all kept again", |b| b.thumbs.kept_photos() == 60 && b.thumbs.loading() == 0);
    let made = large(&b);
    assert!(made.iter().all(|p| made.iter().filter(|q| *q == p).count() <= 2), "each made once more at most");
}

#[test]
fn a_hidden_window_gives_up_too() {
    let (_home, _s, mut b) = all_kept(0);
    say_little(&mut b);
    b.heed_memory();
    assert!(b.thumbs.kept_photos() < 45, "without a frame: {}", b.thumbs.kept_photos());
}

#[test]
fn in_the_tray_little_is_held() {
    let (_home, s, mut b) = all_kept(30);
    b.tray.hidden = true;
    b.heed_memory();
    assert_eq!(b.thumbs.kept_photos(), 12, "the photo in sight and its neighbours");
    assert_eq!(b.thumbs.waiting_to_be_kept(), 0);
    b.tray.hidden = false;
    b.heed_memory();
    frames(&s, &mut b, "all back", |b| b.thumbs.kept_photos() == 60);
}

#[test]
fn at_rest_nothing_is_drawn() {
    let (_home, s, mut b) = all_kept(0);
    let repaints = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = repaints.clone();
    s.ctx.set_request_repaint_callback(move |_| { counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst); });
    for _ in 0..10 { b.thumbs.say_free(22 * G / 10) }
    assert_eq!(repaints.load(std::sync::atomic::Ordering::SeqCst), 0, "no frame is asked for");
}

#[test]
fn the_memory_is_chosen_in_the_window_menu() {
    let (_home, s, mut b) = folder(1);
    let choose = |b: &mut Bridge| {
        s.click_text(b, "Window");
        s.click_text(b, "Memory for photos");
    };
    choose(&mut b);
    s.click_text(&mut b, "8 GB, about 610 photos");
    assert_eq!(b.look.memory, 8);
    choose(&mut b);
    // A radio button that is marked has a dot in its ring.
    let rings = |b: &mut Bridge, row: &str| {
        let at = s.rest(b).into_iter().find(|t| t.text == row).unwrap_or_else(|| panic!("{row} is not on screen")).at;
        s.shapes(b, vec![]).into_iter().filter(|c| matches!(&c.shape, egui::Shape::Circle(o) if o.center.y > at.min.y && o.center.y < at.max.y && o.center.x < at.min.x && o.center.x > at.min.x - 30.0)).count()
    };
    let (marked, not) = (rings(&mut b, "8 GB, about 610 photos"), rings(&mut b, "4 GB, about 180 photos"));
    assert!(marked > not, "the row is marked: {marked} and {not}");
}

#[test]
fn less_memory_counts_at_once() {
    let (_home, s, mut b) = all_kept(0);
    let shown = texture(&mut b);
    assert_eq!(b.thumbs.room(), ahead::most_kept(4));
    b.look.memory = 2;
    s.frame(&mut b, vec![]);
    assert_eq!((b.thumbs.room(), b.thumbs.decoding_share()), (ahead::most_kept(2), Some(ahead::decoding(2))), "in the next frame");
    b.look.memory = 4;
    // Strips are too small to fill any setting, so the room itself is made small.
    let one = b.thumbs.kept_bytes() / 60;
    b.thumbs.keep_at_most(20 * one);
    s.frame(&mut b, vec![]);
    let left = b.thumbs.kept_photos();
    assert!((18..=22).contains(&left), "room for 20: {left}");
    let at = |b: &Bridge, name: &str| b.files.entries.iter().find(|e| e.name == name).unwrap().path.clone();
    assert!(b.thumbs.is_kept(&at(&b, "p001.png")) && !b.thumbs.is_kept(&at(&b, "p059.png")), "the nearest stay");
    assert_eq!(texture(&mut b), shown);
    b.thumbs.keep_at_most(1 << 40);
    frames(&s, &mut b, "all kept again", |b| b.thumbs.kept_photos() == 60);
}

#[test]
fn far_ones_are_asked_for_again_once_memory_is_back() {
    let (_home, s, mut b) = folder(60);
    b.thumbs.hold_far(true);
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    // Until a reading is known there is no room for far ones. So this waits for all others, the bar's too:
    // one that came later would take the room, or be counted below.
    loaded(&s, &mut b);
    b.thumbs.say_free(64 * G);
    // The neighbours are decoded as ever, however long that takes here.
    frames(&s, &mut b, "the neighbours are kept", |b| b.thumbs.kept_photos() >= 9);
    // More is kept than a photo at its largest takes, so that there is room for one further away, and the
    // same room at each of the readings below. Two, since a late neighbour takes the place of one.
    for name in ["elsewhere", "and there"] {
        b.thumbs.keep_one(name.into(), eframe::egui::ColorImage::filled([2600, 2600], eframe::egui::Color32::BLACK));
    }
    b.thumbs.say_free(22 * G / 10);
    s.rest(&mut b);
    assert!(b.thumbs.waiting_to_be_kept() > 0, "one waits");
    b.thumbs.say_free(G);
    s.rest(&mut b);
    assert_eq!(b.thumbs.waiting_to_be_kept(), 0, "nothing far waits");
    b.thumbs.say_free(22 * G / 10);
    s.rest(&mut b);
    assert!(b.thumbs.waiting_to_be_kept() > 0, "asked for again, with nothing else changed");
}

#[test]
fn a_file_replaced_outside_is_not_shown_as_before() {
    let (_home, s, mut b) = all_kept(0);
    let path = b.files.entries.iter().find(|e| e.name == "p020.png").unwrap().path.clone();
    let listed = |b: &Bridge| b.files.entries.iter().any(|e| e.path == path);
    fs::remove_file(&path).unwrap();
    frames(&s, &mut b, "it is gone from the list", |b| !listed(b));
    assert!(!b.thumbs.is_kept(&path), "its picture goes with it");
    image::RgbImage::from_fn(360, 4, |x, _| image::Rgb([90, x as u8, 90])).save(&path).unwrap();
    frames(&s, &mut b, "the new one is kept", |b| listed(b) && b.thumbs.is_kept(&path) && b.thumbs.loading() == 0);
    assert_eq!(large(&b).iter().filter(|p| **p == path).count(), 2, "the new one was decoded");
}

/// A photo of so many rows. Its picture is as high, which tells it from others.
fn strip(p: &Path, rows: u32) { image::RgbImage::from_fn(360, rows, |x, _| image::Rgb([x as u8, 90, 90])).save(p).unwrap() }
fn rows(i: usize) -> usize { 4 + i % 7 }
fn named(b: &Bridge, name: &str) -> PathBuf { b.files.entries.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("no {name}")).path.clone() }
fn pick(b: &mut Bridge, name: &str) {
    let at = (0..).find(|&i| b.files.at(i).unwrap_or_else(|| panic!("no {name}")).name == name).unwrap();
    b.act(Act::Pick(at));
}
/// How many rows the photo of the large picture of this file has. The picture has to be there.
fn high(b: &mut Bridge, name: &str) -> usize {
    let path = named(b, name);
    match b.thumbs.get(&path, PREVIEW) { Pic::Ready(t) => t.resolution()[1] * 360 / t.resolution()[0], _ => panic!("no picture of {name}") }
}
/// `n` photos of different heights, one of them in review, with all of them kept. What goes to the
/// Recycle Bin is removed.
fn ready(n: usize, at: usize) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for i in 0..n { strip(&dir.join(format!("p{i:03}.png")), rows(i) as u32) }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    b.to_bin = |all| all.iter().try_for_each(|p| fs::remove_file(p).map_err(|e| e.to_string()));
    b.act(Act::Pick(at));
    b.act(Act::Review(true));
    b.thumbs.keep_at_most(1 << 40);
    frames(&s, &mut b, "all kept", |b| b.thumbs.kept_photos() == n && b.thumbs.loading() == 0);
    s.rest(&mut b);
    (home, s, b)
}
/// Every photo has the picture that was made of it.
fn each_has_its_own(b: &mut Bridge) {
    let names: Vec<String> = b.files.entries.iter().map(|e| e.name.clone()).collect();
    for name in names { assert_eq!(high(b, &name), rows(name[1..4].parse().unwrap()), "{name}") }
}

#[test]
fn a_delete_keeps_all_other_photos_ready() {
    let (_home, s, mut b) = ready(24, 5);
    let (gone, next) = (named(&b, "p005.png"), named(&b, "p006.png"));
    let before = b.thumbs.decoded();
    b.act(Act::Bin);
    s.frame(&mut b, vec![]);
    assert!(!gone.exists() && b.files.current().unwrap().path == next, "{}", b.message);
    assert!(b.thumbs.state_of(&next, b.look.thumb).0, "ready in the first frame");
    assert!(!b.thumbs.is_kept(&gone), "nothing stays of the deleted one");
    loaded(&s, &mut b);
    assert_eq!(b.thumbs.decoded(), before, "nothing is decoded again");
    assert_eq!(b.thumbs.kept_photos(), 23);
    each_has_its_own(&mut b);
}

#[test]
fn clearing_the_rejects_keeps_the_others() {
    let (_home, s, mut b) = ready(24, 5);
    for (name, rating) in [("p010.png", -1), ("p011.png", -1), ("p012.png", -1), ("p015.png", 5)] {
        pick(&mut b, name);
        b.act(Act::Tag(Edit::Rating(rating)));
    }
    pick(&mut b, "p005.png");
    frames(&s, &mut b, "saved and shown", |b| b.tagger.pending == 0 && b.thumbs.loading() == 0);
    s.rest(&mut b);
    let before = b.thumbs.decoded();
    b.act(Act::AskRejects);
    b.act(Act::BinRejects);
    frames(&s, &mut b, "moved", |b| !b.moving.is_busy());
    loaded(&s, &mut b);
    assert_eq!(b.files.entries.len(), 21, "{}", b.message);
    assert_eq!(b.thumbs.decoded(), before, "nothing is decoded again");
    assert_eq!(b.thumbs.kept_photos(), 21);
    each_has_its_own(&mut b);
}

#[test]
fn a_photo_changed_just_before_a_delete_is_made_again() {
    let (_home, s, mut b) = ready(24, 5);
    let changed = named(&b, "p008.png");
    let len = fs::metadata(&changed).unwrap().len();
    strip(&changed, 14);
    assert_ne!(fs::metadata(&changed).unwrap().len(), len, "its size tells, whatever the clock says");
    b.act(Act::Bin);
    loaded(&s, &mut b);
    assert_eq!(high(&mut b, "p008.png"), 14);
}

/// Its name can be taken by another photo before a slow list is there, and then an old picture under it
/// would be shown for that one.
#[test]
fn a_photo_that_left_has_no_picture_while_a_slow_list_is_awaited() {
    let home = scratch();
    let dir = home.join("in");
    let beside = home.join("beside");
    for d in [dir.join("a"), dir.join("c"), beside.clone()] { fs::create_dir_all(d).unwrap() }
    let [it, near, other] = [("a", "0001.png"), ("a", "0002.png"), ("c", "0001.png")].map(|(d, name)| dir.join(d).join(name));
    for (i, p) in [&it, &near, &other].into_iter().enumerate() { strip(p, rows(i) as u32) }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    b.show_inside(true);
    frames(&s, &mut b, "all three are listed", |b| b.files.entries.len() == 3);
    settle_files(&mut b);
    let at = (0..3).find(|&i| b.files.at(i).unwrap().path == it).unwrap();
    b.act(Act::Pick(at));
    b.act(Act::Review(true));
    b.thumbs.keep_at_most(1 << 40);
    frames(&s, &mut b, "all kept", |b| b.thumbs.kept_photos() == 3 && b.thumbs.loading() == 0);
    s.rest(&mut b);
    b.patience.files = Duration::ZERO;
    let _list = b.open.listing_by_hand(Source::Deep(dir), b.look.hidden_files, vec![]);
    b.act(Act::MoveFiles(beside.clone(), false));
    frames(&s, &mut b, "moved", |b| !b.moving.is_busy());
    assert!(beside.join("0001.png").exists(), "{}", b.message);
    assert_eq!(b.files.entries.len(), 3, "the old list is still in sight");
    assert!(!b.thumbs.is_kept(&it) && !b.thumbs.state_of(&it, b.look.thumb).0, "nothing stays under its name");
    assert!(b.thumbs.is_kept(&near) && b.thumbs.is_kept(&other), "the others stay");
}

#[test]
fn what_was_shown_while_folders_were_read_stays() {
    let (home, s, mut b) = folder(3);
    let dir = home.join("in");
    let all = b.files.entries.clone();
    let first = all[0].path.clone();
    let made = |b: &Bridge| large(b).iter().filter(|p| **p == first).count();
    let is_made = |b: &mut Bridge| b.thumbs.is_kept(&first) && b.thumbs.loading() == 0;
    b.patience.files = Duration::ZERO;
    let list = b.open.listing_by_hand(Source::Deep(dir.clone()), b.look.hidden_files, all[..2].to_vec());
    b.show_inside(true);
    frames(&s, &mut b, "two are found", |b| b.files.entries.len() == 2);
    review_with_room(&mut b);
    frames(&s, &mut b, "the first is made", is_made);
    let before = made(&b);
    list.send(Ok((all.clone(), None, vec![]))).unwrap();
    frames(&s, &mut b, "all three are listed", |b| b.files.entries.len() == 3);
    loaded(&s, &mut b);
    assert_eq!(made(&b), before, "kept from before the whole list was there");

    // Listed again, and slowly: what is shown meanwhile stays too.
    let before = made(&b);
    let list = b.open.listing_by_hand(Source::Deep(dir), b.look.hidden_files, vec![]);
    b.act(Act::Refresh);
    frames(&s, &mut b, "the photo in sight is made", is_made);
    list.send(Ok((all, None, vec![]))).unwrap();
    frames(&s, &mut b, "the list is taken in", |b| b.opening_text().is_none());
    loaded(&s, &mut b);
    assert_eq!(made(&b), before + 1, "once since the refresh");
}

/// The window notes what the write itself put there, not what was looked up around it.
#[test]
fn a_mark_is_noted_as_the_write_made_the_file() {
    let (_home, _s, mut b) = folder(2);
    let photo = b.files.entries[0].clone();
    let was = photo.stamp();
    assert_eq!(b.thumbs.noted(&photo.path), Some(Some(was)), "noted when it was listed");
    let mut report = |written| {
        let stamps = Some(Stamps { looked_up: (was, (1, None)), written });
        b.tagger.reports.tags.send(Done { path: photo.path.clone(), ticket: 0, result: Ok(Tags::default()), did: Did::Tagged, stamps }).unwrap();
        b.collect_tags();
        b.thumbs.noted(&photo.path)
    };
    assert_eq!(report(None), Some(Some(was)), "nothing to go by");
    assert_eq!(report(Some((was, (2, None)))), Some(Some((2, None))));
}

fn renames(b: &Bridge, names: &[(&str, &str)]) -> Vec<Step> {
    let dir = b.files.entries[0].path.parent().unwrap().to_path_buf();
    names.iter().map(|&(from, to)| Step { from: dir.join(from), to: dir.join(to) }).collect()
}

#[test]
fn a_rename_decodes_nothing_again() {
    let (_home, s, mut b) = ready(24, 5);
    // A swap of neighbours, a row further away, and the photo in sight to a free name at the same place.
    let steps = renames(&b, &[("p004.png", "p006.png"), ("p006.png", "p004.png"), ("p005.png", "p005b.png"),
        ("p020.png", "p021.png"), ("p021.png", "p022.png"), ("p022.png", "p022b.png")]);
    let name_of = |i: usize| steps.iter().find(|x| x.from.ends_with(format!("p{i:03}.png"))).map_or(format!("p{i:03}.png"), |x| x.to.file_name().unwrap().to_str().unwrap().into());
    let (shown, before) = (texture(&mut b), b.thumbs.decoded());
    for undone in [false, true] {
        if undone { b.act(Act::UndoRename) } else { b.run_rename(steps.clone(), false) }
        s.frame(&mut b, vec![]);
        assert_eq!(b.files.current().unwrap().name, if undone { "p005.png" } else { "p005b.png" }, "{}", b.message);
        assert_eq!(texture(&mut b), shown, "the very same picture, in the first frame");
        loaded(&s, &mut b);
        assert_eq!(b.thumbs.decoded(), before, "nothing is decoded again");
        assert_eq!(b.thumbs.kept_photos(), 24);
        for i in 0..24 {
            let name = if undone { format!("p{i:03}.png") } else { name_of(i) };
            assert_eq!(high(&mut b, &name), rows(i), "{name}");
        }
    }
}

#[test]
fn a_photo_changed_just_before_a_rename_is_made_again() {
    let (_home, s, mut b) = ready(24, 5);
    let changed = named(&b, "p008.png");
    let len = fs::metadata(&changed).unwrap().len();
    strip(&changed, 14);
    assert_ne!(fs::metadata(&changed).unwrap().len(), len, "its size tells, whatever the clock says");
    b.run_rename(renames(&b, &[("p008.png", "p009.png"), ("p009.png", "p008.png")]), false);
    loaded(&s, &mut b);
    assert_eq!([high(&mut b, "p009.png"), high(&mut b, "p008.png")], [14, rows(9)], "{}", b.message);
}

#[test]
fn a_rename_that_fails_starts_anew() {
    let (_home, s, mut b) = ready(24, 5);
    b.run_rename(renames(&b, &[("p005.png", "p006.png")]), false);
    assert_eq!(b.thumbs.kept_photos(), 0, "which names have changed isn't known: {}", b.message);
    frames(&s, &mut b, "all made again", |b| b.thumbs.kept_photos() == 24 && b.thumbs.loading() == 0);
    s.rest(&mut b);
    each_has_its_own(&mut b);
}

#[test]
fn moving_photos_away_keeps_the_others_ready() {
    let (home, s, mut b) = ready(24, 5);
    let beside = home.join("beside");
    fs::create_dir(&beside).unwrap();
    let count = |b: &Bridge, name: &str| large(b).iter().filter(|p| p.ends_with(name)).count();
    let before: Vec<usize> = (0..24).map(|i| count(&b, &format!("p{i:03}.png"))).collect();
    let moved = |s: &Screen, b: &mut Bridge, left: usize| {
        frames(s, b, "moved", |b| !b.moving.is_busy() && b.files.entries.len() == left);
        frames(s, b, "all kept", |b| b.thumbs.kept_photos() == left && b.thumbs.loading() == 0);
        s.rest(b);
        each_has_its_own(b);
    };
    let next = named(&b, "p006.png");
    b.act(Act::MoveFiles(beside.clone(), false));
    frames(&s, &mut b, "it is away", |b| !b.moving.is_busy() && b.files.entries.len() == 23);
    assert!(b.files.current().is_some_and(|e| e.path == next), "the next one comes up, as after a Delete: {}", b.message);
    assert!(b.thumbs.state_of(&next, b.look.thumb).0, "ready at once");
    moved(&s, &mut b, 23);
    assert!(beside.join("p005.png").exists(), "{}", b.message);
    b.act(Act::UndoRename);
    moved(&s, &mut b, 24);
    let after: Vec<usize> = (0..24).map(|i| count(&b, &format!("p{i:03}.png"))).collect();
    let once_more: Vec<usize> = before.iter().enumerate().map(|(i, n)| n + usize::from(i == 5)).collect();
    assert_eq!(after, once_more, "only the one that came back is decoded again");
}
