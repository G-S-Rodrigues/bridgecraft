//! The Filmstrip view: one photo large, and all of them in a row below.
use super::*;
use egui::{Key, KeyboardShortcut, Modifiers};

const fn plain(k: Key) -> KeyboardShortcut { KeyboardShortcut::new(Modifiers::NONE, k) }

fn desk(photos: usize) -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    fs::create_dir(d.join("a folder")).unwrap();
    for n in 0..photos { picture(&d.join(format!("p{n:03}.png"))) }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    b.act(Act::View(View::Filmstrip));
    (d, home, s, b)
}
/// The names in the row, with where they are. Those of the panels beside it don't count.
fn row(s: &Screen, b: &mut Bridge) -> Vec<(String, f32)> {
    s.rest(b).into_iter().filter(|t| t.text.starts_with('p') && t.text.ends_with(".png") && t.at.min.y > 500.0 && t.at.min.x > 205.0 && t.at.min.x < 975.0).map(|t| (t.text, t.at.min.x)).collect()
}

#[test]
fn it_starts_with_a_photo_and_shows_the_rest_in_a_row() {
    let (_d, _home, s, mut b) = desk(40);
    // Not with the folder, which comes first.
    assert_eq!(picked(&b), ["p000.png"]);
    let all = row(&s, &mut b);
    assert!(all.len() > 3 && all.len() < 12, "only those in sight: {}", all.len());
    assert!(all.is_sorted_by(|a, b| a.1 < b.1), "side by side");
    // The panel beside it would show the same photo again.
    assert!(!s.rest(&mut b).iter().any(|t| t.text == "Preview"));
    b.act(Act::View(View::Thumbnails));
    assert!(s.rest(&mut b).iter().any(|t| t.text == "Preview"));
}

#[test]
fn what_was_selected_stays_so() {
    let (_d, _home, _s, mut b) = desk(3);
    b.act(Act::View(View::Thumbnails));
    b.act(Act::Pick(2));
    b.act(Act::View(View::Filmstrip));
    assert_eq!(picked(&b), ["p001.png"]);
}

#[test]
fn the_keys_go_on_and_set_stars_and_the_row_follows() {
    let (_d, _home, s, mut b) = desk(40);
    s.rest(&mut b);
    s.press(&mut b, plain(Key::ArrowRight));
    s.press(&mut b, plain(Key::ArrowDown));
    assert_eq!(picked(&b), ["p002.png"]);
    s.press(&mut b, plain(Key::Num4));
    let p = b.files.current().unwrap().path.clone();
    until(&mut b, "four stars", |b| { b.collect_tags(); b.files.tags_of(&p).rating == 4 });
    for _ in 0..25 { s.press(&mut b, plain(Key::ArrowRight)) }
    let all = row(&s, &mut b);
    let at = all.iter().find(|t| t.0 == "p027.png").expect("the photo is in sight").1;
    assert!((400.0..700.0).contains(&at), "in the middle: {at}");
    // The numbers alone do nothing in the grid.
    b.act(Act::View(View::Thumbnails));
    s.press(&mut b, plain(Key::Num2));
    let p = b.files.current().unwrap().path.clone();
    throughout(&mut b, "no stars", |b| b.files.tags_of(&p).rating == 0);
}

#[test]
fn a_click_selects_in_the_row_and_the_large_photo_zooms() {
    let (_d, _home, s, mut b) = desk(5);
    let third = row(&s, &mut b)[2].clone();
    s.click_text(&mut b, &third.0);
    assert_eq!(picked(&b), [third.0.as_str()]);
    until(&mut b, "its size", |b| b.files.current().is_some_and(|e| b.files.facts.contains_key(&e.path)));
    s.rest(&mut b);
    assert!(b.can_zoom() && b.closeup.says.is_empty());
    s.click(&mut b, pos2(590.0, 300.0));
    until(&mut b, "a closer look", |b| { s.rest(b); b.closeup.says.contains('%') });
    // Another photo, and another view, start as a whole again.
    s.press(&mut b, plain(Key::ArrowRight));
    s.rest(&mut b);
    assert!(b.closeup.says.is_empty());
    s.press(&mut b, plain(Key::Z));
    until(&mut b, "a closer look by key", |b| { s.rest(b); b.closeup.says.contains('%') });
    b.act(Act::View(View::Thumbnails));
    s.rest(&mut b);
    assert!(b.closeup.says.is_empty() && !b.can_zoom());
}

#[test]
fn an_ordinary_wheel_scrolls_the_row() {
    let (_d, _home, s, mut b) = desk(40);
    let before = row(&s, &mut b)[0].0.clone();
    let turn = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -600.0), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel };
    s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(590.0, 700.0))]);
    s.frame(&mut b, vec![turn]);
    for _ in 0..30 { s.rest(&mut b); }
    assert!(row(&s, &mut b)[0].0 > before);
    assert_eq!(picked(&b), ["p000.png"]);
}

#[test]
fn it_fits_a_small_window_and_a_large_slider() {
    let (_d, _home, _s, mut b) = desk(5);
    for (size, cell) in [(vec2(900.0, 560.0), 480.0), (vec2(900.0, 560.0), 100.0), (vec2(2560.0, 1400.0), 480.0)] {
        let s = Screen::new(size);
        b.look.cell = cell;
        let gold = s.blocks(&mut b).into_iter().find(|r| r.edge == color::GOLD).expect("the selected one has its outline").at;
        assert!(gold.max.y < size.y && gold.min.y > size.y * 0.3, "{size:?} {cell}: {gold:?}");
    }
}

/// Presses at the first point, goes along the others, holds still and lets go if asked.
fn drag(s: &Screen, b: &mut Bridge, way: &[(f32, f32)], let_go: bool) {
    let button = |p: (f32, f32), pressed| egui::Event::PointerButton { pos: p.into(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    s.frame(b, vec![egui::Event::PointerMoved(way[0].into())]);
    s.frame(b, vec![button(way[0], true)]);
    for p in &way[1..] { s.frame(b, vec![egui::Event::PointerMoved((*p).into())]); }
    // Long enough that it isn't a throw.
    for _ in 0..12 { s.frame(b, vec![]); }
    if let_go { s.frame(b, vec![button(way[way.len() - 1], false)]); for _ in 0..60 { s.frame(b, vec![]); } }
}

#[test]
fn a_swipe_goes_to_the_next_photo_and_a_small_one_comes_back() {
    let (_d, _home, s, mut b) = desk(5);
    s.rest(&mut b);
    drag(&s, &mut b, &[(700.0, 300.0), (600.0, 300.0), (400.0, 300.0)], true);
    assert_eq!(picked(&b), ["p001.png"]);
    drag(&s, &mut b, &[(600.0, 300.0), (560.0, 300.0)], true);
    assert_eq!(picked(&b), ["p001.png"], "too little");
    drag(&s, &mut b, &[(400.0, 300.0), (500.0, 300.0), (700.0, 300.0)], true);
    assert_eq!(picked(&b), ["p000.png"]);
    // In full-size review as well, where the last photo has nothing after it.
    b.act(Act::Pick(5));
    b.act(Act::Review(true));
    s.rest(&mut b);
    drag(&s, &mut b, &[(900.0, 300.0), (600.0, 300.0), (300.0, 300.0)], true);
    assert_eq!(picked(&b), ["p004.png"]);
    drag(&s, &mut b, &[(300.0, 300.0), (600.0, 300.0), (900.0, 300.0)], true);
    assert_eq!(picked(&b), ["p003.png"]);
    assert!(b.closeup.says.is_empty(), "and none of it was a click that zooms");
}

#[test]
fn the_row_slides_with_the_mouse_and_selects_nothing() {
    let (_d, _home, s, mut b) = desk(40);
    let before = row(&s, &mut b);
    drag(&s, &mut b, &[(800.0, 700.0), (600.0, 702.0), (300.0, 705.0)], true);
    let after = row(&s, &mut b);
    assert!(after[0].0 > before[0].0, "{} {}", before[0].0, after[0].0);
    assert!(picked(&b) == ["p000.png"] && b.look.drag.is_none());
}

#[test]
fn a_photo_dragged_up_out_of_the_row_is_picked_up() {
    let (_d, _home, s, mut b) = desk(40);
    let (name, x) = row(&s, &mut b)[3].clone();
    drag(&s, &mut b, &[(x + 40.0, 700.0), (x + 42.0, 680.0), (x + 44.0, 640.0), (400.0, 300.0)], false);
    assert!(b.look.drag.is_some());
    assert_eq!(picked(&b), [name.as_str()]);
    // Dropped where there is no folder, nothing happens.
    s.frame(&mut b, vec![egui::Event::PointerButton { pos: pos2(400.0, 300.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    s.rest(&mut b);
    assert!(b.look.drag.is_none() && names(&b).len() == 41);
}

/// The row stops at its end, so the mouse is over another file by then.
#[test]
fn it_is_the_photo_that_was_pressed_even_at_the_end_of_the_row() {
    let (_d, _home, s, mut b) = desk(40);
    let (name, x) = row(&s, &mut b)[1].clone();
    drag(&s, &mut b, &[(x + 40.0, 700.0), (x + 200.0, 700.0), (x + 420.0, 700.0), (x + 420.0, 400.0)], false);
    assert_eq!((picked(&b), b.look.drag.is_some()), (vec![name.as_str()], true));
}

/// Twenty photos, with what else is named among them.
fn folder(extra: &[&str]) -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    // A few rows high: the large picture made of each is then small, and quick to make without optimisation.
    let strip = image::RgbImage::from_fn(360, 4, |x, y| image::Rgb([x as u8, y as u8, 90]));
    for n in 0..20 { strip.save(d.join(format!("p{n:03}.png"))).unwrap() }
    for n in extra { fs::write(d.join(n), "words").unwrap() }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    (d, home, s, b)
}

fn all_loaded(s: &Screen, b: &mut Bridge) {
    until(b, "all loaded", |b| { s.frame(b, vec![]); matches!(b.thumbs.asked_for(), (1.., 0)) });
}

/// The files whose large picture is ready.
fn ready(b: &Bridge) -> Vec<&str> {
    names(b).into_iter().enumerate().filter(|&(i, _)| b.thumbs.state_of(&b.files.at(i).unwrap().path, b.look.thumb).0).map(|(_, n)| n).collect()
}

fn pick(b: &mut Bridge, name: &str) {
    let at = names(b).iter().position(|n| *n == name).expect("the file is there");
    b.act(Act::Pick(at));
}

const TEXT: &str = "p010.txt";
/// What is ready with the cursor on p006: three before, itself and eight after, the text file being one of them.
const AT_6: [&str; 11] = ["p003.png", "p004.png", "p005.png", "p006.png", "p007.png", "p008.png", "p009.png", "p010.png", "p011.png", "p012.png", "p013.png"];
const AT_7: [&str; 11] = ["p004.png", "p005.png", "p006.png", "p007.png", "p008.png", "p009.png", "p010.png", "p011.png", "p012.png", "p013.png", "p014.png"];

#[test]
fn eight_after_and_three_before_are_ready() {
    for filmstrip in [false, true] {
        let (_d, _home, s, mut b) = folder(&[TEXT]);
        if filmstrip { b.act(Act::View(View::Filmstrip)) }
        pick(&mut b, "p006.png");
        if !filmstrip {
            s.press(&mut b, keys_of(Command::Review));
            assert!(b.review);
        }
        all_loaded(&s, &mut b);
        assert_eq!(ready(&b), AT_6, "filmstrip: {filmstrip}");

        s.press(&mut b, plain(Key::ArrowRight));
        all_loaded(&s, &mut b);
        let now = ready(&b);
        assert!(AT_7.iter().all(|n| now.contains(n)), "after a step, filmstrip: {filmstrip}: {now:?}");

        // At both ends there is only one side.
        for (at, want) in [("p000.png", ["p000.png", "p001.png", "p008.png"]), ("p019.png", ["p016.png", "p018.png", "p019.png"])] {
            pick(&mut b, at);
            all_loaded(&s, &mut b);
            let now = ready(&b);
            assert!(want.iter().all(|n| now.contains(n)), "at {at}, filmstrip: {filmstrip}: {now:?}");
        }
    }
}

#[test]
fn coming_back_to_a_photo_finds_twelve_ready() {
    let (_d, _home, s, mut b) = folder(&[]);
    pick(&mut b, "p006.png");
    s.press(&mut b, keys_of(Command::Review));
    assert!(b.review);
    all_loaded(&s, &mut b);
    s.press(&mut b, plain(Key::ArrowRight));
    all_loaded(&s, &mut b);
    // Let go first, or the second press counts as the first one still held.
    s.frame(&mut b, vec![egui::Event::Key { key: Key::Space, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
    s.press(&mut b, keys_of(Command::Review));
    assert!(!b.review);
    for _ in 0..10 { s.frame(&mut b, vec![]); }
    let now = ready(&b);
    let want: Vec<String> = (4..=15).map(|n| format!("p{n:03}.png")).collect();
    assert!(want.iter().all(|n| now.contains(&n.as_str())), "{now:?}");
}

/// The handle of the row's scroll bar, which floats over its lower edge.
fn handle(s: &Screen, b: &mut Bridge) -> Rect {
    let bar: Vec<Rect> = s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape { egui::Shape::Rect(r) => Some(r.rect), _ => None })
        .filter(|r| r.min.x >= 205.0 && r.max.x <= 975.0 && r.min.y > 790.0 && r.max.y < 820.0 && r.height() < 16.0).collect();
    bar.into_iter().min_by(|a, b| a.width().total_cmp(&b.width())).expect("a scroll bar")
}

#[test]
fn a_thrown_row_caught_by_its_bar_stays_there() {
    let (_d, _home, s, mut b) = desk(60);
    b.act(Act::Pick(20));
    for _ in 0..180 { s.frame(&mut b, vec![]); }
    let mouse = |at: egui::Pos2, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let cells = 760.0;
    s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(800.0, cells))]);
    s.frame(&mut b, vec![mouse(pos2(800.0, cells), true)]);
    for x in [760.0, 720.0, 680.0] { s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(x, cells))]); }
    s.frame(&mut b, vec![mouse(pos2(680.0, cells), false)]);
    let moving = handle(&s, &mut b);
    assert_ne!(handle(&s, &mut b).min.x, moving.min.x, "it slides on");
    let at = handle(&s, &mut b).center();
    s.frame(&mut b, vec![egui::Event::PointerMoved(at), mouse(at, true)]);
    for _ in 0..3 { s.frame(&mut b, vec![]); }
    s.frame(&mut b, vec![mouse(at, false)]);
    let left = handle(&s, &mut b).min.x;
    for _ in 0..180 { s.frame(&mut b, vec![]); }
    assert_eq!(handle(&s, &mut b).min.x, left, "it stays where the bar left it");
}
