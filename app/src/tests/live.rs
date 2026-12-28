//! Changes made outside the app.
use super::*;
use bridgecraft_core::pictures::can_show;

#[test]
fn changes_by_other_apps_show_up_by_themselves() {
    let d = scratch();
    let home = scratch();
    for n in ["b.jpg", "c.png"] { picture(&d.join(n)) }
    fs::write(d.join("d.psd"), "8BPS").unwrap();
    // The rating as an attribute, the way other apps write it.
    let jpg = fs::read(d.join("b.jpg")).unwrap();
    let rated = |r: char| {
        let xmp = format!("http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"{r}\"/></rdf:RDF></x:xmpmeta>");
        [&jpg[..2], &[0xFF, 0xE1], &(xmp.len() as u16 + 2).to_be_bytes(), xmp.as_bytes(), &jpg[2..]].concat()
    };
    fs::write(d.join("b.jpg"), rated('2')).unwrap();
    let mut b = open(&egui::Context::default(), &d, &home);
    settle(&mut b);
    assert_eq!(b.files.tags_of(&d.join("b.jpg")).rating, 2);
    b.act(Act::Pick(1));
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "half typed".into();
    b.forms.new_folder = "Pi".into();

    let rate = |n: &str, r| bridgecraft_core::meta::write(&d.join(n), &Change { rating: Some(r), ..Default::default() }).unwrap();
    fs::write(d.join("b.jpg"), rated('5')).unwrap(); // the same size as before
    rate("c.png", 3);
    rate("d.psd", 4); // in a sidecar
    until(&mut b, "outside ratings", |b| ["b.jpg", "c.png", "d.psd"].map(|n| b.files.tags_of(&d.join(n)).rating) == [5, 3, 4]);

    picture(&d.join("a.png"));
    until(&mut b, "a new file", |b| names(b) == ["a.png", "b.jpg", "c.png", "d.psd"]);
    until(&mut b, "its details", |b| b.files.facts.get(&d.join("a.png")).is_some_and(|f| f.size == Some([360, 240])));
    assert_eq!(b.files.current().unwrap().name, "c.png", "the cursor follows its file");
    fs::remove_file(d.join("b.jpg")).unwrap();
    fs::remove_file(d.join("d.psd.xmp")).unwrap();
    until(&mut b, "a removed file and sidecar", |b| names(b) == ["a.png", "c.png", "d.psd"] && b.files.tags_of(&d.join("d.psd")).rating == 0);
    fs::rename(d.join("a.png"), d.join("z.png")).unwrap();
    until(&mut b, "a renamed file", |b| names(b) == ["c.png", "d.psd", "z.png"]);
    assert_eq!((b.files.current().unwrap().name.as_str(), b.files.selected.len()), ("c.png", 1));
    assert_eq!((b.forms.dialog, b.forms.rename.pattern.as_str(), b.forms.new_folder.as_str()), (Dialog::Rename, "half typed", "Pi"));

    // Reviewing goes on when a file comes or goes.
    b.act(Act::Ask(Dialog::None));
    b.act(Act::Review(true));
    fs::remove_file(d.join("d.psd")).unwrap();
    until(&mut b, "one gone during review", |b| names(b) == ["c.png", "z.png"]);
    assert!(b.review && b.files.current().unwrap().name == "c.png");
    fs::remove_file(d.join("c.png")).unwrap();
    until(&mut b, "the reviewed one gone", |b| names(b) == ["z.png"]);
    assert!(b.review && b.files.current().unwrap().name == "z.png");

    b.act(Act::NewCollection("Outside".into()));
    b.act(Act::Go(Place::Collection("Outside".into())));
    rate("z.png", 1);
    until(&mut b, "a rating in a collection", |b| b.files.tags_of(&d.join("z.png")).rating == 1);
    b.act(Act::DeleteCollection("Outside".into()));
}

#[test]
fn a_file_caught_mid_save_keeps_its_stars_and_picture() {
    let d = scratch();
    let home = scratch();
    let files = ["a.jpg", "b.png"].map(|n| d.join(n));
    let rate = |p: &Path, r| bridgecraft_core::meta::write(p, &Change { rating: Some(r), ..Default::default() }).unwrap();
    for p in &files { picture(p); rate(p, 4) }
    let whole = files.each_ref().map(|p| { rate(p, 5); let b = fs::read(p).unwrap(); rate(p, 4); b });
    let mut b = open(&egui::Context::default(), &d, &home);
    settle(&mut b);
    let ready = |b: &mut Bridge| files.iter().all(|p| matches!(b.thumbs.get(p, THUMB), Pic::Ready(_)));
    until(&mut b, "pictures", ready);

    for (p, all) in files.iter().zip(&whole) { fs::write(p, &all[..40]).unwrap() }
    throughout(&mut b, "halfway through a save", |b| ready(b) && b.message.is_empty() && names(b).len() == 2 && files.iter().all(|p| b.files.tags_of(p).rating == 4));
    // Some apps delete the file first.
    fs::remove_file(&files[0]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    for (p, all) in files.iter().zip(&whole) { fs::write(p, all).unwrap() }
    // Asked for all along, as the window does: a picture that nobody looks at may be dropped.
    until(&mut b, "saved", |b| { assert!(ready(b), "never blank"); files.iter().all(|p| b.files.tags_of(p).rating == 5) });

    // A different picture under the same name replaces the one shown.
    let id = |b: &mut Bridge| if let Pic::Ready(t) = b.thumbs.get(&files[1], THUMB) { Some(t.resolution()) } else { None };
    image::RgbImage::new(100, 300).save(&files[1]).unwrap();
    until(&mut b, "a new picture", |b| { assert!(ready(b), "never blank"); id(b) == Some([120, 360]) || id(b) == Some([100, 300]) });
}

#[test]
fn our_own_edits_win_and_then_all_is_quiet() {
    let d = scratch();
    let home = scratch();
    let p = d.join("a.jpg");
    picture(&p);
    let ctx = egui::Context::default();
    let repaints = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = repaints.clone();
    let count = move || repaints.load(std::sync::atomic::Ordering::SeqCst);
    ctx.set_request_repaint_callback(move |_| { counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst); });
    let mut b = open(&ctx, &d, &home);
    settle(&mut b);
    until(&mut b, "picture", |b| matches!(b.thumbs.get(&p, THUMB), Pic::Ready(_)));
    let shown = |b: &mut Bridge| if let Pic::Ready(t) = b.thumbs.get(&p, THUMB) { Some(t.id()) } else { None };
    let before = shown(&mut b);

    b.act(Act::Pick(0));
    b.act(Act::Tag(Edit::Rating(4)));
    settle(&mut b);
    // A read that began before the edit was saved, but arrives after it.
    b.tagger.reports.tags.send(Done { path: p.clone(), ticket: 0, result: Ok(Default::default()), did: crate::tagger::Did::Read, stamps: None }).unwrap();
    throughout(&mut b, "an old read must not undo the edit", |b| b.files.tags_of(&p).rating == 4);
    assert_eq!(shown(&mut b), before, "tagging doesn't decode the picture again");

    b.tagger.reports.tags.send(Done { path: p.clone(), ticket: 0, result: Err("the disk is full".into()), did: crate::tagger::Did::Tagged, stamps: None }).unwrap();
    let name = crate::text::file_name(&p);
    until(&mut b, "why it failed, without the whole path", |b| b.message == format!("Couldn't tag {name}: the disk is full"));

    // Another app's label and our rating, at about the same time.
    bridgecraft_core::meta::write(&p, &Change { label: Some("Red".into()), ..Default::default() }).unwrap();
    b.act(Act::Tag(Edit::Rating(2)));
    until(&mut b, "both changes", |b| b.files.tags_of(&p).rating == 2 && b.files.tags_of(&p).label == "Red");
    throughout(&mut b, "both stay", |b| b.files.tags_of(&p).rating == 2 && b.files.tags_of(&p).label == "Red");

    let quiet = count();
    throughout(&mut b, "nothing changed", |_| true);
    assert_eq!(count(), quiet, "no repaints while nothing changes");
}

/// Damaged tags must not look like no tags.
#[test]
fn tags_that_cannot_be_read_say_so() {
    let (d, home) = (scratch(), scratch());
    fs::write(d.join("a.psd"), "8BPS").unwrap();
    fs::write(d.join("a.psd.xmp"), "<oops").unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    b.act(Act::Pick(0));
    let warned = |b: &mut Bridge| s.rest(b).iter().any(|t| t.text.starts_with("Its tags can't be read"));
    until(&mut b, "a warning", warned);
    fs::remove_file(d.join("a.psd.xmp")).unwrap();
    meta::edit(&d.join("a.psd"), &[Edit::Rating(2)]).unwrap();
    until(&mut b, "readable again", |b| b.files.tags_of(&d.join("a.psd")).rating == 2);
    assert!(!warned(&mut b));
}

#[test]
fn a_folder_that_goes_away_comes_back_whole() {
    let (d, home) = (scratch(), scratch());
    let (open_one, aside) = (d.join("open"), d.join("aside"));
    fs::create_dir(&open_one).unwrap();
    for n in ["a.png", "b.png"] { picture(&open_one.join(n)) }
    let mut b = open(&egui::Context::default(), &open_one, &home);
    settle(&mut b);
    b.act(Act::Pick(1));
    // As when a network drive sleeps: the files stay on screen.
    fs::rename(&open_one, &aside).unwrap();
    throughout(&mut b, "a folder that can't be read says nothing", |b| names(b) == ["a.png", "b.png"] && current(b) == "b.png");
    fs::rename(&aside, &open_one).unwrap();
    picture(&open_one.join("c.png"));
    until(&mut b, "the new file", |b| names(b) == ["a.png", "b.png", "c.png"]);
    assert_eq!(current(&b), "b.png");
}

#[test]
fn a_file_can_turn_into_a_folder_and_many_can_arrive_at_once() {
    let (d, home) = (scratch(), scratch());
    fs::write(d.join("thing"), "a file").unwrap();
    let mut b = open(&egui::Context::default(), &d, &home);
    settle(&mut b);
    fs::remove_file(d.join("thing")).unwrap();
    fs::create_dir(d.join("thing")).unwrap();
    for i in 0..500 { fs::write(d.join(format!("{i}.txt")), "x").unwrap() }
    until(&mut b, "all of them", |b| b.files.entries.len() == 501);
    assert_eq!(b.files.entries[0].kind, Kind::Folder, "folders first");
    settle_files(&mut b);
    fs::remove_dir(d.join("thing")).unwrap();
    until(&mut b, "one fewer", |b| b.files.entries.len() == 500);
}

/// The limits are many times what a slow computer needs. They catch work that
/// grows with the square of the number of files, not small changes.
#[test]
#[ignore = "about time, so it only runs on its own: cargo test -- --ignored large_folder"]
fn a_large_folder_stays_quick() {
    const FILES: usize = 5000;
    let (d, home) = (scratch(), scratch());
    for i in 0..FILES { fs::write(d.join(format!("{i}.txt")), "x").unwrap() }
    let s = Screen::new(vec2(1360.0, 860.0));
    let time = |what: &str, most: u64, work: &mut dyn FnMut()| {
        let start = Instant::now();
        work();
        println!("{what}: {:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_millis(most), "{what} took {:?}", start.elapsed());
    };
    let mut b = None;
    time("opening", 5_000, &mut || b = Some(open(&s.ctx, &d, &home)));
    let mut b = b.unwrap();
    time("reading, while drawing", 60_000, &mut || while b.files.facts.len() < FILES || b.files.tags.len() < FILES { s.frame(&mut b, vec![]); });
    time("a frame", 1_000, &mut || { s.frame(&mut b, vec![]); });
    b.files.filter.text = "77".into();
    time("filtering", 1_000, &mut || b.files.refilter());
    b.act(Act::SelectAll);
    time("a frame with many selected", 1_000, &mut || { s.frame(&mut b, vec![]); });
    b.act(Act::Ask(Dialog::Rename));
    time("a frame of the rename window", 1_000, &mut || { s.frame(&mut b, vec![]); });
}

/// What a folder of photos took. Holds counts and times only, never a name.
struct Measured { bar: bool, photos: usize, screen: Option<Duration>, on_screen: usize, read: (usize, Duration), steps: Vec<Step>, after: Option<After> }
/// The photos kept ready 10 s after the last step, and how long the jump took to be sharp, if it was.
struct After { kept: usize, jump: Option<Duration> }
/// `sharp` is None if the next step came first.
struct Step { sharp: Option<Duration>, blank_frames: usize }

/// One frame at 143 Hz.
const FRAME: Duration = Duration::from_millis(7);

/// Opens `folder` in a window of 1920 by 1080, reads it, and goes through its photos in review,
/// one every `pace`. A step waits up to `most_waiting` for its photo to be sharp: the next press
/// is held back only if that is longer than the pace. Only reads the folder.
///
/// With `memory`, two more figures are taken at the end: how many photos are kept after a rest, and how
/// long a jump takes. So many GB are then what photos may be kept in, and the computer's free memory is
/// read, as in the app. At 0 nothing is read and nothing further is kept, which is what they compare with.
fn measure_folder(folder: &Path, bar: bool, steps: usize, pace: Duration, most_waiting: Duration, most_reading: Duration, memory: Option<u64>) -> Measured {
    let home = scratch();
    let s = Screen::new(vec2(1920.0, 1080.0));
    // A frame, or a wait for the next one. A slow frame is followed at once.
    let frame = |b: &mut Bridge, events: Vec<egui::Event>| { let began = Instant::now(); s.shapes(b, events); began };
    let rest = |began: Instant| std::thread::sleep(FRAME.saturating_sub(began.elapsed()));
    let is_read = |b: &Bridge, p: &Path| (b.files.tags.contains_key(p) || b.files.problems.contains_key(p)) && b.files.facts.contains_key(p);

    let start = Instant::now();
    let mut b = open(&s.ctx, folder, &home);
    b.look.photo_bar = bar;
    if let Some(gb) = memory.filter(|&gb| gb > 0) {
        b.look.memory = gb;
        b.thumbs.watch_memory();
    }
    let (mut screen, mut on_screen, mut read) = (None, 0, None);
    while (screen.is_none() || read.is_none()) && start.elapsed() < most_reading {
        let began = frame(&mut b, vec![]);
        if screen.is_none() { if let (n @ 1.., 0) = b.thumbs.asked_for() { (screen, on_screen) = (Some(start.elapsed()), n) } }
        if read.is_none() && !b.files.entries.is_empty() && b.files.entries.iter().all(|e| e.kind == Kind::Folder || is_read(&b, &e.path)) { read = Some(start.elapsed()) }
        rest(began);
    }
    let read_in = read.unwrap_or_else(|| start.elapsed());
    let files_read = b.files.entries.iter().filter(|e| e.kind != Kind::Folder && is_read(&b, &e.path)).count();

    let is_photo = |b: &Bridge, i: usize| b.files.at(i).is_some_and(|e| can_show(e.kind));
    let photos = (0..b.files.shown.len()).filter(|&i| is_photo(&b, i)).count();
    let mut made = vec![];
    if let Some(first) = (0..b.files.shown.len()).find(|&i| is_photo(&b, i)) {
        b.act(Act::Pick(first));
        b.act(Act::Review(true));
        let path = b.files.current().expect("the first photo is picked").path.clone();
        let waiting = Instant::now();
        while !b.thumbs.state_of(&path, b.look.thumb).0 && waiting.elapsed() < Duration::from_secs(20) { let began = frame(&mut b, vec![]); rest(began); }

        let right = egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        // The step in progress: when its press frame began, and its photo.
        let mut on: Option<(Instant, PathBuf, Step)> = None;
        let (from, mut presses) = (Instant::now(), 0);
        loop {
            // Scheduled from the start, so that delays don't add up.
            let held = most_waiting > pace && on.as_ref().is_some_and(|(pressed, _, step)| step.sharp.is_none() && pressed.elapsed() < most_waiting);
            let press = from.elapsed() >= pace * (presses + 1) && !held;
            if press {
                made.extend(on.take().map(|(_, _, step)| step));
                if made.len() == steps || b.files.cursor + 1 >= b.files.shown.len() { break }
                presses += 1;
            }
            let began = frame(&mut b, if press { vec![right.clone()] } else { vec![] });
            if press {
                // The app moved on at the end of this frame. Other files are passed, not counted.
                on = b.files.current().filter(|e| can_show(e.kind)).map(|e| (began, e.path.clone(), Step { sharp: None, blank_frames: 0 }));
            }
            if let Some((pressed, path, step)) = &mut on {
                let (sharp, any) = b.thumbs.state_of(path, b.look.thumb);
                if sharp && step.sharp.is_none() { step.sharp = Some(pressed.elapsed()) }
                // The press frame still drew the photo before.
                if !press && !any { step.blank_frames += 1 }
            }
            rest(began);
        }
    }
    let after = memory.filter(|_| !made.is_empty()).map(|_| {
        let run = |b: &mut Bridge, long: Duration| { let from = Instant::now(); while from.elapsed() < long { let began = frame(b, vec![]); rest(began); } };
        run(&mut b, Duration::from_secs(10));
        let kept = b.thumbs.kept_photos();
        // The first jump leads where nothing is kept, so that far ones are being made at the second.
        let away = |b: &mut Bridge| {
            b.act(Act::Pick((b.files.cursor + 300) % b.files.shown.len()));
            b.files.current().expect("a photo is picked").path.clone()
        };
        away(&mut b);
        run(&mut b, Duration::from_secs(1));
        let (path, jumped) = (away(&mut b), Instant::now());
        while !b.thumbs.state_of(&path, b.look.thumb).0 && jumped.elapsed() < Duration::from_secs(20) { let began = frame(&mut b, vec![]); rest(began); }
        After { kept, jump: b.thumbs.state_of(&path, b.look.thumb).0.then(|| jumped.elapsed()) }
    });
    Measured { bar: b.look.photo_bar, photos, screen, on_screen, read: (files_read, read_in), steps: made, after }
}

/// The figures of one run on the owner's photos. Prints counts and times, never a name.
#[test]
#[ignore = "set BRIDGECRAFT_PHOTOS to a folder of photos"]
fn real_photos_keep_up() {
    const STEPS: usize = 200;
    let folder = std::env::var_os("BRIDGECRAFT_PHOTOS").expect("set BRIDGECRAFT_PHOTOS to a folder of photos");
    // It waits no longer than the pace, so no press is ever held back.
    let pace = Duration::from_millis(100);
    // "off" measures without the photo bar.
    let bar = std::env::var_os("BRIDGECRAFT_BAR").is_none_or(|v| v != "off");
    println!("photo bar: {}", if bar { "on" } else { "off" });
    // GB for the photos, or 0 to compare with. Without it nothing is kept further, and there are no more figures.
    let memory = std::env::var("BRIDGECRAFT_MEMORY").ok().map(|m| m.parse::<u64>().expect("BRIDGECRAFT_MEMORY is a number of GB"));
    if let Some(gb) = memory { println!("memory for photos: {gb} GB") }
    let m = measure_folder(Path::new(&folder), bar, STEPS, pace, pace, Duration::from_secs(25), memory);
    assert!(m.photos > STEPS, "the folder has {} photos, and {} are needed", m.photos, STEPS + 1);
    println!("photos: {}", m.photos);
    println!("first screen: {:?}", m.screen);
    println!("pictures on the first screen: {}", m.on_screen);
    println!("files read: {} in {:?}", m.read.0, m.read.1);
    println!("steps: {}", m.steps.len());
    for ms in [7, 16, 50, 100] {
        let within = m.steps.iter().filter(|s| s.sharp.is_some_and(|d| d <= Duration::from_millis(ms))).count();
        println!("sharp within {ms} ms: {within}");
    }
    println!("never sharp: {}", m.steps.iter().filter(|s| s.sharp.is_none()).count());
    println!("steps with a blank frame: {}", m.steps.iter().filter(|s| s.blank_frames > 0).count());
    // One that never became sharp counts as longer than any that did.
    let mut times: Vec<Duration> = m.steps.iter().map(|s| s.sharp.unwrap_or(Duration::MAX)).collect();
    times.sort();
    for (what, percent) in [("median", 50), ("95th percentile", 95)] {
        match times[(times.len() * percent).div_ceil(100) - 1] { Duration::MAX => println!("{what}: never"), d => println!("{what}: {d:?}") }
    }
    if let Some(after) = m.after {
        println!("photos kept ready 10 s after the last step: {}", after.kept);
        match after.jump { None => println!("jump sharp after: never"), Some(d) => println!("jump sharp after: {d:?}") }
    }
}

/// Eight flat pictures, quick to enlarge also in an unoptimised build.
fn eight_strips(dir: &Path) {
    for i in 0..8 { image::RgbImage::from_fn(360, 24, |x, y| image::Rgb([x as u8, y as u8, 90])).save(dir.join(format!("{i}.png"))).unwrap() }
}

#[test]
fn a_folder_of_photos_can_be_measured() {
    let d = scratch();
    eight_strips(&d);
    // Each step waits as long as the first photo may take, so that "became sharp" is no hidden
    // time limit on a busy computer with an unoptimised build.
    let m = measure_folder(&d, true, 5, Duration::from_millis(100), Duration::from_secs(20), Duration::from_secs(20), None);
    assert_eq!(m.photos, 8, "photos found");
    assert_eq!(m.read.0, 8, "photos read");
    assert!(m.on_screen > 0, "pictures on the first screen");
    assert_eq!(m.steps.len(), 5, "steps recorded");
    assert!(m.steps.iter().all(|s| s.sharp.is_some()), "every step became sharp");
    assert!(m.steps.iter().all(|s| s.blank_frames == 0), "no step was blank");
    assert!(m.bar, "it ran with the photo bar");
}

#[test]
fn a_folder_can_be_measured_without_the_photo_bar() {
    let d = scratch();
    eight_strips(&d);
    let m = measure_folder(&d, false, 5, Duration::from_millis(100), Duration::from_secs(20), Duration::from_secs(20), None);
    assert!(!m.bar, "it ran without the photo bar");
    assert_eq!((m.photos, m.steps.len()), (8, 5));
    assert!(m.steps.iter().all(|s| s.sharp.is_some() && s.blank_frames == 0), "every step became sharp, and none was blank");
}
