//! The finished pictures that cameras put inside their RAW files, for the screen on the
//! back, and behind their JPGs. Reading one takes a small part of the time that developing
//! or decoding the photo does.
//!
//! Most RAW formats are TIFF files (specification 6.0, section 2; DNG 1.7 for the previews).
//! Where a picture is comes from the file, so nothing here is believed before it is checked.
use crate::{files, meta};
use crate::pictures::{jpeg_could_hold, space_of, Opened};
use image::{codecs::jpeg::JpegDecoder, metadata::Orientation, DynamicImage, ImageDecoder};
use std::collections::HashSet;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

/// The files have fewer than ten directories. A damaged one could lead around for ever.
const MOST_DIRECTORIES: usize = 32;
const MOST_ENTRIES: usize = 1000;
const MOST_BYTES: u32 = 64 << 20;
const MOST_PIXELS: u64 = 200_000_000;
/// A camera lists a few pictures behind a JPG.
const MOST_LISTED: u32 = 32;

struct Found { at: u64, len: u32, size: [u32; 2] }

/// The smallest picture inside that is at least this large, the right way up.
pub fn preview(path: &Path, side: u32) -> Option<Opened> {
    let mut r = BufReader::new(files::open(path).ok()?);
    let (all, up) = pictures(&mut r)?;
    let best = all.into_iter().filter(|f| f.size[0].max(f.size[1]) >= side).min_by_key(|f| f.size[0] as u64 * f.size[1] as u64)?;
    let (own, mut o) = decoded(contents(&mut r, &best)?)?;
    o.img.apply_orientation(up.and_then(Orientation::from_exif).unwrap_or(own));
    Some(o)
}

fn contents(r: &mut (impl Read + Seek), found: &Found) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(found.at)).ok()?;
    let mut b = vec![];
    r.take(found.len as u64).read_to_end(&mut b).ok()?;
    Some(b)
}

/// Whether the end mark is where the picture ends. Some cameras fill up with zeros after it.
fn ends_as_a_jpeg(b: &[u8]) -> bool { b.iter().rposition(|x| *x != 0).is_some_and(|last| b[..=last].ends_with(&[0xFF, 0xD9])) }

/// The picture, as it lies in the file, and which way up it says that it goes itself.
fn decoded(b: Vec<u8>) -> Option<(Orientation, Opened)> {
    let mut d = JpegDecoder::new(Cursor::new(b)).ok()?;
    let own = d.orientation().ok()?;
    let space = space_of(&mut d);
    Some((own, Opened { img: DynamicImage::from_decoder(d).ok()?, space }))
}

/// The smallest picture that the camera put behind a JPG and that is at least this large, as the photo
/// itself is turned. None in any doubt: then the photo has to be decoded.
pub fn of_jpg(path: &Path, side: u32) -> Option<Opened> {
    let mut file = meta::Opened::at(path);
    let head = file.header().ok()?;
    // The head is enough to say how large the photo is, which way up and in which colours.
    let mut photo = JpegDecoder::new(Cursor::new(head)).ok()?;
    let size: [u32; 2] = photo.dimensions().into();
    let turn = photo.orientation().ok()?;
    let space = space_of(&mut photo);
    let list = listed(head)?;
    let mut r = BufReader::new(files::open(path).ok()?);
    let in_file = r.get_ref().metadata().ok()?.len();
    if !jpeg_could_hold(in_file, size.into()) { return None }
    // One that reaches past the end was cut off: our decoder would fill it with gray.
    let whole = list.into_iter().filter(|(at, len)| at.checked_add(*len).is_some_and(|end| end as u64 <= in_file));
    let found = whole.filter_map(|(at, len)| looked_at(&mut r, at, len));
    // No camera puts a larger one behind its photo, and the memory bound counts the photo alone.
    let fits = |f: &[u32; 2]| f[0] <= size[0] && f[1] <= size[1];
    let best = found.filter(|f| f.size[0].max(f.size[1]) >= side && fits(&f.size) && same_shape(f.size, size)).min_by_key(|f| f.size[0] as u64 * f.size[1] as u64)?;
    let picture = contents(&mut r, &best)?;
    // A length that stops short of the end would leave the bottom gray.
    if !ends_as_a_jpeg(&picture) { return None }
    let (_, mut o) = decoded(picture)?;
    if o.space != space { return None }
    o.img = cut_to_shape(o.img, size);
    o.img.apply_orientation(turn);
    Some(o)
}

/// Where the large thumbnails are that the list behind a JPG names: the place in the file and the length.
fn listed(head: &[u8]) -> Option<Vec<(u32, u32)>> {
    let range = meta::jpeg_mpf(head).ok()??;
    // The places in the list count from where its TIFF begins.
    let start = u32::try_from(range.start).ok()?;
    let b = &head[range];
    let big = match b.get(..4)? { b"MM\0*" => true, b"II*\0" => false, _ => return None };
    let mut r = Cursor::new(b);
    let mut t = Tiff { r: &mut r, big };
    let at = t.long(b.get(4..8)?);
    let d = t.directory(at)?;
    let row = d.of(0xB002)?;
    if row.count % 16 != 0 || row.count / 16 > MOST_LISTED { return None }
    let entries = b.get(row.at as usize..)?.get(..row.count as usize)?;
    Some(entries.as_chunks::<16>().0.iter().filter_map(|e| {
        let [attribute, len, place] = [0, 4, 8].map(|i| t.long(&e[i..]));
        // The lower 24 bits say the kind, the three above them the format, with 0 for JPEG, and the
        // rest are marks. So no depth map, no layer for bright screens and no second view is taken.
        if attribute & 0x07FF_0000 != 0x0001_0000 { return None }
        Some((start.checked_add(place)?, len))
    }).collect())
}

/// Whether both have the same shape, within 1%.
fn same_shape([w, h]: [u32; 2], [of_w, of_h]: [u32; 2]) -> bool { (w as f64 * of_h as f64 / (h as f64 * of_w as f64) - 1.0).abs() <= 0.01 }

/// Cut to that shape, as much on one side as on the other, so that a thin black edge goes as well.
fn cut_to_shape(img: DynamicImage, [of_w, of_h]: [u32; 2]) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let wide = w.min((h as f64 * of_w as f64 / of_h as f64).round() as u32);
    let high = h.min((w as f64 * of_h as f64 / of_w as f64).round() as u32);
    img.crop_imm((w - wide) / 2, (h - high) / 2, wide, high)
}

/// All JPEG pictures that a camera would show, and which way up they go if the file says so.
fn pictures(r: &mut (impl Read + Seek)) -> Option<(Vec<Found>, Option<u8>)> {
    let head: [u8; 8] = bytes(r, 0)?;
    if head == *b"FUJIFILM" {
        let place: [u8; 8] = bytes(r, 84)?;
        let [at, len] = [0, 4].map(|i| u32::from_be_bytes([place[i], place[i + 1], place[i + 2], place[i + 3]]));
        return Some((looked_at(r, at, len).into_iter().collect(), None));
    }
    let big = match &head[..4] { b"MM\0*" => true, b"II*\0" | b"IIRO" | b"IIRS" | b"IIU\0" => false, _ => return None };
    let mut t = Tiff { r, big };
    let mut waiting = vec![t.long(&head[4..])];
    let (mut seen, mut places, mut up) = (HashSet::new(), vec![], None);
    while let Some(at) = waiting.pop() {
        if at == 0 || seen.len() >= MOST_DIRECTORIES || !seen.insert(at) { continue }
        let Some(d) = t.directory(at) else { continue };
        if seen.len() == 1 { up = d.first(274).and_then(|o| u8::try_from(o).ok()) }
        waiting.extend(&d.more);
        waiting.push(d.next);
        places.extend(d.first(513).zip(d.first(514)));
        // Panasonic's own place for it.
        places.extend(d.of(46).map(|e| (e.at, e.count)));
        // Sensor data can be a kind of JPEG as well, but it isn't a picture yet.
        const SENSOR: [u32; 2] = [32803, 34892];
        let is_jpeg = matches!(d.first(259), Some(6 | 7)) && !d.first(262).is_some_and(|p| SENSOR.contains(&p));
        if is_jpeg && d.of(273).is_some_and(|e| e.count == 1) { places.extend(d.first(273).zip(d.first(279))) }
    }
    places.sort_unstable();
    places.dedup();
    Some((places.into_iter().filter_map(|(at, len)| looked_at(t.r, at, len)).collect(), up))
}

/// What is there, if it is a JPEG that a screen can show.
fn looked_at(r: &mut (impl Read + Seek), at: u32, len: u32) -> Option<Found> {
    if !(64..=MOST_BYTES).contains(&len) { return None }
    let start = at as u64;
    if bytes::<2>(r, start)? != [0xFF, 0xD8] { return None }
    let mut p = start + 2;
    while p + 9 < start + len as u64 {
        let m: [u8; 9] = bytes(r, p)?;
        if m[0] != 0xFF { return None }
        if m[1] == 0xFF { p += 1; continue }
        // 0, 1 and 2 are for pictures. 3 is how some cameras keep what the sensor saw.
        if matches!(m[1], 0xC0..=0xC2) {
            let size = [u16::from_be_bytes([m[7], m[8]]) as u32, u16::from_be_bytes([m[5], m[6]]) as u32];
            return (size[0] > 0 && size[1] > 0 && size[0] as u64 * size[1] as u64 <= MOST_PIXELS && jpeg_could_hold(len as u64, size.into())).then_some(Found { at: start, len, size });
        }
        if matches!(m[1], 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD9 | 0xDA) { return None }
        p += 2 + u16::from_be_bytes([m[2], m[3]]).max(2) as u64;
    }
    None
}

fn bytes<const N: usize>(r: &mut (impl Read + Seek), at: u64) -> Option<[u8; N]> {
    let mut b = [0; N];
    r.seek(SeekFrom::Start(at)).ok()?;
    r.read_exact(&mut b).ok()?;
    Some(b)
}

struct Tiff<'a, R> { r: &'a mut R, big: bool }
/// One row of a directory. `at` is its value, or where its values are.
struct Row { tag: u16, count: u32, at: u32 }
struct Directory { rows: Vec<Row>, /** Those inside this one. */ more: Vec<u32>, next: u32 }
impl Directory {
    fn of(&self, tag: u16) -> Option<&Row> { self.rows.iter().find(|r| r.tag == tag) }
    fn first(&self, tag: u16) -> Option<u32> { self.of(tag).map(|r| r.at) }
}

impl<R: Read + Seek> Tiff<'_, R> {
    fn short(&self, b: &[u8]) -> u16 { let v = [b[0], b[1]]; if self.big { u16::from_be_bytes(v) } else { u16::from_le_bytes(v) } }
    fn long(&self, b: &[u8]) -> u32 { let v = [b[0], b[1], b[2], b[3]]; if self.big { u32::from_be_bytes(v) } else { u32::from_le_bytes(v) } }

    fn directory(&mut self, at: u32) -> Option<Directory> {
        let count = bytes::<2>(self.r, at as u64)?;
        let count = self.short(&count) as usize;
        if count > MOST_ENTRIES { return None }
        let mut b = vec![0; count * 12 + 4];
        self.r.read_exact(&mut b).ok()?;
        let rows: Vec<Row> = b[..count * 12].chunks(12).map(|c| {
            let (kind, count) = (self.short(&c[2..]), self.long(&c[4..]));
            Row { tag: self.short(c), count, at: if kind == 3 && count == 1 { self.short(&c[8..]) as u32 } else { self.long(&c[8..]) } }
        }).collect();
        let mut more = vec![];
        if let Some(inside) = rows.iter().find(|r| r.tag == 330) {
            if inside.count == 1 { more.push(inside.at) }
            else { for i in 0..inside.count.min(MOST_DIRECTORIES as u32) as u64 { let b = bytes::<4>(self.r, inside.at as u64 + i * 4)?; more.push(self.long(&b)) } }
        }
        Some(Directory { rows, more, next: self.long(&b[count * 12..]) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pictures::{decode_ourselves, Ours};

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut b = Cursor::new(vec![]);
        image::RgbImage::from_fn(w, h, |x, _| image::Rgb([if x < w / 2 { 220 } else { 20 }, 30, 30])).write_to(&mut b, image::ImageFormat::Jpeg).unwrap();
        b.into_inner()
    }
    /// Directories of rows with one long each, and pictures behind them. The first also leads to the last.
    fn raw(dirs: &[&[(u16, u32)]], pictures: &[&[u8]]) -> Vec<u8> {
        let size = |d: &[(u16, u32)]| 2 + d.len() * 12 + 4;
        let mut at = 8;
        let starts: Vec<usize> = dirs.iter().map(|d| { let s = at; at += size(d); s }).collect();
        let mut places = vec![];
        for p in pictures { places.push(at); at += p.len() }
        let mut out = b"II*\0\x08\0\0\0".to_vec();
        for (n, d) in dirs.iter().enumerate() {
            out.extend((d.len() as u16).to_le_bytes());
            for (tag, v) in *d {
                // 1000 and on stand for where a picture is, 2000 and on for how long it is, 3000 for a directory.
                let v = match *v { 1000..=1009 => places[*v as usize - 1000] as u32, 2000..=2009 => pictures[*v as usize - 2000].len() as u32, 3000..=3009 => starts[*v as usize - 3000] as u32, v => v };
                out.extend([&tag.to_le_bytes()[..], &4u16.to_le_bytes(), &1u32.to_le_bytes(), &v.to_le_bytes()].concat());
            }
            out.extend((if n + 2 < dirs.len() { starts[n + 1] as u32 } else { 0 }).to_le_bytes());
        }
        out.extend(pictures.concat());
        out
    }
    fn shown(b: &[u8], side: u32) -> Option<(u32, u32)> {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.cr2");
        std::fs::write(&p, b).unwrap();
        preview(&p, side).map(|o| (o.img.width(), o.img.height()))
    }

    #[test]
    fn the_smallest_picture_that_is_large_enough_is_used() {
        let (small, middle, large) = (jpeg(160, 120), jpeg(800, 600), jpeg(2000, 1500));
        // The large one in the first directory as a strip, the small one the old way, the middle one inside.
        let b = raw(&[&[(259, 6), (273, 1002), (279, 2002), (330, 3002)], &[(513, 1000), (514, 2000)], &[(513, 1001), (514, 2001)]], &[&small, &middle, &large]);
        assert_eq!([100, 360, 720, 1800, 3000].map(|s| shown(&b, s)), [Some((160, 120)), Some((800, 600)), Some((800, 600)), Some((2000, 1500)), None]);
    }

    #[test]
    fn it_is_the_right_way_up() {
        let p = jpeg(400, 300);
        assert_eq!(shown(&raw(&[&[(274, 6), (513, 1000), (514, 2000)]], &[&p]), 100), Some((300, 400)));
        let mut fuji = b"FUJIFILMCCD-RAW ".to_vec();
        fuji.resize(84, 0);
        fuji.extend([100u32.to_be_bytes(), (p.len() as u32).to_be_bytes()].concat());
        fuji.resize(100, 0);
        fuji.extend(&p);
        assert_eq!(shown(&fuji, 100), Some((400, 300)));
    }

    include!("../tests/common/jpg_inside.rs");

    /// A large thumbnail, as cameras list it.
    const LARGE: u32 = 0x01_0002;
    const GREEN: [u8; 3] = [30, 160, 60];
    const RED: [u8; 3] = [200, 40, 40];
    const BLUE: [u8; 3] = [40, 60, 200];

    fn behind(b: &[u8], side: u32) -> Option<Opened> {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, b).unwrap();
        of_jpg(&p, side)
    }
    fn sized(b: &[u8], side: u32) -> Option<(u32, u32)> { behind(b, side).map(|o| (o.img.width(), o.img.height())) }
    fn near(a: &[u8], b: [u8; 3], most: u8) -> bool { a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= most) }
    fn all_of(o: &Opened, colour: [u8; 3]) -> bool { o.img.to_rgb8().pixels().all(|p| near(&p.0, colour, 6)) }

    #[test]
    fn a_jpg_gives_the_picture_behind_it() {
        let (b, _) = with_inside(&plain(900, 600, GREEN), &[(LARGE, &plain(300, 200, RED)), (LARGE, &plain(600, 400, BLUE))]);
        assert_eq!([200, 500, 700].map(|s| sized(&b, s)), [Some((300, 200)), Some((600, 400)), None]);
        assert!(all_of(&behind(&b, 200).unwrap(), RED) && all_of(&behind(&b, 500).unwrap(), BLUE));
    }

    /// The photo's own header says which way up, whatever the picture inside says.
    #[test]
    fn it_goes_the_way_the_photo_goes() {
        let inside = plain(600, 400, RED);
        for says in [Some(1), Some(6), None] {
            let inside = says.map_or(inside.clone(), |turn| with_exif_saying(&inside, turn, false));
            let (b, _) = with_inside(&with_exif_saying(&plain(900, 600, GREEN), 6, false), &[(LARGE, &inside)]);
            assert_eq!(sized(&b, 500), Some((400, 600)), "the inside one says {says:?}");
        }
    }

    #[test]
    fn other_colours_mean_the_whole_photo() {
        let (photo, inside) = (plain(900, 600, RED), plain(600, 400, RED));
        let adobe = |b: &[u8]| with_exif_saying(b, 1, true);
        let profile = [&b"ICC_PROFILE\0\x01\x01"[..], &moxcms::ColorProfile::new_adobe_rgb().encode().unwrap()].concat();
        let (only_the_photo, _) = with_inside(&adobe(&photo), &[(LARGE, &inside)]);
        assert_eq!(sized(&only_the_photo, 500), None, "the photo says Adobe RGB, the one inside nothing");
        let (with_profile, _) = with_inside(&with_segment(&photo, 0xE2, &profile), &[(LARGE, &inside)]);
        assert_eq!(sized(&with_profile, 500), None, "the photo has a profile, the one inside none");

        let (both, _) = with_inside(&adobe(&photo), &[(LARGE, &adobe(&inside))]);
        assert_eq!(sized(&both, 500), Some((600, 400)), "both say Adobe RGB");
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, &both).unwrap();
        let (Ours::Done(Some(shown)), Ours::Done(Some(whole))) = (crate::sheet::shown(&p), decode_ourselves(&p, crate::sheet::SIDE)) else { panic!("not shown") };
        let (shown, whole) = (shown.get_pixel(100, 100).0, whole.get_pixel(100, 100).0);
        assert!(!near(&whole[..3], RED, 6), "the colours aren't changed at all: {whole:?}");
        assert!(near(&shown[..3], [whole[0], whole[1], whole[2]], 6), "{shown:?} for {whole:?}");
    }

    /// A camera's picture is never larger than its photo, and decoding one could take any amount of memory.
    #[test]
    fn a_larger_picture_than_the_photo_means_the_whole_photo() {
        let (b, _) = with_inside(&plain(600, 400, GREEN), &[(LARGE, &plain(900, 600, RED))]);
        assert_eq!(sized(&b, 500), None);
    }

    #[test]
    fn any_doubt_means_the_whole_photo() {
        let (photo, inside) = (plain(900, 600, GREEN), plain(600, 400, RED));
        let of = |attribute: u32, inside: &[u8]| with_inside(&photo, &[(attribute, inside)]);
        let (good, tiff) = of(LARGE, &inside);
        // The place of the inside picture's entry in the list: attribute, length, place.
        let entry = tiff + 50 + 16;
        let number = |at: usize| u32::from_le_bytes(good[at..at + 4].try_into().unwrap());
        let (len, place) = (number(entry + 4), number(entry + 8));
        let changed = |at: usize, value: u32| { let mut b = good.clone(); b[at..at + 4].copy_from_slice(&value.to_le_bytes()); b };
        let mut taken = vec![];
        let mut refused = |b: Vec<u8>, what: &'static str| if sized(&b, 500).is_some() { taken.push(what) };

        assert_eq!(sized(&good, 500), Some((600, 400)));
        assert_eq!(sized(&of(0x4001_0002, &inside).0, 500), Some((600, 400)), "one that belongs to another carries a mark");
        assert_eq!(sized(&of(0x01_0001, &inside).0, 500), Some((600, 400)), "the smaller of the large thumbnails");

        refused(of(LARGE, &plain(640, 360, RED)).0, "another shape");
        refused(changed(entry + 8, place + 1), "one byte late");
        refused(changed(entry + 8, place - 1), "one byte early");
        refused(changed(entry + 8, 0), "place 0");
        refused(changed(entry + 8, good.len() as u32), "past the end");
        refused(changed(entry + 4, len + 1), "a length past the end");
        refused(good[..good.len() - len as usize / 2].to_vec(), "cut in the middle of the picture inside");
        let mut b = changed(entry + 4, u32::MAX);
        b[entry + 8..entry + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        refused(b, "the largest numbers there are");
        refused(of(0, &inside).0, "of no kind");
        refused(of(0x02_0002, &inside).0, "one of several views");
        refused(of(0x0101_0002, &inside).0, "not a JPEG");
        refused([&photo[..], &inside].concat(), "no list");
        // The number of entries of the row 0xB002, which is the third.
        refused(changed(tiff + 8 + 2 + 2 * 12 + 4, 16 * 60_000), "a list that claims 60,000 pictures");
        assert_eq!(taken, [""; 0], "taken though in doubt");

        // Every cut and every flipped byte, of a tiny one: each is read, and many are decoded.
        let (tiny, _) = with_inside(&plain(90, 60, GREEN), &[(LARGE, &plain(60, 40, RED))]);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        let read = |b: &[u8]| { std::fs::write(&p, b).unwrap(); of_jpg(&p, 50) };
        assert!(read(&tiny).is_some());
        for cut in 0..tiny.len() { assert!(read(&tiny[..cut]).is_none(), "cut at {cut}") }
        let head = tiny.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap() + 14;
        for n in 0..head {
            let mut b = tiny.clone();
            b[n] ^= 0xFF;
            // Much of the head says nothing about the picture inside: then that one is still right.
            if let Some(o) = read(&b) { assert!(all_of(&o, RED), "byte {n} flipped: not the picture inside") }
        }
    }

    /// Our decoder fills what is missing with gray, without an error.
    #[test]
    fn a_length_too_short_means_the_whole_photo() {
        // Not of one colour, or what is missing wouldn't show.
        let inside = image::RgbImage::from_fn(600, 400, |x, y| image::Rgb([200, 40 + ((x * 7 + y * 13) % 5) as u8, 40]));
        let (good, tiff) = with_inside(&plain(900, 600, GREEN), &[(LARGE, &encoded(&inside))]);
        let entry = tiff + 50 + 16;
        let len = u32::from_le_bytes(good[entry + 4..entry + 8].try_into().unwrap());
        let stated = |mut b: Vec<u8>, len: u32| { b[entry + 4..entry + 8].copy_from_slice(&len.to_le_bytes()); sized(&b, 500) };
        let taken: Vec<u32> = [1, len / 10, len / 2].into_iter().filter(|less| stated(good.clone(), len - less).is_some()).collect();
        assert_eq!(taken, [0; 0], "taken though so many bytes short");
        // Some cameras fill up with zeros after the end.
        assert_eq!(stated([&good[..], &[0; 100]].concat(), len + 100), Some((600, 400)), "zeros after the end mark");
    }

    #[test]
    fn a_little_too_high_is_cut() {
        let inside = image::RgbImage::from_fn(300, 202, |_, y| image::Rgb(if y == 0 || y == 201 { [0; 3] } else { RED }));
        let (b, _) = with_inside(&plain(900, 600, GREEN), &[(LARGE, &encoded(&inside))]);
        let o = behind(&b, 300).expect("1% off its shape");
        assert_eq!((o.img.width(), o.img.height()), (300, 200));
        let o = o.img.to_rgb8();
        for y in [0, 199] { assert!(o.get_pixel(150, y).0[0] > 150, "row {y}: {:?}", o.get_pixel(150, y)) }
    }

    #[test]
    fn sensor_data_and_strange_files_give_nothing() {
        let p = jpeg(400, 300);
        let mut sensor = p.clone();
        let at = sensor.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        sensor[at + 1] = 0xC3;
        assert_eq!(shown(&raw(&[&[(259, 6), (273, 1000), (279, 2000)]], &[&sensor]), 100), None);
        assert_eq!(shown(&raw(&[&[(259, 7), (262, 32803), (273, 1000), (279, 2000)]], &[&p]), 100), None);
        // A directory that leads to itself, and one far past the end.
        assert_eq!(shown(&raw(&[&[(330, 3000)]], &[]), 100), None);
        assert_eq!(shown(&raw(&[&[(330, u32::MAX), (513, u32::MAX), (514, 5000)]], &[]), 100), None);
        let b = raw(&[&[(274, 6), (513, 1000), (514, 2000)]], &[&p]);
        for cut in (0..b.len()).step_by(7) { let _ = shown(&b[..cut], 100); }
        for n in 0..b.len().min(400) { let mut b = b.clone(); b[n] ^= 0xFF; let _ = shown(&b, 100); }
    }
}
