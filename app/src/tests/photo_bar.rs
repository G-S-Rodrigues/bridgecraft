//! The row of small photos below the large one, the number of the photo, and the line under it.
use super::*;
use crate::lang;
use egui::{Key, Modifiers};

/// A photo that is cheap to decode and to enlarge.
fn strip(p: &Path) { image::RgbImage::from_fn(360, 4, |x, _| image::Rgb([x as u8, 90, 90])).save(p).unwrap() }

/// The window on a folder with these files. A name that ends in `/` is a folder.
fn desk(files: &[&str], size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let (home, s, mut b) = unseen(files, size);
    s.rest(&mut b);
    (home, s, b)
}

/// The same before the grid was ever drawn, so that it hasn't asked for any picture.
fn unseen(files: &[&str], size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for n in files {
        let p = dir.join(n);
        match Path::new(n).extension().and_then(|e| e.to_str()) {
            _ if n.ends_with('/') => fs::create_dir(p).unwrap(),
            // To measure the large photo's place, one that is higher than a strip.
            Some("png") if n.starts_with("big") => picture(&p),
            Some("png" | "jpg") => strip(&p),
            _ => fs::write(p, "words").unwrap(),
        }
    }
    let s = Screen::new(size);
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    (home, s, b)
}

fn index(b: &Bridge, name: &str) -> usize { names(b).iter().position(|n| *n == name).expect("the file is there") }
fn pick(b: &mut Bridge, name: &str) { let i = index(b, name); b.act(Act::Pick(i)) }
/// Whether this text is on screen, once things are at rest.
fn shows(s: &Screen, b: &mut Bridge, text: &str) -> bool { s.rest(b).iter().any(|t| t.text == text) }
/// Whether there is any number of a photo on screen.
fn numbered(s: &Screen, b: &mut Bridge) -> bool { s.rest(b).iter().any(|t| t.text.contains(" of ")) }

#[test]
fn the_number_is_always_there() {
    let (_home, s, mut b) = desk(&["a.png", "b.png", "c.png", "notes.txt"], vec2(1360.0, 860.0));
    pick(&mut b, "a.png");
    b.act(Act::Review(true));
    assert!(shows(&s, &mut b, "1 of 3"));
    b.act(Act::Step(1));
    assert!(shows(&s, &mut b, "2 of 3"));
    pick(&mut b, "notes.txt");
    assert!(!numbered(&s, &mut b), "a text file has no number");

    for name in ["a.png", "b.png"] {
        pick(&mut b, name);
        b.act(Act::Tag(Edit::Rating(5)));
    }
    settle_files(&mut b);
    b.files.filter.toggle(Facet::Rating, "5");
    b.files.refilter();
    pick(&mut b, "a.png");
    assert!(shows(&s, &mut b, "1 of 2"), "the hidden one isn't counted");

    b.act(Act::Review(false));
    b.act(Act::View(View::Filmstrip));
    pick(&mut b, "b.png");
    assert!(shows(&s, &mut b, "2 of 2"), "in the Filmstrip view");

    b.files.filter.toggle(Facet::Rating, "5");
    b.files.refilter();
    let like = b.files.entries.iter().find(|e| e.name == "a.png").unwrap().clone();
    let many = (0..1234).map(|i| {
        let name = format!("{i:04}.png");
        bridgecraft_core::entry::Entry { path: like.path.with_file_name(&name), name, ..like.clone() }
    }).collect();
    // The watcher would list the folder again and put the real files back.
    b.watcher.rest();
    b.files.replace(many);
    b.act(Act::Pick(1233));
    b.act(Act::Review(true));
    assert!(shows(&s, &mut b, "1\u{a0}234 of 1\u{a0}234"));
}

/// The pieces of text in the line under the large photo.
fn line_of(s: &Screen, b: &mut Bridge) -> Vec<Text> {
    let low = s.size.y - 40.0;
    s.rest(b).into_iter().filter(|t| t.at.center().y > low).collect()
}

#[test]
fn nothing_overlaps_in_the_line_below() {
    let name = format!("{}.png", "a-long-name-".repeat(5));
    for size in [vec2(820.0, 520.0), vec2(1360.0, 860.0)] {
        let (_home, s, mut b) = desk(&[name.as_str()], size);
        pick(&mut b, &name);
        b.act(Act::Tag(Edit::Rating(5)));
        b.act(Act::Tag(Edit::Label("Red".into())));
        settle_files(&mut b);
        b.act(Act::Review(true));
        for message in ["", "something went wrong with a file, and this says at some length what it was and why"] {
            for l in lang::ALL {
                lang::set(l);
                b.message = message.into();
                let line = line_of(&s, &mut b);
                let which = format!("{} at {} wide, message {}", l.code, size.x, !message.is_empty());
                let whole = |what: &str| {
                    let t = line.iter().find(|t| t.text == what).unwrap_or_else(|| panic!("{which}: no {what}"));
                    assert!(t.clip.expand(0.5).contains_rect(t.at) && t.at.min.x >= 0.0 && t.at.max.x <= size.x, "{which}: {what} is cut");
                };
                whole(&crate::tr!("{at} of {all}", at = 1, all = 1));
                whole(lang::t("Close"));
                for (i, one) in line.iter().enumerate() {
                    for other in &line[i + 1..] {
                        let both = one.at.intersect(one.clip).intersect(other.at.intersect(other.clip));
                        assert!(both.width() <= 0.5 || both.height() <= 0.5, "{which}: {} overlaps {}", one.text, other.text);
                    }
                }
                let hint = crate::review::hint();
                let first = hint.split("   ").next().unwrap();
                let shown = line.iter().find(|t| t.text.starts_with(first));
                if let Some(t) = shown {
                    assert!(hint.strip_prefix(&t.text).is_some_and(|rest| rest.is_empty() || rest.starts_with("   ")), "{which}: half a part in {}", t.text);
                }
                if l.code == "en" && size.x > 1000.0 && message.is_empty() {
                    assert_eq!(shown.map(|t| t.text.as_str()), Some(hint), "all of it fits");
                }
            }
        }
        lang::set(&lang::ALL[0]);
    }
}

/// Names of so many photos.
fn numbered_files(many: usize) -> Vec<String> { (0..many).map(|i| format!("p{i:03}.png")).collect() }
fn desk_of(many: usize, size: egui::Vec2) -> (Scratch, Screen, Bridge) { desk(&numbered_files(many).iter().map(String::as_str).collect::<Vec<_>>(), size) }
fn unseen_of(many: usize, size: egui::Vec2) -> (Scratch, Screen, Bridge) { unseen(&numbered_files(many).iter().map(String::as_str).collect::<Vec<_>>(), size) }

/// Frames until no picture is on its way, then as many as things take to come to rest.
fn loaded(s: &Screen, b: &mut Bridge) {
    let start = Instant::now();
    loop {
        s.rest(b);
        if b.thumbs.loading() == 0 { break }
        assert!(start.elapsed() < WAIT, "never happened: all loaded");
        std::thread::sleep(Duration::from_millis(5));
    }
    s.rest(b);
}

/// The one gold edge as wide as a photo's place in the bar, if there is one.
fn outline(s: &Screen, b: &mut Bridge) -> Rect {
    let all: Vec<Rect> = s.blocks(b).into_iter().filter(|r| r.edge == color::GOLD && (r.at.width() - 108.0).abs() < 0.5).map(|r| r.at).collect();
    assert_eq!(all.len(), 1, "the current photo is outlined in the bar");
    all[0]
}
fn middle_at(s: &Screen, b: &mut Bridge, x: f32) {
    let at = outline(s, b).center().x;
    assert!((at - x).abs() <= 1.0, "the outline's middle is at {at}, not {x}");
}
/// The large photo's rectangle.
fn photo(s: &Screen, b: &mut Bridge) -> Rect {
    loaded(s, b);
    let drawn = s.shapes(b, vec![]).into_iter().filter(|c| c.shape.texture_id() != egui::TextureId::default()).map(|c| c.shape.visual_bounding_rect());
    drawn.max_by(|a, b| a.area().total_cmp(&b.area())).expect("a photo")
}
fn key_event(k: Key, pressed: bool, repeat: bool) -> egui::Event { egui::Event::Key { key: k, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE } }
/// A key pressed and let go again, or else the next press would count as holding it.
fn tap(s: &Screen, b: &mut Bridge, k: Key) { s.frame(b, vec![key_event(k, true, false), key_event(k, false, false)]); }
fn turn_wheel(s: &Screen, b: &mut Bridge, over: egui::Pos2, by: f32) {
    s.frame(b, vec![egui::Event::PointerMoved(over)]);
    s.frame(b, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, by), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel }]);
    for _ in 0..30 { s.frame(b, vec![]); }
}

#[test]
fn the_current_photo_stays_in_the_middle() {
    let (_home, mut s, mut b) = desk_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    middle_at(&s, &mut b, 680.0);
    b.act(Act::Step(1));
    middle_at(&s, &mut b, 680.0);
    s.size = vec2(1100.0, 860.0);
    middle_at(&s, &mut b, 550.0);
    s.size = vec2(1360.0, 860.0);

    b.act(Act::Pick(0));
    let first = outline(&s, &mut b);
    assert!(first.min.x >= 0.0 && first.min.x <= 12.0, "at the left edge: {first:?}");
    b.act(Act::Pick(39));
    let last = outline(&s, &mut b);
    assert!(last.max.x <= 1360.0 && last.max.x >= 1348.0, "at the right edge: {last:?}");

    b.act(Act::Pick(20));
    let at = outline(&s, &mut b);
    turn_wheel(&s, &mut b, at.center(), -300.0);
    assert_eq!(b.files.cursor, 20);
    let slid = outline(&s, &mut b).center().x;
    assert!(slid < 600.0, "the wheel slides the row: {slid}");
    // A star changes a file, and the folder is listed again with the same files.
    let same = b.files.entries.clone();
    b.files.replace(same);
    middle_at(&s, &mut b, slid);
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, 21);
    middle_at(&s, &mut b, 680.0);

    turn_wheel(&s, &mut b, pos2(680.0, at.center().y), -300.0);
    b.act(Act::Review(false));
    s.rest(&mut b);
    b.act(Act::Review(true));
    middle_at(&s, &mut b, 680.0);

    for (many, places) in [(1, vec![680.0]), (3, vec![564.0, 680.0, 796.0])] {
        let (_home, s, mut b) = desk_of(many, vec2(1360.0, 860.0));
        b.act(Act::Pick(0));
        b.act(Act::Review(true));
        for (i, x) in places.into_iter().enumerate() {
            b.act(Act::Pick(i));
            middle_at(&s, &mut b, x);
        }
    }
}

#[test]
fn the_bar_leaves_the_photo_its_room() {
    let size = vec2(820.0, 520.0);
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], size);
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let cell = outline(&s, &mut b);
    assert!(cell.max.y < size.y && size.y - cell.min.y <= 140.0, "bar and line: {cell:?}");
    let with = photo(&s, &mut b);
    assert!(with.max.y <= cell.min.y, "{with:?} above {cell:?}");
    b.look.photo_bar = false;
    assert!(photo(&s, &mut b).height() > with.height() + 50.0);
}

fn click_with(s: &Screen, b: &mut Bridge, at: egui::Pos2, modifiers: Modifiers) {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    s.frame(b, vec![egui::Event::PointerMoved(at)]);
    s.frame(b, vec![button(true)]);
    s.frame(b, vec![button(false)]);
}

#[test]
fn a_click_in_the_bar_goes_there() {
    let (_home, s, mut b) = desk_of(30, vec2(1360.0, 860.0));
    b.act(Act::Pick(10));
    b.act(Act::Review(true));
    let two_on = |s: &Screen, b: &mut Bridge| outline(s, b).center() + vec2(2.0 * 116.0, 0.0);
    for (modifiers, to) in [(Modifiers::NONE, 12), (Modifiers::COMMAND, 14), (Modifiers::SHIFT, 16)] {
        let at = two_on(&s, &mut b);
        click_with(&s, &mut b, at, modifiers);
        assert_eq!((b.files.cursor, b.files.selected.len()), (to, 1));
        middle_at(&s, &mut b, 680.0);
    }
    let at = two_on(&s, &mut b);
    s.click(&mut b, at);
    s.click(&mut b, at);
    assert!(b.review && b.forms.dialog == Dialog::None && b.message.is_empty(), "a double click opens nothing: {}", b.message);
    s.rest(&mut b);
    let before = b.files.cursor;
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, before + 1);
}

#[test]
fn marks_show_in_the_bar_at_once() {
    let (_home, s, mut b) = desk_of(5, vec2(1360.0, 860.0));
    b.act(Act::Pick(2));
    b.act(Act::Review(true));
    let cell = outline(&s, &mut b);
    /// What is drawn under the picture of the cell from `left`: stars, the dot of a label, and "Rejected".
    fn marks(s: &Screen, b: &mut Bridge, under: Rect) -> (usize, Vec<egui::Color32>, bool) {
        let (mut stars, mut dots, mut rejected) = (0, vec![], false);
        for c in s.shapes(b, vec![]) {
            if !under.contains(c.shape.visual_bounding_rect().center()) { continue }
            match &c.shape {
                egui::Shape::Mesh(m) if m.vertices.iter().all(|v| v.color == color::GOLD) => stars += 1,
                egui::Shape::Circle(c) => dots.push(c.fill),
                egui::Shape::Text(t) => rejected |= t.galley.text() == "Rejected",
                _ => {}
            }
        }
        (stars, dots, rejected)
    }
    let below = |r: Rect| Rect::from_min_max(pos2(r.min.x, r.max.y), pos2(r.max.x, r.max.y + 19.0));
    let red = crate::theme::label_color("Red").unwrap();
    assert_eq!(marks(&s, &mut b, below(cell)), (0, vec![], false));
    b.act(Act::Tag(Edit::Rating(3)));
    assert_eq!(marks(&s, &mut b, below(cell)), (3, vec![], false));
    b.act(Act::Tag(Edit::Label("Red".into())));
    assert_eq!(marks(&s, &mut b, below(cell)), (3, vec![red], false));
    b.act(Act::Tag(Edit::Rating(-1)));
    assert_eq!(marks(&s, &mut b, below(cell)), (0, vec![red], true));

    let next = b.files.at(3).unwrap().path.clone();
    b.files.tags.insert(next, bridgecraft_core::xmp::Tags { rating: 2, ..Default::default() });
    assert_eq!(marks(&s, &mut b, below(cell).translate(vec2(116.0, 0.0))), (2, vec![], false));
}

#[test]
fn the_grid_shows_the_photo_the_bar_ended_at() {
    let (_home, s, mut b) = desk_of(200, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    outline(&s, &mut b);
    b.act(Act::Pick(150));
    outline(&s, &mut b);
    b.act(Act::Review(false));
    assert!(shows(&s, &mut b, "p150.png"));
}

/// Where in what was decoded each photo's large and small picture stand.
fn twice(decoded: &[(PathBuf, u32)]) -> Vec<&PathBuf> {
    let mut seen = std::collections::HashSet::new();
    decoded.iter().map(|d| &d.0).filter(|p| !seen.insert(*p)).collect()
}
/// Photos whose small picture was begun after their large one.
fn small_after_large(decoded: &[(PathBuf, u32)]) -> Vec<&PathBuf> {
    let large = |d: &(PathBuf, u32)| d.1 == crate::thumbs::PREVIEW;
    decoded.iter().enumerate().filter(|(i, d)| !large(d) && decoded[..*i].iter().any(|e| large(e) && e.0 == d.0)).map(|(_, d)| &d.0).collect()
}
fn all_there(b: &mut Bridge, places: std::ops::RangeInclusive<usize>) {
    for i in places {
        let p = b.files.at(i).unwrap().path.clone();
        assert!(b.thumbs.there(&p).is_some(), "no picture at {i}");
    }
}

#[test]
fn no_photo_is_decoded_twice() {
    let (_home, s, mut b) = unseen_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    all_there(&mut b, 15..=25);
    let decoded = b.thumbs.decoded();
    assert_eq!(twice(&decoded), Vec::<&PathBuf>::new());
    assert_eq!(decoded.iter().filter(|d| d.1 == crate::thumbs::PREVIEW).count(), 12, "{decoded:?}");
    for _ in 0..8 {
        b.act(Act::Step(1));
        loaded(&s, &mut b);
    }
    assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
    b.act(Act::Pick(2));
    loaded(&s, &mut b);
    all_there(&mut b, 0..=7);
    assert_eq!(small_after_large(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

#[test]
fn flicking_forward_decodes_nothing_twice() {
    for wide in [1360.0, 1920.0, 2560.0] {
        let (_home, s, mut b) = unseen_of(60, vec2(wide, 860.0));
        b.act(Act::Pick(0));
        b.act(Act::Review(true));
        loaded(&s, &mut b);
        for _ in 0..20 {
            b.act(Act::Step(1));
            s.frame(&mut b, vec![]);
        }
        loaded(&s, &mut b);
        assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new(), "{wide} wide");
    }
}

#[test]
fn a_bar_slid_far_away_still_gets_small_ones() {
    let (_home, s, mut b) = unseen_of(60, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let sizes = |b: &Bridge, at: usize| {
        let p = &b.files.at(at).unwrap().path;
        b.thumbs.decoded().into_iter().filter(|d| d.0 == *p).map(|d| d.1).collect::<Vec<_>>()
    };
    // Just ahead, where an arrow key gets to: one decoding for both.
    for at in 9..=11 { assert_eq!(sizes(&b, at), [crate::thumbs::PREVIEW], "place {at}") }
    let over = outline(&s, &mut b).center();
    turn_wheel(&s, &mut b, over, -4000.0);
    loaded(&s, &mut b);
    assert_eq!(b.files.cursor, 0);
    assert_eq!(sizes(&b, 35), [b.look.thumb], "far away, small");
    assert!((15..60).all(|at| !sizes(&b, at).contains(&crate::thumbs::PREVIEW)), "and no large one");
}

#[test]
fn other_files_have_an_icon_in_the_bar() {
    let (_home, s, mut b) = unseen(&["a/", "b.png", "c.txt", "d.png", "e.mp4", "f.pdf", "g.png"], vec2(1360.0, 860.0));
    pick(&mut b, "d.png");
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    outline(&s, &mut b);
    let others: Vec<PathBuf> = b.files.entries.iter().filter(|e| !e.kind.is_photo()).map(|e| e.path.clone()).collect();
    assert_eq!(others.len(), 4);
    assert!(b.thumbs.decoded().iter().all(|d| !others.contains(&d.0)));
    assert!(others.iter().all(|p| !b.thumbs.asked_of(p)));
    assert_eq!(b.thumbs.icons_asked(), 0);
    assert!(shows(&s, &mut b, "TXT"), "a card of our own");
}

#[test]
fn a_held_arrow_leaves_nothing_behind() {
    let (_home, s, mut b) = unseen_of(60, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    s.frame(&mut b, vec![]);
    for n in 0..40 {
        let cursor = b.files.cursor;
        s.frame(&mut b, vec![key_event(Key::ArrowRight, true, n > 0)]);
        // What was in the bar's sight in that frame.
        let from = (cursor as f32 * 116.0 - (1344.0 - 108.0) / 2.0).max(0.0);
        let sight = (from / 116.0) as usize..((from + 1344.0) / 116.0).ceil() as usize;
        for p in b.thumbs.bar_waiting() {
            let at = b.files.position(&p).unwrap();
            assert!(sight.contains(&at), "{at} waits, out of sight {sight:?}");
        }
    }
    s.frame(&mut b, vec![key_event(Key::ArrowRight, false, false)]);
    assert_eq!(b.files.cursor, 40);
    loaded(&s, &mut b);
    for i in 37..=48 {
        let p = b.files.at(i).unwrap().path.clone();
        assert!(b.thumbs.state_of(&p, b.look.thumb).0, "no large picture at {i}");
    }
    // And the row followed: its current photo is outlined, with a picture on each side.
    outline(&s, &mut b);
    all_there(&mut b, 35..=45);
    assert_eq!(small_after_large(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

const F: Key = Key::F;

#[test]
fn f_and_the_button_switch_the_bar() {
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    let with = photo(&s, &mut b).height();
    tap(&s, &mut b, F);
    assert!(!b.look.photo_bar);
    assert!(photo(&s, &mut b).height() > with + 50.0);
    tap(&s, &mut b, F);
    assert_eq!(photo(&s, &mut b).height(), with);

    for shown in [false, true] {
        // The button is the one before "Close".
        let close = s.rest(&mut b).into_iter().find(|t| t.text == "Close").expect("the button").at;
        s.click(&mut b, pos2(close.min.x - 22.0, close.center().y));
        assert_eq!(b.look.photo_bar, shown);
    }

    s.frame(&mut b, vec![key_event(F, true, false)]);
    for _ in 0..3 { s.frame(&mut b, vec![key_event(F, true, true)]); }
    s.frame(&mut b, vec![key_event(F, false, false)]);
    assert!(!b.look.photo_bar, "a held key switches once");
}

#[test]
fn switching_the_bar_decodes_nothing() {
    let (_home, s, mut b) = unseen_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(5));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let large = |s: &Screen, b: &mut Bridge| s.shapes(b, vec![]).into_iter().map(|c| (c.shape.visual_bounding_rect().area(), c.shape.texture_id()))
        .filter(|c| c.1 != egui::TextureId::default()).max_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1);
    let before = (b.thumbs.decoded(), b.thumbs.requests(), large(&s, &mut b));
    for _ in 0..8 {
        tap(&s, &mut b, F);
        s.rest(&mut b);
    }
    assert_eq!((b.thumbs.decoded(), b.thumbs.requests(), large(&s, &mut b)), before);

    // With the bar's own requests still waiting.
    b.thumbs.let_the_bar(0);
    b.act(Act::Pick(30));
    s.rest(&mut b);
    let waiting = b.thumbs.bar_waiting();
    assert!(!waiting.is_empty());
    tap(&s, &mut b, F);
    s.rest(&mut b);
    assert!(b.thumbs.bar_waiting().is_empty() && waiting.iter().all(|p| !b.thumbs.asked_of(p)), "switched off, it takes them back");
    tap(&s, &mut b, F);
    s.rest(&mut b);
    assert_eq!(b.thumbs.bar_waiting(), waiting);
    b.thumbs.let_the_bar(1);
    loaded(&s, &mut b);
    assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

#[test]
fn f_does_nothing_elsewhere() {
    let (_home, s, mut b) = desk(&["a.png", "b.png"], vec2(1360.0, 860.0));
    pick(&mut b, "a.png");
    let still = |s: &Screen, b: &mut Bridge, wherever: &str| {
        tap(s, b, F);
        assert!(b.look.photo_bar, "{wherever}");
    };
    still(&s, &mut b, "in the grid");
    b.act(Act::View(View::Filmstrip));
    still(&s, &mut b, "in the Filmstrip view");
    b.act(Act::View(View::Thumbnails));
    b.act(Act::Find);
    s.rest(&mut b);
    assert!(s.ctx.memory(|m| m.focused().is_some()));
    still(&s, &mut b, "in the search box");
    b.act(Act::Review(true));
    s.rest(&mut b);
    tap(&s, &mut b, Key::F2);
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::Rename);
    still(&s, &mut b, "with the Rename window open");
    b.forms.dialog = Dialog::Keys;
    s.rest(&mut b);
    still(&s, &mut b, "with the list of keys open");
    b.forms.dialog = Dialog::None;
    s.rest(&mut b);
    // The large view has no menu of its own.
    egui::Popup::open_id(&s.ctx, egui::Id::unique("a menu"));
    still(&s, &mut b, "with a menu open");
    egui::Popup::close_all(&s.ctx);
    s.rest(&mut b);
    let find = |pressed| egui::Event::Key { key: F, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND };
    s.frame(&mut b, vec![find(true), find(false)]);
    assert!(b.look.photo_bar, "Ctrl+F is Find");
    s.rest(&mut b);
    b.act(Act::Review(true));
    s.rest(&mut b);
    s.ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
    s.rest(&mut b);
    tap(&s, &mut b, F);
    assert!(!b.look.photo_bar, "and here it works");
}

/// Frames for as long as a row that slides on takes to stop.
fn glide(s: &Screen, b: &mut Bridge) { for _ in 0..180 { s.frame(b, vec![]); } }

#[test]
fn the_bar_finds_the_photo_when_the_row_changes() {
    let (_home, mut s, mut b) = desk_of(60, vec2(1360.0, 860.0));
    // The list is changed by hand here, and the watcher would put the real one back.
    b.watcher.rest();
    let all = b.files.entries.clone();
    b.files.replace(all.iter().filter(|e| e.name.as_str() < "p014.png").cloned().collect());
    b.act(Act::Pick(5));
    b.act(Act::Review(true));
    glide(&s, &mut b);
    b.act(Act::Review(false));
    b.files.replace(all);
    b.act(Act::Pick(40));
    b.act(Act::Review(true));
    glide(&s, &mut b);
    middle_at(&s, &mut b, 680.0);

    s.size = vec2(1936.0, 860.0);
    b.act(Act::Pick(59));
    glide(&s, &mut b);
    s.size = vec2(1360.0, 860.0);
    glide(&s, &mut b);
    let last = outline(&s, &mut b);
    assert!(last.max.x <= 1360.0 && last.max.x >= 1348.0, "{last:?}");

    // Thrown with the mouse, and an arrow key while the row still moves.
    b.act(Act::Pick(30));
    glide(&s, &mut b);
    let y = outline(&s, &mut b).center().y;
    let button = |x: f32, pressed| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(900.0, y))]);
    s.frame(&mut b, vec![button(900.0, true)]);
    for x in [860.0, 820.0, 780.0] { s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(x, y))]); }
    s.frame(&mut b, vec![button(780.0, false)]);
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, 31);
    glide(&s, &mut b);
    middle_at(&s, &mut b, 680.0);
}

#[test]
fn the_current_photo_is_read_before_those_of_the_bar() {
    let (_home, s, mut b) = desk_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    s.rest(&mut b);
    // As in a folder that is still being read.
    b.files.tags.clear();
    b.files.facts.clear();
    b.look.on_screen.clear();
    // Not a whole frame, which would hand the list on to the reader.
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), s.size)), ..Default::default() };
    s.ctx.run_ui(input, |ui| b.review_screen(ui, &mut vec![])).textures_delta.clear();
    assert_eq!(b.look.on_screen.first(), b.files.current().map(|e| &e.path));
}
