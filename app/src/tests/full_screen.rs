//! The large view fills the whole screen. Here without one: what the window is told is looked at.
use super::*;
use super::photo_bar::{key_event, loaded, small_after_large, tap, twice, unseen_of};
use crate::thumbs::PREVIEW;
use bridgecraft_core::tray::Said;
use bridgecraft_room::line::Relay;
use egui::{Key, ViewportCommand as Order};

/// A window on a folder with these photos, before its first frame.
fn desk(files: &[&str]) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir_all(dir.join("sub")).unwrap();
    for n in files { picture(&dir.join(n)) }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    (home, s, b)
}

/// What the window says of itself in a pass.
#[derive(Clone, Copy)]
struct Window { close: bool, full: bool, minimised: bool, painted: bool }
const SHOWN: Window = Window { close: false, full: false, minimised: false, painted: true };
const FULL: Window = Window { full: true, ..SHOWN };

/// One pass of the program, and what it tells the window. Also while the window is hidden. A
/// minimised one is painted only when a picture of it is asked for.
fn pass(s: &Screen, b: &mut Bridge, events: Vec<egui::Event>, w: Window) -> Vec<Order> {
    let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), s.size)), events, ..Default::default() };
    let told = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    told.fullscreen = Some(w.full);
    told.minimized = Some(w.minimised);
    if w.close { told.events.push(egui::ViewportEvent::Close) }
    let mut out = s.ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        b.heed_tray(&ctx);
        b.mind_closing(&ctx);
        if w.painted { b.frame(ui) }
    });
    out.textures_delta.clear();
    out.viewport_output.into_values().flat_map(|v| v.commands).collect()
}
/// What was said about the screen.
fn screens(orders: &[Order]) -> Vec<bool> { orders.iter().filter_map(|o| match o { Order::Fullscreen(full) => Some(*full), _ => None }).collect() }
/// What a number of passes without anything happening say about the screen.
fn quiet(s: &Screen, b: &mut Bridge, w: Window) -> Vec<bool> { (0..4).flat_map(|_| screens(&pass(s, b, vec![], w))).collect() }
fn press(k: Key) -> Vec<egui::Event> { vec![key_event(k, true, false), key_event(k, false, false)] }
/// A key, and what is said about the screen in the pass of the press and in those after it.
fn says(s: &Screen, b: &mut Bridge, k: Key, w: Window) -> (Vec<bool>, Vec<bool>) {
    let now = screens(&pass(s, b, press(k), w));
    (now, quiet(s, b, w))
}
fn nothing() -> (Vec<bool>, Vec<bool>) { (vec![], vec![]) }
fn once(full: bool) -> (Vec<bool>, Vec<bool>) { (vec![full], vec![]) }

/// A window that has had its first frame, with a photo large and the screen filled.
fn large(files: &[&str]) -> (Scratch, Screen, Bridge) {
    let (home, s, mut b) = desk(files);
    pass(&s, &mut b, vec![], SHOWN);
    pick(&mut b, files[0]);
    assert_eq!(says(&s, &mut b, Key::Space, SHOWN), once(true));
    (home, s, b)
}
fn pick(b: &mut Bridge, name: &str) {
    let i = names(b).iter().position(|n| *n == name).expect("the file is there");
    b.act(Act::Pick(i))
}

#[test]
fn the_large_view_fills_the_screen() {
    let (home, s, mut b) = desk(&["a.png", "b.png", "c.png"]);
    // On a Mac the program leaves this order out: there it would end a full screen the system set up.
    #[cfg(not(target_os = "macos"))]
    assert_eq!(screens(&pass(&s, &mut b, vec![], SHOWN)), [false], "the first frame gives the window back");
    #[cfg(target_os = "macos")]
    assert_eq!(screens(&pass(&s, &mut b, vec![], SHOWN)), Vec::<bool>::new(), "on a Mac the first frame gives no order");
    assert_eq!(quiet(&s, &mut b, SHOWN), Vec::<bool>::new());
    pick(&mut b, "a.png");
    assert_eq!(says(&s, &mut b, Key::Space, SHOWN), once(true), "in the frame of the key press");
    for k in [Key::ArrowRight, Key::ArrowLeft, Key::F, Key::F] { assert_eq!(says(&s, &mut b, k, FULL), nothing(), "{k:?}") }
    for k in [Key::B, Key::B] { assert_eq!(says(&s, &mut b, k, FULL), nothing(), "{k:?}") }
    b.forms.dialog = Dialog::Keys;
    assert_eq!(quiet(&s, &mut b, FULL), Vec::<bool>::new());
    assert_eq!(says(&s, &mut b, Key::Escape, FULL), nothing(), "Esc closes only the dialog");
    assert!(b.review && b.forms.dialog == Dialog::None);

    assert_eq!(says(&s, &mut b, Key::Space, FULL), once(false), "left by Space");
    assert_eq!(says(&s, &mut b, Key::Space, SHOWN), once(true));
    assert_eq!(says(&s, &mut b, Key::Escape, FULL), once(false), "left by Esc");
    assert_eq!(says(&s, &mut b, Key::Space, SHOWN), once(true));
    b.act(Act::Go(Place::Folder(home.join("in").join("sub"))));
    assert_eq!(screens(&pass(&s, &mut b, vec![], FULL)), [false], "another folder");
    assert_eq!(quiet(&s, &mut b, SHOWN), Vec::<bool>::new());

    // The last photo in view goes.
    let (_home, s, mut b) = large(&["a.png"]);
    b.to_bin = |files| { for f in files { fs::remove_file(f).map_err(|e| e.to_string())? } Ok(()) };
    b.act(Act::Bin);
    assert_eq!(screens(&pass(&s, &mut b, vec![], FULL)), [false], "nothing left to look at");
    assert!(!b.review);

    // A room opens.
    let (_home, s, mut b) = large(&["a.png", "b.png"]);
    let relay = bridgecraft_room::relay::start();
    (b.together.relay, b.together.name) = (Relay::Here(relay.port), "Ann".into());
    b.act(Act::StartRoom);
    assert!(b.in_room());
    assert_eq!(screens(&pass(&s, &mut b, vec![], FULL)), [false], "a room");
}

#[test]
fn holding_space_opens_it_once() {
    let (_home, s, mut b) = desk(&["a.png", "b.png"]);
    pass(&s, &mut b, vec![], SHOWN);
    pick(&mut b, "a.png");
    let mut said = screens(&pass(&s, &mut b, vec![key_event(Key::Space, true, false)], SHOWN));
    for _ in 0..3 { said.extend(screens(&pass(&s, &mut b, vec![key_event(Key::Space, true, true)], FULL))); }
    assert!(b.review, "open after a held Space");
    assert_eq!(said, [true]);
    said = screens(&pass(&s, &mut b, vec![key_event(Key::Space, false, false)], FULL));
    said.extend(screens(&pass(&s, &mut b, vec![key_event(Key::Space, true, false)], FULL)));
    assert!(!b.review);
    assert_eq!(said, [false]);
}

#[test]
fn a_window_that_was_full_stays_full() {
    let (_home, s, mut b) = desk(&["a.png", "b.png"]);
    pass(&s, &mut b, vec![], SHOWN);
    pick(&mut b, "a.png");
    assert_eq!(says(&s, &mut b, Key::Space, FULL), nothing());
    assert!(b.review);
    assert_eq!(says(&s, &mut b, Key::Space, FULL), nothing());
    assert!(!b.review);
}

#[test]
fn closing_leaves_the_full_screen_first() {
    let closing = Window { close: true, ..FULL };
    let (_home, s, mut b) = large(&["a.png", "b.png"]);
    assert_eq!(screens(&pass(&s, &mut b, vec![], closing)), [false]);

    // Minimised, nothing is painted.
    let (_home, s, mut b) = large(&["a.png", "b.png"]);
    assert_eq!(screens(&pass(&s, &mut b, vec![], Window { minimised: true, painted: false, ..closing })), [false]);

    // Held back, the large view stays as it is.
    let (home, s, mut b) = large(&["a.png", "b.png"]);
    b.patience.files = Duration::ZERO;
    b.copy_until_stopped(home.join("elsewhere"));
    let o = pass(&s, &mut b, vec![], closing);
    assert!(o.contains(&Order::CancelClose) && screens(&o).is_empty(), "{o:?}");
    assert!(b.review && b.message.starts_with("Files are still being moved"), "{}", b.message);
    assert_eq!(quiet(&s, &mut b, FULL), Vec::<bool>::new());
    let o = pass(&s, &mut b, vec![], closing);
    assert!(!o.contains(&Order::CancelClose) && screens(&o) == [false], "{o:?}");
    b.leave_moving();
}

/// An assistant's picture of a minimised window has it painted. An order about the screen would
/// open it over the person's work, or have it go back down later.
#[test]
fn a_minimised_window_is_told_nothing_about_the_screen() {
    let (home, s, mut b) = large(&["a.png", "b.png"]);
    let minimised = Window { minimised: true, ..FULL };
    b.act(Act::Go(Place::Folder(home.join("in").join("sub"))));
    assert_eq!(quiet(&s, &mut b, minimised), Vec::<bool>::new(), "the view ends while minimised");
    assert_eq!(screens(&pass(&s, &mut b, vec![], FULL)), [false], "opened again");

    let (_home, s, mut b) = desk(&["a.png", "b.png"]);
    pass(&s, &mut b, vec![], SHOWN);
    pick(&mut b, "a.png");
    b.act(Act::Review(true));
    assert_eq!(quiet(&s, &mut b, Window { minimised: true, ..SHOWN }), Vec::<bool>::new(), "the view begins while minimised");
    assert_eq!(screens(&pass(&s, &mut b, vec![], SHOWN)), [true], "opened again");
}

#[test]
fn the_tray_leaves_the_screen_alone() {
    let closing = Window { close: true, ..FULL };
    let open_at_icon = |b: &mut Bridge| *b.tray.said.lock().unwrap() = Some(Said::Open);
    let (home, s, mut b) = large(&["a.png"]);
    b.act(Act::StayInTray(true));
    let o = pass(&s, &mut b, vec![], closing);
    assert!(o.contains(&Order::Visible(false)) && screens(&o).is_empty() && b.tray.hidden, "{o:?}");
    assert_eq!(quiet(&s, &mut b, FULL), Vec::<bool>::new(), "hidden");
    open_at_icon(&mut b);
    let o = pass(&s, &mut b, vec![], FULL);
    assert!(o.contains(&Order::Visible(true)) && screens(&o).is_empty() && b.review, "{o:?}");
    assert_eq!(says(&s, &mut b, Key::Escape, FULL), once(false));

    // The view ends while the window rests.
    assert_eq!(says(&s, &mut b, Key::Space, SHOWN), once(true));
    pass(&s, &mut b, vec![], closing);
    assert!(b.tray.hidden);
    // The watcher sees it go.
    fs::remove_file(home.join("in").join("a.png")).unwrap();
    let start = Instant::now();
    while b.review {
        assert_eq!(screens(&pass(&s, &mut b, vec![], FULL)), Vec::<bool>::new());
        assert!(start.elapsed() < WAIT, "never happened: the view ends");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(quiet(&s, &mut b, FULL), Vec::<bool>::new(), "ended, and still hidden");
    open_at_icon(&mut b);
    let o = pass(&s, &mut b, vec![], FULL);
    let (shown, back) = (o.iter().position(|o| *o == Order::Visible(true)), o.iter().position(|o| *o == Order::Fullscreen(false)));
    assert!(shown.is_some() && back > shown && screens(&o) == [false], "{o:?}");

    // Quit at the icon, while the window rests in the large view.
    let (_home, s, mut b) = large(&["a.png"]);
    b.act(Act::StayInTray(true));
    pass(&s, &mut b, vec![], closing);
    assert!(b.tray.hidden && b.review);
    *b.tray.said.lock().unwrap() = Some(Said::Quit);
    let o = pass(&s, &mut b, vec![], FULL);
    assert!(o.contains(&Order::Close) && screens(&o).is_empty(), "{o:?}");
    let o = pass(&s, &mut b, vec![], closing);
    assert!(!o.contains(&Order::CancelClose) && screens(&o).is_empty(), "{o:?}");
}

/// The texture of the large picture, which is the largest one on screen.
fn large_texture(s: &Screen, b: &mut Bridge) -> Option<egui::TextureId> {
    s.shapes(b, vec![]).into_iter().map(|c| (c.shape.visual_bounding_rect().area(), c.shape.texture_id()))
        .filter(|c| c.1 != egui::TextureId::default()).max_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1)
}

/// The places for small photos in sight in one frame, and how many of them have their picture.
fn small_photos(s: &Screen, b: &mut Bridge) -> (usize, usize) {
    let shapes = s.shapes(b, vec![]);
    let places: Vec<Rect> = shapes.iter().filter_map(|c| match &c.shape { egui::Shape::Rect(r) if r.fill == color::SURFACE && r.rect.size() == vec2(108.0, 72.0) => Some(r.rect), _ => None }).collect();
    let pictures: Vec<egui::Pos2> = shapes.iter().filter(|c| c.shape.texture_id() != egui::TextureId::default()).map(|c| c.shape.visual_bounding_rect().center()).collect();
    (places.len(), places.iter().filter(|r| pictures.iter().any(|p| r.contains(*p))).count())
}

/// The pictures are the same whatever the window's size, so filling the screen makes none again.
#[test]
fn a_larger_window_makes_no_picture_again() {
    let (small, big) = (vec2(1360.0, 860.0), vec2(1920.0, 1080.0));
    let (_home, mut s, mut b) = unseen_of(40, small);
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let path = |b: &Bridge, at: usize| b.files.at(at).unwrap().path.clone();
    assert!(b.thumbs.state_of(&path(&b, 20), b.look.thumb).0, "the large one");
    let texture = large_texture(&s, &mut b).expect("the photo");

    s.size = big;
    for n in 0..4 { assert_eq!(large_texture(&s, &mut b), Some(texture), "frame {n}: the same sharp picture") }
    for _ in 0..8 {
        tap(&s, &mut b, Key::ArrowRight);
        s.frame(&mut b, vec![]);
    }
    loaded(&s, &mut b);
    assert_eq!(b.files.cursor, 28);
    // As on Windows, the window has its size again before the next frame.
    b.act(Act::Review(false));
    s.size = small;
    loaded(&s, &mut b);
    assert!(s.rest(&mut b).iter().any(|t| t.text == "p028.png"), "the current photo is in sight in the grid");
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let decoded = b.thumbs.decoded();
    assert_eq!((twice(&decoded), small_after_large(&decoded)), (vec![], vec![]));

    // Both sizes have been seen: going from one to the other asks for nothing, and no small photo is missing.
    for size in [big, small] {
        s.size = size;
        loaded(&s, &mut b);
    }
    let requests = b.thumbs.requests();
    for size in [big, small] {
        s.size = size;
        let (places, pictures) = small_photos(&s, &mut b);
        assert!(places > 10 && pictures == places, "{size:?}: {pictures} of {places} in the first frame");
        loaded(&s, &mut b);
    }
    assert_eq!(b.thumbs.requests(), requests);

    // As it is in life: the screen is filled while everything is still on its way.
    let (_home, mut s, mut b) = unseen_of(40, small);
    b.act(Act::Pick(20));
    tap(&s, &mut b, Key::Space);
    assert!(b.review);
    s.size = big;
    loaded(&s, &mut b);
    let decoded = b.thumbs.decoded();
    assert_eq!((twice(&decoded), small_after_large(&decoded)), (vec![], vec![]));
    assert_eq!(decoded.iter().filter(|d| d.0 == path(&b, 20) && d.1 == PREVIEW).count(), 1, "the large one");
}
