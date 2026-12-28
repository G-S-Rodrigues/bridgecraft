//! Photos further away, kept ready while there is memory for them.
use super::*;
use crate::thumbs::PREVIEW;
use bridgecraft_core::entry::SortBy;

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
fn review_with_room(s: &Screen, b: &mut Bridge) {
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
    review_with_room(&s, &mut b);
    loaded(&s, &mut b);
    let first = b.thumbs.kept_photos();
    assert!(first <= 12, "only the neighbours and what the bar shows: {first}");
    b.files.progress.read += 1;
    frames(&s, &mut b, "the rest, though nothing else changes", |b| b.thumbs.kept_photos() == 60);
}

#[test]
fn going_back_decodes_nothing() {
    let (_home, s, mut b) = folder(60);
    review_with_room(&s, &mut b);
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
    review_with_room(&s, &mut b);
    s.rest(&mut b);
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
    review_with_room(&s, &mut b);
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
