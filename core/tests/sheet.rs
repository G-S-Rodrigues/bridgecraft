//! The contact sheet: the finished PDF, and how it is saved.
use bridgecraft_core::pictures::Ours;
use bridgecraft_core::sheet::{for_decoding, make, places, save, shown, Letters, Made, Sheet, Wanted, PAGE};
use bridgecraft_core::xmp::Change;
use image::{Rgb, RgbImage, Rgba, RgbaImage};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime};

const OURS: &[u8] = include_bytes!("../../app/assets/FamiljenGrotesk.ttf");
fn letters() -> Letters { Letters::new(OURS.to_vec()).unwrap() }
/// A colour of its own for each of the first 64 numbers.
fn colour(n: usize) -> [u8; 3] { [n % 4, n / 4 % 4, n / 16].map(|c| c as u8 * 70 + 20) }
fn jpeg(n: usize) -> Vec<u8> {
    let [r, g, b] = colour(n);
    bridgecraft_core::pictures::flat_jpeg(&RgbaImage::from_pixel(36, 24, image::Rgba([r, g, b, 255])), 80).unwrap()
}
fn sheet(names: &[&str]) -> Vec<u8> {
    let mut s = Sheet::new(letters(), names.len()).unwrap();
    for (n, name) in names.iter().enumerate() { s.add(name, [36, 24], &jpeg(n)) }
    s.finish().unwrap()
}

// A reader for what we write: nothing in it is compressed but the pictures.

fn find(all: &[u8], what: &str) -> Option<usize> { all.windows(what.len()).position(|w| w == what.as_bytes()) }

/// Every object by its number, found through the table at the end.
fn objects(pdf: &[u8]) -> BTreeMap<usize, &[u8]> {
    let last = pdf.windows(9).rposition(|w| w == b"startxref").expect("startxref");
    let table: usize = std::str::from_utf8(&pdf[last + 9..]).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(pdf[table..].starts_with(b"xref\n0 "));
    let lines = std::str::from_utf8(&pdf[table..last]).unwrap().lines().skip(2);
    let places: Vec<(usize, usize)> = lines.take_while(|l| !l.starts_with("trailer")).enumerate()
        .filter(|(_, l)| l.trim_end().ends_with('n')).map(|(number, l)| (number, l[..10].parse().unwrap())).collect();
    let mut ends: Vec<usize> = places.iter().map(|p| p.1).chain([table]).collect();
    ends.sort_unstable();
    places.iter().map(|&(n, at)| {
        assert!(pdf[at..].starts_with(format!("{n} 0 obj").as_bytes()), "the table's place for {n}");
        (n, &pdf[at..*ends.iter().find(|e| **e > at).unwrap()])
    }).collect()
}
/// The dictionary of an object as text, and its stream.
fn parts(object: &[u8]) -> (String, &[u8]) {
    let Some(at) = find(object, "stream\n") else { return (String::from_utf8_lossy(object).into_owned(), &[]) };
    let dict = String::from_utf8_lossy(&object[..at]).into_owned();
    let length: usize = after(&dict, "/Length ")[0].parse().unwrap();
    (dict, &object[at + 7..at + 7 + length])
}
/// The words after `key`, without brackets.
fn after<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let rest = &text[text.find(key).unwrap_or_else(|| panic!("no {key} in {text}")) + key.len()..];
    rest.split(|c: char| c.is_whitespace() || "[]<>".contains(c)).filter(|w| !w.is_empty()).collect()
}
fn reference(text: &str, key: &str) -> usize { after(text, key)[0].parse().unwrap() }

#[derive(Debug)]
enum Token { Word(String), Text(Vec<u8>) }
fn tokens(b: &[u8]) -> Vec<Token> {
    let (mut all, mut i) = (vec![], 0);
    while i < b.len() {
        match b[i] {
            b'(' => {
                let (mut out, mut deep) = (vec![], 0);
                i += 1;
                while b[i] != b')' || deep > 0 {
                    if b[i] == b'\\' {
                        i += 1;
                        match b[i] {
                            b'n' => out.push(b'\n'), b'r' => out.push(b'\r'), b't' => out.push(b'\t'), b'b' => out.push(8), b'f' => out.push(12),
                            b'0'..=b'7' => { out.push(u8::from_str_radix(std::str::from_utf8(&b[i..i + 3]).unwrap(), 8).unwrap()); i += 2 }
                            c => out.push(c),
                        }
                    } else {
                        deep += i32::from(b[i] == b'(') - i32::from(b[i] == b')');
                        out.push(b[i]);
                    }
                    i += 1;
                }
                all.push(Token::Text(out));
                i += 1;
            }
            b'<' => {
                let end = i + b[i..].iter().position(|c| *c == b'>').unwrap();
                all.push(Token::Text(b[i + 1..end].chunks(2).map(|h| u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap()).collect()));
                i = end + 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                let end = b[i..].iter().position(|c| c.is_ascii_whitespace() || *c == b'(' || *c == b'<').map_or(b.len(), |n| i + n);
                all.push(Token::Word(String::from_utf8_lossy(&b[i..end]).into_owned()));
                i = end;
            }
        }
    }
    all
}
/// The font's own table from a glyph back to its letter.
fn text_table(all: &BTreeMap<usize, &[u8]>) -> BTreeMap<u16, char> {
    let mut table = BTreeMap::new();
    let hex = |w: &str| u32::from_str_radix(w.trim_matches(['<', '>']), 16).unwrap();
    for (_, stream) in all.values().map(|o| parts(o)).filter(|(_, s)| find(s, "begincmap").is_some()) {
        let mut inside = "";
        for line in std::str::from_utf8(stream).unwrap().lines() {
            if line.ends_with("beginbfchar") { inside = "char" } else if line.ends_with("beginbfrange") { inside = "range" } else if line.starts_with("endbf") { inside = "" } else if !inside.is_empty() {
                let w: Vec<u32> = line.split_whitespace().map(hex).collect();
                let (first, last, letter) = if inside == "char" { (w[0], w[0], w[1]) } else { (w[0], w[1], w[2]) };
                for g in first..=last { table.insert(g as u16, char::from_u32(letter + g - first).unwrap()); }
            }
        }
    }
    table
}

/// Checks the file and gives the names of its pictures in the order they are drawn.
/// The n-th picture must have the n-th colour, and it and its name must lie in the n-th place.
fn check(pdf: &[u8], count: usize) -> Vec<String> {
    let all = objects(pdf);
    let dicts: Vec<String> = all.values().map(|o| parts(o).0).collect();
    let tree = dicts.iter().find(|d| d.contains("/Type /Pages")).expect("the page tree");
    let pages: Vec<usize> = after(tree, "/Kids").chunks(3).take_while(|c| c.len() == 3 && c[2] == "R").map(|c| c[0].parse().unwrap()).collect();
    assert_eq!(reference(tree, "/Count "), count.div_ceil(9));
    assert_eq!(pages.len(), count.div_ceil(9));
    assert_eq!(dicts.iter().filter(|d| d.contains("/Type /Page") && !d.contains("/Type /Pages")).count(), pages.len());
    let table = text_table(&all);
    let (mut names, mut used) = (vec![], vec![]);
    let inside = |p: [f32; 4], x: f32, y: f32, w: f32, h: f32| {
        // The page counts from its bottom, the places from its top.
        let top = PAGE[1] - y - h;
        x >= p[0] - 0.01 && top >= p[1] - 0.01 && x + w <= p[0] + p[2] + 0.01 && top + h <= p[1] + p[3] + 0.01
    };
    let places = places(count);
    for page in &pages {
        let page = parts(all[page]).0;
        let (_, content) = parts(all[&reference(&page, "/Contents ")]);
        let (mut words, mut cm, mut at) = (Vec::<String>::new(), [0.0_f32; 6], [0.0_f32; 2]);
        for token in tokens(content) {
            match token {
                Token::Text(t) => {
                    let place = &places[names.len() - 1];
                    assert!(inside(place.caption, at[0], at[1], 0.0, 0.0), "name {} at {at:?}", names.len() - 1);
                    let name: String = t.chunks(2).map(|g| table[&u16::from_be_bytes([g[0], g[1]])]).collect();
                    *names.last_mut().unwrap() = name;
                }
                Token::Word(w) => match w.as_str() {
                    "cm" => cm = std::array::from_fn(|i| words[words.len() - 6 + i].parse::<f32>().unwrap()),
                    "Td" => at = std::array::from_fn(|i| words[words.len() - 2 + i].parse::<f32>().unwrap()),
                    "Do" => {
                        let n = names.len();
                        assert!(inside(places[n].picture, cm[4], cm[5], cm[0], cm[3]), "picture {n} at {cm:?}");
                        let picture = reference(&page, &format!("{} ", words.last().unwrap()));
                        assert!(!used.contains(&picture), "a picture drawn twice");
                        used.push(picture);
                        let (dict, data) = parts(all[&picture]);
                        assert!(dict.contains("/Subtype /Image"));
                        let drawn: RgbImage = image::load_from_memory(data).unwrap().to_rgb8();
                        let Rgb(middle) = *drawn.get_pixel(drawn.width() / 2, drawn.height() / 2);
                        assert!(middle.iter().zip(colour(n)).all(|(a, b)| a.abs_diff(b) < 12), "picture {n} is {middle:?}");
                        names.push(String::new());
                    }
                    _ => words.push(w),
                },
            }
        }
    }
    assert_eq!(names.len(), count);
    assert_eq!(dicts.iter().filter(|d| d.contains("/Subtype /Image")).count(), count);
    names
}

#[test]
fn the_pdf_has_every_photo_once_and_in_order() {
    for count in [1, 9, 10, 19] {
        let names: Vec<String> = (0..count).map(|n| format!("IMG_{n:04}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(check(&sheet(&names), count), names);
    }
}

#[test]
fn names_stand_below_their_photos() {
    let long: String = ('a'..='z').cycle().take(80).collect();
    let names = ["a (1)", "b)", "(c", r"d\e", "São João", &long, "twice", "twice"];
    let read = check(&sheet(&names), names.len());
    let mut wanted: Vec<String> = names.map(String::from).to_vec();
    wanted[5] = letters().cut(&long, 272.);
    assert_eq!(read, wanted);
}

/// The window writes the names where `line` says, so the PDF has to have them there.
#[test]
fn a_name_is_placed_once() {
    let long: String = ('a'..='z').cycle().take(80).collect();
    let names = ["a", "IMG_0412", "b c", "São João", &long, "d", "e", "f", "g"];
    let pdf = sheet(&names);
    let all = objects(&pdf);
    let table = text_table(&all);
    let content = all.values().find(|o| find(o, " Do\n").is_some()).expect("the page's content");
    let (mut written, mut words) = (vec![], Vec::<String>::new());
    let mut at = [0.0_f32; 2];
    for token in tokens(parts(content).1) {
        match token {
            Token::Text(t) => written.push((t.chunks(2).map(|g| table[&u16::from_be_bytes([g[0], g[1]])]).collect::<String>(), at)),
            Token::Word(w) if w == "Td" => at = std::array::from_fn(|i| words[words.len() - 2 + i].parse().unwrap()),
            Token::Word(w) => words.push(w),
        }
    }
    assert_eq!(written.len(), names.len());
    let letters = letters();
    for (n, (name, (text, [x, y]))) in names.iter().zip(written).enumerate() {
        let (line, start) = letters.line(n, name);
        assert_eq!(line, text);
        assert!((start[0] - x).abs() < 0.01 && (PAGE[1] - start[1] - y).abs() < 0.01, "{n}: {start:?} for {x} {y}");
    }
}

/// The photos and the names on the page, against the places measured on the owner's own contact
/// sheet, which count from the page's bottom. A 3:2 photo keeps its true proportions.
#[test]
fn the_page_is_the_owners() {
    let mut s = Sheet::new(letters(), 9).unwrap();
    for n in 0..9 { s.add("", if n % 2 == 0 { [1200, 800] } else { [800, 1200] }, &jpeg(n)) }
    let pdf = s.finish().unwrap();
    let all = objects(&pdf);
    let (mut photos, mut names) = (vec![], vec![]);
    let content = all.values().find(|o| find(o, " Do\n").is_some()).expect("the page's content");
    let words: Vec<String> = tokens(parts(content).1).into_iter().filter_map(|t| match t { Token::Word(w) => Some(w), Token::Text(_) => None }).collect();
    let numbers = |end: usize, n: usize| words[end - n..end].iter().map(|w| w.parse::<f32>().unwrap()).collect::<Vec<_>>();
    for (i, word) in words.iter().enumerate() {
        match word.as_str() { "cm" => photos.push(numbers(i, 6)), "Td" => names.push(numbers(i, 2)), _ => {} }
    }
    assert_eq!((photos.len(), names.len()), (9, 9));
    let close = |a: f32, b: f32| assert!((a - b).abs() < 0.1, "{a} for {b}");
    for (n, column, row) in [(0, 0.0, 0.0), (4, 1.0, 1.0), (8, 2.0, 2.0), (1, 1.0, 0.0), (3, 0.0, 1.0)] {
        let lower = 595.0 - 6.0 - (row + 1.0) * 196.333;
        let middle = (column + 0.5) * 280.667;
        let wide = if n % 2 == 0 { 248.61 } else { 110.49 };
        let [w, _, _, h, x, y] = photos[n][..] else { panic!() };
        for (a, b) in [(w, wide), (h, 165.74), (x, middle - wide / 2.0), (y, lower + 30.59)] { close(a, b) }
        // A name with no letters starts in the exact middle.
        close(names[n][0], middle);
        close(names[n][1], lower + 9.33);
    }
}

#[test]
fn nothing_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join("Contact sheet.pdf");
    std::fs::write(&old, "old").unwrap();
    let new = save(b"new", folder.path()).unwrap();
    assert_eq!(new, folder.path().join("Contact sheet 2.pdf"));
    assert_eq!((std::fs::read(&old).unwrap(), std::fs::read(&new).unwrap()), (b"old".to_vec(), b"new".to_vec()));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2, "a hidden file is left");
    assert!(save(b"new", &folder.path().join("not there")).is_err());
}

// Making one from files.

/// A photo of one colour, with a date of its own: files written one after the other can have the same.
fn photo(folder: &Path, name: &str, n: usize, size: u32) -> PathBuf {
    let path = folder.join(name);
    let [r, g, b] = colour(n);
    RgbaImage::from_pixel(size * 3, size * 2, Rgba([r, g, b, 255])).save(&path).unwrap();
    date(&path, n);
    path
}
fn date(path: &Path, n: usize) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + n as u64 * 100)).unwrap();
}
fn wanted(folder: &Path, photos: Vec<PathBuf>) -> Wanted { Wanted { photos, folder: folder.into(), letters: letters(), workers: 4, memory: u64::MAX } }
fn made(w: Wanted) -> (Result<Made, String>, usize) {
    let count = AtomicUsize::new(0);
    let made = make(w, |_| 0, &count, &AtomicBool::new(false));
    (made, count.into_inner())
}
/// The pictures in the PDF, in the order they went in.
fn pictures(pdf: &[u8]) -> Vec<RgbImage> {
    objects(pdf).values().map(|o| parts(o)).filter(|(d, _)| d.contains("/Subtype /Image")).map(|(_, data)| image::load_from_memory(data).unwrap().to_rgb8()).collect()
}

#[test]
fn photos_come_in_order_whoever_is_first() {
    let folder = tempfile::tempdir().unwrap();
    let photos: Vec<PathBuf> = (0..19).map(|n| photo(folder.path(), &format!("IMG_{n:04}.png"), n, if n == 0 { 700 } else { 12 })).collect();
    let (made, count) = made(wanted(folder.path(), photos));
    let made = made.unwrap();
    assert_eq!((made.photos, made.left_out.len(), count), (19, 0, 19));
    assert_eq!(check(&made.pdf, 19), (0..19).map(|n| format!("IMG_{n:04}")).collect::<Vec<_>>());
    // Nothing is saved, and the hidden file that tried the folder is gone.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 19);
}

/// A JPEG whose own data is nonsense, with a good small picture in its EXIF part.
fn only_its_thumbnail_is_good() -> Vec<u8> {
    let small = jpeg(3);
    // A TIFF: a first list with nothing in it, then a second one that says where the small picture is.
    let mut tiff = b"II*\0\x08\0\0\0\0\0\x0e\0\0\0\x02\0".to_vec();
    for (tag, value) in [(0x201u16, 44u32), (0x202, small.len() as u32)] {
        tiff.extend(tag.to_le_bytes().into_iter().chain(4u16.to_le_bytes()).chain(1u32.to_le_bytes()).chain(value.to_le_bytes()));
    }
    tiff.extend([0; 4]);
    assert_eq!(tiff.len(), 44);
    tiff.extend(small);
    let mut all = with_exif(b"\xff\xd8", &tiff);
    all.extend(b"not a picture at all ".repeat(50));
    all.extend(b"\xff\xd9");
    all
}
/// The JPEG with this TIFF as its EXIF part, right at its start.
fn with_exif(jpeg: &[u8], tiff: &[u8]) -> Vec<u8> {
    let mut all = vec![0xff, 0xd8, 0xff, 0xe1];
    all.extend((tiff.len() as u16 + 8).to_be_bytes());
    all.extend(b"Exif\0\0");
    all.extend(tiff);
    all.extend(&jpeg[2..]);
    all
}

#[test]
fn what_cannot_be_shown_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let good = |n: usize| photo(d, &format!("good {n}.png"), n, 12);
    std::fs::write(d.join("text.jpg"), "only some words").unwrap();
    std::fs::write(d.join("thumbnail.jpg"), only_its_thumbnail_is_good()).unwrap();
    let photos = vec![good(0), d.join("text.jpg"), good(1), d.join("missing.png"), d.join("thumbnail.jpg"), good(2)];
    let (made, count) = made(wanted(d, photos));
    let made = made.unwrap();
    assert_eq!(made.left_out, [d.join("text.jpg"), d.join("missing.png"), d.join("thumbnail.jpg")]);
    assert_eq!((made.photos, count), (3, 6));
    assert_eq!(check(&made.pdf, 3), ["good 0", "good 1", "good 2"]);
}

#[test]
fn each_photo_looks_as_it_should() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    // Red on the left and blue on the right, to be turned a quarter to the right.
    let halves = RgbImage::from_fn(64, 32, |x, _| if x < 32 { Rgb([220, 20, 20]) } else { Rgb([20, 20, 220]) });
    let mut plain = vec![];
    halves.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 95)).unwrap();
    std::fs::write(d.join("turned.jpg"), with_exif(&plain, b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0")).unwrap();
    RgbaImage::from_pixel(30, 20, Rgba([200, 0, 0, 0])).save(d.join("clear.png")).unwrap();
    let made = made(wanted(d, vec![d.join("turned.jpg"), d.join("clear.png")])).0.unwrap();
    let all = pictures(&made.pdf);
    assert_eq!(all.len(), 2);
    let (turned, clear) = (&all[0], &all[1]);
    assert_eq!(turned.dimensions(), (389, 778));
    let (top, bottom) = (turned.get_pixel(190, 100).0, turned.get_pixel(190, 680).0);
    assert!(top[0] > 180 && top[2] < 60 && bottom[2] > 180 && bottom[0] < 60, "{top:?} {bottom:?}");
    assert!(clear.pixels().all(|p| p.0.iter().all(|c| *c > 250)), "see-through parts are white");
}

#[test]
fn a_photo_that_changes_ends_it() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let photos: Vec<PathBuf> = (0..5).map(|n| photo(d, &format!("{n}.png"), n, 12)).collect();
    let needs = |p: &Path| {
        if p == d.join("4.png") {
            for (from, to) in [("0.png", "aside"), ("1.png", "0.png"), ("aside", "1.png")] { std::fs::rename(d.join(from), d.join(to)).unwrap() }
        }
        0
    };
    let why = make(wanted(d, photos.clone()), needs, &AtomicUsize::new(0), &AtomicBool::new(false)).err().expect("no PDF");
    assert!(why.contains("0.png") && why.contains("changed while"), "{why}");
}

#[test]
fn stop_ends_it() {
    let folder = tempfile::tempdir().unwrap();
    let photos: Vec<PathBuf> = (0..40).map(|n| photo(folder.path(), &format!("{n}.png"), n, 12)).collect();
    let (count, stop, asked) = (AtomicUsize::new(0), AtomicBool::new(false), AtomicUsize::new(0));
    let needs = |_: &Path| {
        if asked.fetch_add(1, SeqCst) == 4 { stop.store(true, SeqCst) }
        1
    };
    // One at a time fits, so the other workers wait for their turn.
    let why = make(Wanted { memory: 1, ..wanted(folder.path(), photos) }, needs, &count, &stop).err().expect("no PDF");
    assert!(why.starts_with("Stopped"), "{why}");
    assert!(count.load(SeqCst) < 40, "{count:?}");
}

#[test]
fn the_profile_is_one_pdf_knows() {
    let pdf = sheet(&["a"]);
    let all = objects(&pdf);
    let profile = all.values().map(|o| parts(o).1).find(|s| s.get(36..40) == Some(b"acsp")).expect("a colour profile");
    let version = u32::from_be_bytes(profile[8..12].try_into().unwrap());
    assert!(version <= 0x0420_0000, "ICC version {version:08x}");
    // The table of tags and what it points to are those of sRGB, without the tag for version 4.4.
    let mut srgb = moxcms::ColorProfile::new_srgb();
    srgb.cicp = None;
    assert_eq!(profile[128..], srgb.encode().unwrap()[128..]);
}

#[test]
fn the_pdfs_room_comes_off_before_decoding_gets_its_half() {
    const GB: u64 = 1_000_000_000;
    // 160,000 bytes a photo and one MiB.
    let room = 10_000 * 160_000 + (1 << 20);
    assert_eq!(for_decoding(4 * GB, Some(4 * GB), 10_000), (4 * GB - room) / 2);
    // Its share, if that is less, or if what is free isn't known.
    assert_eq!(for_decoding(GB / 4, Some(4 * GB), 10_000), GB / 4);
    assert_eq!(for_decoding(GB, None, 10_000), GB);
    // With less free than the PDF needs there is nothing to give.
    assert_eq!(for_decoding(GB, Some(GB), 10_000), 0);
}

include!("common/jpg_inside.rs");

const INSIDE: [u8; 3] = [200, 40, 40];
const OWN: [u8; 3] = [30, 160, 60];
/// A JPG of one colour with a picture of another behind it.
fn two_colours(path: &Path) {
    std::fs::write(path, with_inside(&plain(1200, 800, OWN), &[(0x01_0002, &plain(900, 600, INSIDE))]).0).unwrap();
}
fn is(img: &RgbImage, colour: [u8; 3]) -> bool { img.pixels().all(|p| p.0.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 6)) }

#[test]
fn stars_and_turns_keep_it() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.jpg");
    two_colours(&path);
    bridgecraft_core::meta::write(&path, &Change { rating: Some(4), ..Change::default() }).unwrap();
    bridgecraft_core::meta::turn::turn(&path, true).unwrap();
    let Ours::Done(Some(img)) = shown(&path) else { panic!("not shown") };
    assert_eq!(img.dimensions(), (519, 778), "turned");
    let img = image::DynamicImage::from(img).to_rgb8();
    assert!(is(&img, INSIDE), "{:?}", img[(10, 10)]);
    assert_eq!(bridgecraft_core::meta::read(&path).unwrap().rating, 4);
}

#[test]
fn the_sheet_takes_the_picture_inside() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    two_colours(&d.join("with.jpg"));
    std::fs::write(d.join("without.jpg"), plain(1200, 800, OWN)).unwrap();
    let made = made(wanted(d, vec![d.join("with.jpg"), d.join("without.jpg")])).0.unwrap();
    let all = pictures(&made.pdf);
    assert_eq!(all.len(), 2);
    assert!(is(&all[0], INSIDE), "{:?}", all[0][(10, 10)]);
    assert!(is(&all[1], OWN), "{:?}", all[1][(10, 10)]);
}
