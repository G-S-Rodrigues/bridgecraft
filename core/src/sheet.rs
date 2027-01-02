//! The contact sheet: a PDF of the photos, nine to a page, with their names.
use crate::{disk, embedded, entry, fsutil, pictures, tr};
use crate::icons::Session;
use crate::entry::{ext_of, Stamp};
use crate::files;
use crate::in_order::{in_order, Run};
use crate::words::t;
use moxcms::ColorProfile;
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str};
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use subsetter::GlyphRemapper;

/// A4, lying down, in points.
pub const PAGE: [f32; 2] = [842.0, 595.0];
const COLUMNS: usize = 3;
pub const PER_PAGE: usize = 9;
// The layout, measured on a contact sheet that Bridge made for the owner.
const CELL: [f32; 2] = [PAGE[0] / 3.0, 589.0 / 3.0];
/// The room above the first row.
const TOP: f32 = 6.0;
/// The photo's box, at the top of its cell and in its middle across. Below it the name.
const BOX: [f32; 2] = [272.0, 165.74];
/// How far the line the name stands on is above the cell's lower edge.
const BASELINE: f32 = 9.33;

/// Where one photo goes: each is x, y, width and height, from the top left.
pub struct Place { pub page: usize, pub cell: [f32; 4], pub picture: [f32; 4], pub caption: [f32; 4] }

fn place(n: usize) -> Place {
    let [w, h] = CELL;
    let (x, y) = ((n % COLUMNS) as f32 * w, TOP + (n % PER_PAGE / COLUMNS) as f32 * h);
    let [wide, high] = BOX;
    Place { page: n / PER_PAGE, cell: [x, y, w, h], picture: [x + (w - wide) / 2.0, y, wide, high], caption: [x, y + high, w, h - high] }
}

pub fn places(count: usize) -> Vec<Place> { (0..count).map(place).collect() }

/// The photo as large as it fits in the box, in its middle: from the box's top left.
pub fn fitted(photo: [u32; 2], cell: [f32; 2]) -> [f32; 4] {
    let [w, h] = photo.map(|n| n as f32);
    if w == 0.0 || h == 0.0 { return [cell[0] / 2.0, cell[1] / 2.0, 0.0, 0.0] }
    let k = (cell[0] / w).min(cell[1] / h);
    let (w, h) = (w * k, h * k);
    [(cell[0] - w) / 2.0, (cell[1] - h) / 2.0, w, h]
}

/// The size of a name's letters, which is never made smaller.
pub const SIZE: f32 = 16.0;

/// The font the names are written with.
pub struct Letters { font: Vec<u8> }

impl Letters {
    /// None for a damaged one, or one without TrueType outlines or a table of its letters.
    pub fn new(font: Vec<u8>) -> Option<Letters> {
        let read = FontRef::new(&font).ok()?;
        if [b"glyf", b"loca", b"head", b"hhea", b"hmtx", b"maxp", b"cmap"].into_iter().any(|t| read.table_data(Tag::new(t)).is_none()) { return None }
        if read.charmap().map('a').is_none() || read.metrics(Size::unscaled(), LocationRef::default()).units_per_em == 0 { return None }
        Some(Letters { font })
    }

    fn read(&self) -> FontRef<'_> { FontRef::new(&self.font).expect("it was read when it came in") }

    /// The number of the letter in the font. None if it can't be written.
    fn glyph(&self, c: char) -> Option<u16> {
        if right_to_left(c) { return None }
        self.read().charmap().map(c).and_then(|g| u16::try_from(g.to_u32()).ok()).filter(|g| *g != 0)
    }

    /// How far a glyph goes, in thousandths of the letter size.
    fn thousandths(&self, glyph: u16) -> f32 {
        let read = self.read();
        let upem = read.metrics(Size::unscaled(), LocationRef::default()).units_per_em;
        read.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(GlyphId::from(glyph)).unwrap_or(0.0) * 1000.0 / upem as f32
    }

    /// How wide the text is on the page, in points. A letter that can't be written is an empty box.
    fn wide(&self, text: &str) -> f32 { text.chars().map(|c| self.thousandths(self.glyph(c).unwrap_or(0))).sum::<f32>() * SIZE / 1000.0 }

    /// Whether the name has a letter that will be an empty box.
    pub fn lacks(&self, name: &str) -> bool { name.chars().any(|c| !fsutil::unseen(c) && self.glyph(c).is_none()) }

    /// The font itself, for who draws the names elsewhere.
    pub fn font(&self) -> &[u8] { &self.font }

    /// The name below the n-th photo as it is written, and where its line starts: from the page's top left.
    pub fn line(&self, n: usize, name: &str) -> (String, [f32; 2]) {
        let Place { caption, .. } = place(n);
        // Less than the cell, so that two long names side by side don't read as one.
        let name = self.cut(name, CELL[0] - 8.0);
        let start = [caption[0] + (caption[2] - self.wide(&name)) / 2.0, caption[1] + caption[3] - BASELINE];
        (name, start)
    }

    /// The name as it is written: its middle becomes "…" until it is no wider than `wide`.
    /// The end stays, which is what tells files apart.
    pub fn cut(&self, name: &str, wide: f32) -> String {
        let all: Vec<char> = name.chars().filter(|c| !fsutil::unseen(*c)).collect();
        let whole: String = all.iter().collect();
        if self.wide(&whole) <= wide { return whole }
        (0..all.len()).rev().map(|kept| all[..kept.div_ceil(2)].iter().chain(&['…']).chain(&all[all.len() - kept / 2..]).collect::<String>())
            .find(|cut| self.wide(cut) <= wide).unwrap_or_default()
    }
}

/// What a photo is likely to take in the PDF, for which room is asked before anything is decoded.
const FOR_A_PHOTO: usize = 160_000;
const NAMES: Name = Name(b"F");
const FONT_NAME: Name = Name(b"SHEETS+Names");
const ADOBE_IDENTITY: SystemInfo = SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"Identity"), supplement: 0 };

// The objects that every sheet has once.
const CATALOG: Ref = Ref::new(1);
const TREE: Ref = Ref::new(2);
const FONT: Ref = Ref::new(3);
const CID_FONT: Ref = Ref::new(4);
const DESCRIPTOR: Ref = Ref::new(5);
const FONT_FILE: Ref = Ref::new(6);
const TO_UNICODE: Ref = Ref::new(7);
const PROFILE: Ref = Ref::new(8);

/// How much memory reading the photos may take: its share, and no more than half of what is free.
/// The PDF's own room, which is taken already or soon will be, comes off what is free first.
pub fn for_decoding(share: u64, free: Option<u64>, photos: usize) -> u64 { free.map_or(share, |free| share.min(free.saturating_sub(room(photos) as u64) / 2)) }

/// What the PDF of so many photos is likely to take.
fn room(photos: usize) -> usize { photos.saturating_mul(FOR_A_PHOTO).saturating_add(1 << 20) }

/// The PDF as it is made, all of it in memory.
pub struct Sheet {
    letters: Letters,
    pdf: Pdf,
    next: Ref,
    pages: Vec<Ref>,
    /// The page that isn't full yet: each picture, its size and its name.
    page: Vec<(Ref, [u32; 2], String)>,
    glyphs: GlyphRemapper,
    /// The letter each of the new glyphs stands for.
    written: BTreeMap<u16, char>,
}

impl Sheet {
    /// Why not, if there is no room for the PDF of so many photos.
    pub fn new(letters: Letters, photos: usize) -> Result<Sheet, String> {
        let room = room(photos);
        Vec::<u8>::new().try_reserve_exact(room).map_err(|e| e.to_string())?;
        let mut pdf = Pdf::with_capacity(room);
        pdf.catalog(CATALOG).pages(TREE);
        Ok(Sheet { letters, pdf, next: Ref::new(PROFILE.get() + 1), pages: vec![], page: vec![], glyphs: GlyphRemapper::new(), written: BTreeMap::new() })
    }

    /// Takes the next photo, as a JPEG of this size, with the name to write below it.
    pub fn add(&mut self, name: &str, size: [u32; 2], jpeg: &[u8]) {
        let picture = self.next.bump();
        let mut image = self.pdf.image_xobject(picture, jpeg);
        image.filter(Filter::DctDecode);
        image.width(size[0] as i32).height(size[1] as i32).bits_per_component(8);
        image.color_space().icc_based(PROFILE);
        image.finish();
        self.page.push((picture, size, name.into()));
        if self.page.len() == PER_PAGE { self.write_page() }
    }

    fn write_page(&mut self) {
        let (id, content_id) = (self.next.bump(), self.next.bump());
        let photos = std::mem::take(&mut self.page);
        let mut content = Content::new();
        for (n, (_, size, name)) in photos.iter().enumerate() {
            let Place { picture, .. } = place(n);
            let (name, start) = self.letters.line(n, name);
            let [x, y, w, h] = fitted(*size, [picture[2], picture[3]]);
            content.save_state();
            content.transform([w, 0.0, 0.0, h, picture[0] + x, PAGE[1] - picture[1] - y - h]);
            content.x_object(Name(format!("P{n}").as_bytes()));
            content.restore_state();
            let glyphs: Vec<u8> = name.chars().flat_map(|c| self.glyph(c).to_be_bytes()).collect();
            content.begin_text();
            content.set_font(NAMES, SIZE);
            content.next_line(start[0], PAGE[1] - start[1]);
            content.show(Str(&glyphs));
            content.end_text();
        }
        let mut page = self.pdf.page(id);
        page.media_box(Rect::new(0.0, 0.0, PAGE[0], PAGE[1])).parent(TREE).contents(content_id);
        let mut resources = page.resources();
        let mut pictures = resources.x_objects();
        for (n, (picture, ..)) in photos.iter().enumerate() { pictures.pair(Name(format!("P{n}").as_bytes()), *picture); }
        pictures.finish();
        resources.fonts().pair(NAMES, FONT);
        resources.finish();
        page.finish();
        self.pdf.stream(content_id, &content.finish());
        self.pages.push(id);
    }

    /// The glyph's number in the part of the font that goes into the PDF. 0 is the empty box.
    fn glyph(&mut self, c: char) -> u16 {
        let Some(old) = self.letters.glyph(c) else { return 0 };
        let new = self.glyphs.remap(old);
        self.written.entry(new).or_insert(c);
        new
    }

    /// The last page, the font and the colour profile: the whole file.
    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        if !self.page.is_empty() { self.write_page() }
        self.write_font()?;
        // moxcms writes it as version 4.4 and has no way to set that. PDF 1.7 knows up to 4.2, so the
        // header's four bytes for it are written over. Without `cicp`, which came in 4.4, nothing in
        // the profile is newer than 4.0.
        let mut srgb = ColorProfile::new_srgb();
        srgb.cicp = None;
        let mut srgb = srgb.encode().map_err(|e| e.to_string())?;
        srgb[8..12].copy_from_slice(&[4, 0x20, 0, 0]);
        let mut profile = self.pdf.icc_profile(PROFILE, &srgb);
        profile.n(3);
        profile.alternate().srgb();
        profile.finish();
        self.pdf.pages(TREE).count(self.pages.len() as i32).kids(self.pages.iter().copied());
        Ok(self.pdf.finish())
    }

    /// Only the glyphs that are used, numbered anew, which takes the font's table of letters out.
    /// So the text holds glyph numbers, and the PDF has its own way from them back to letters.
    fn write_font(&mut self) -> Result<(), String> {
        let part = subsetter::subset(&self.letters.font, 0, &self.glyphs).map_err(|_| t("the font for the names can't be read").to_string())?;
        let mut font = self.pdf.type0_font(FONT);
        font.base_font(FONT_NAME).encoding_predefined(Name(b"Identity-H")).descendant_font(CID_FONT).to_unicode(TO_UNICODE);
        font.finish();
        let mut cid = self.pdf.cid_font(CID_FONT);
        cid.subtype(CidFontType::Type2).base_font(FONT_NAME).system_info(ADOBE_IDENTITY).font_descriptor(DESCRIPTOR).cid_to_gid_map_predefined(Name(b"Identity"));
        cid.widths().consecutive(0, self.glyphs.remapped_gids().map(|old| self.letters.thousandths(old)));
        cid.finish();
        let read = self.letters.read();
        let m = read.metrics(Size::unscaled(), LocationRef::default());
        let k = 1000.0 / m.units_per_em as f32;
        let b = m.bounds.unwrap_or_default();
        let mut descriptor = self.pdf.font_descriptor(DESCRIPTOR);
        descriptor.name(FONT_NAME).flags(FontFlags::SYMBOLIC).bbox(Rect::new(b.x_min * k, b.y_min * k, b.x_max * k, b.y_max * k)).italic_angle(m.italic_angle);
        descriptor.ascent(m.ascent * k).descent(m.descent * k).cap_height(m.cap_height.unwrap_or(m.ascent) * k).stem_v(80.0).font_file2(FONT_FILE);
        descriptor.finish();
        self.pdf.stream(FONT_FILE, &part).pair(Name(b"Length1"), part.len() as i32);
        let mut back = UnicodeCmap::<u16>::new(Name(b"Custom"), ADOBE_IDENTITY);
        for (&glyph, &c) in &self.written { back.pair(glyph, c) }
        self.pdf.cmap(TO_UNICODE, &back.finish()).name(Name(b"Custom")).system_info(ADOBE_IDENTITY);
        Ok(())
    }
}

/// The longest side a photo is read at: 200 dpi across its box.
pub const SIDE: u32 = 778;
const QUALITY: u8 = 80;

/// What a contact sheet is made of.
pub struct Wanted { pub photos: Vec<PathBuf>, pub folder: PathBuf, pub letters: Letters, pub workers: usize, pub memory: u64 }
/// The whole PDF, how many photos are in it, those that couldn't be shown, and how each was before.
pub struct Made { pub pdf: Vec<u8>, pub photos: usize, pub left_out: Vec<PathBuf>, pub was: Vec<Before> }
/// A photo and its file as it was before it was read. None for one that is never read.
pub type Before = (PathBuf, Option<Stamp>);

/// Why the sheet mustn't be saved, if a photo isn't as it was: asked right before it is.
pub fn unchanged(was: &[Before]) -> Result<(), String> {
    let Some((path, _)) = was.iter().find(|(p, was)| was.is_some() && entry::stamp(p) != *was) else { return Ok(()) };
    let name = fsutil::shown(&path.file_name().unwrap_or_default().to_string_lossy());
    Err(tr!("{name} changed while the contact sheet was made. Nothing was saved. Try again.", name))
}

/// Reads every photo from its file and puts them into a PDF, in order. Nothing is saved: the folder
/// is only tried, before the long part. `needs` says how much memory reading a photo takes.
pub fn make(w: Wanted, needs: impl Fn(&Path) -> u64 + Sync, count: &AtomicUsize, stop: &AtomicBool) -> Result<Made, String> {
    let no = |why: String| tr!("No contact sheet was saved: {why}", why);
    try_folder(&w.folder).map_err(|e| no(e.to_string()))?;
    let Wanted { photos, letters, workers, memory, .. } = w;
    // None for one that is missing or online only, which is then never read.
    let was: Vec<_> = photos.iter().map(|p| entry::stamp(p).filter(|_| !files::is_online_only(p))).collect();
    let mut sheet = Sheet::new(letters, photos.len()).map_err(no)?;
    let (mut taken, mut left_out) = (0, vec![]);
    let run = Run { all: photos.len(), workers, memory, count, stop };
    let whole = in_order(run, |n| needs(&photos[n]), Session::start,
        |session, n| was[n].and_then(|_| picture(session, &photos[n])),
        |n, made| {
            match made.flatten() {
                Some((size, jpeg)) => {
                    sheet.add(&photos[n].file_stem().unwrap_or_default().to_string_lossy(), size, &jpeg);
                    taken += 1;
                }
                None => left_out.push(photos[n].clone()),
            }
            ControlFlow::Continue(())
        });
    if !whole || stop.load(SeqCst) { return Err(t("Stopped. No contact sheet was saved").into()) }
    // One look at the end also finds names that were swapped halfway.
    let was: Vec<Before> = photos.into_iter().zip(was).collect();
    unchanged(&was)?;
    Ok(Made { pdf: sheet.finish().map_err(no)?, photos: taken, left_out, was })
}

fn try_folder(folder: &Path) -> io::Result<()> {
    let tmp = fsutil::temp_beside(&folder.join("Contact sheet.pdf"));
    let done = fsutil::replace(&tmp, &[]);
    let _ = disk::remove_file(&tmp);
    done
}

/// The photo as the sheet shows it, at most `SIDE` long: for the PDF, and for the preview of it.
pub fn shown(path: &Path) -> pictures::Ours {
    let jpg = matches!(ext_of(path).as_str(), "jpg" | "jpeg");
    // The picture that the camera put behind a JPG, where there can be no doubt about it.
    if let Some(o) = jpg.then(|| embedded::of_jpg(path, SIDE)).flatten() { return pictures::Ours::Done(Some(pictures::finished(o, SIDE))) }
    match pictures::decode_ourselves(path, SIDE) {
        // Windows may answer for a JPG with the small picture inside it, which must never be exported.
        pictures::Ours::AskSystem if jpg => pictures::Ours::Done(None),
        other => other,
    }
}

/// The photo as a JPEG and its size in pixels. None if it can't be shown.
fn picture(session: &Session, path: &Path) -> Option<([u32; 2], Vec<u8>)> {
    let img = match shown(path) {
        pictures::Ours::Done(img) => img?,
        pictures::Ours::AskSystem => pictures::decode_by_system(session, path, SIDE)?,
    };
    Some(([img.width(), img.height()], pictures::flat_jpeg(&img, QUALITY).ok()?))
}

/// Saves it as "Contact sheet.pdf", or with a number if that name is taken. Nothing is ever replaced.
pub fn save(pdf: &[u8], folder: &Path) -> io::Result<PathBuf> {
    loop {
        let to = fsutil::free_name(folder, OsStr::new("Contact sheet.pdf"));
        let tmp = fsutil::temp_beside(&to);
        let done = fsutil::replace(&tmp, pdf).and_then(|_| fsutil::rename_new(&tmp, &to));
        let Err(e) = done else { return Ok(to) };
        let _ = disk::remove_file(&tmp);
        // Another program took the name in the meantime.
        if e.kind() != io::ErrorKind::AlreadyExists { return Err(e) }
    }
}

/// Hebrew, Arabic and the other scripts that read from the right.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool { a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3] }

    const OURS: &[u8] = include_bytes!("../../app/assets/FamiljenGrotesk.ttf");

    #[test]
    fn a_long_name_loses_its_middle() {
        let l = Letters::new(OURS.to_vec()).unwrap();
        let long: String = ('a'..='z').cycle().take(80).collect();
        let cut = l.cut(&long, 272.);
        assert!(l.wide(&cut) <= 272. && l.wide(&cut) > 240., "{cut}");
        let (head, tail) = cut.split_once('…').unwrap();
        assert!(head.len() > 3 && tail.len() > 3 && long.starts_with(head) && long.ends_with(tail) && !tail.contains('…'), "{cut}");
        assert_eq!(l.cut("IMG_0412", 272.), "IMG_0412");
        assert_eq!(l.cut("", 272.), "");
        assert_eq!(l.cut("IMG\u{200b}_1\n", 272.), "IMG_1");
    }

    #[test]
    fn names_the_font_cannot_write() {
        let l = Letters::new(OURS.to_vec()).unwrap();
        for name in ["IMG_0412", "São João", "Žižka", "a\u{200f}b"] { assert!(!l.lacks(name), "{name}") }
        for name in ["写真", "😀", "תמונה"] { assert!(l.lacks(name), "{name}") }
        // Arial has Hebrew, and without a library for it such a name would read backwards.
        for c in ['ת', 'م', '\u{fb1d}', '\u{fe8d}', '\u{10900}', '\u{1e900}'] { assert!(right_to_left(c), "{c:?}") }
        for c in ['a', 'Ž', 'α', 'я', '写', '…'] { assert!(!right_to_left(c), "{c:?}") }
    }

    #[test]
    fn a_damaged_font_is_no_font() {
        for font in [&[][..], &OURS[..100], &OURS[..1000], &b"not a font at all, only some words".repeat(100)] {
            assert!(Letters::new(font.to_vec()).is_none(), "{}", font.len());
        }
    }

    #[test]
    fn nine_photos_fill_a_page() {
        assert!(places(0).is_empty());
        for (count, last) in [(1, 0), (9, 0), (10, 1), (412, 45)] {
            let all = places(count);
            assert_eq!(all.len(), count);
            assert_eq!(all[count - 1].page, last, "{count}");
        }
        let all = places(10);
        assert!(all[1].cell[0] > all[0].cell[0] && all[1].cell[1] == all[0].cell[1]);
        assert!(all[3].cell[1] > all[0].cell[1] && all[3].cell[0] == all[0].cell[0]);
        for (i, a) in all[..9].iter().enumerate() {
            let [x, y, w, h] = a.cell;
            assert!(x >= 0. && y >= 0. && x + w <= PAGE[0] && y + h <= PAGE[1]);
            assert!(all[..i].iter().all(|b| !overlap(a.cell, b.cell)));
            assert_eq!((a.picture[2], a.picture[3]), (272., 165.74));
            assert_eq!(a.caption[1], a.picture[1] + a.picture[3]);
        }
    }

    /// The first, a middle and the last cell, measured on the owner's own contact sheet.
    #[test]
    fn the_places_are_those_of_the_owners_sheet() {
        let close = |a: &[f32], b: &[f32]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1), "{a:?} for {b:?}");
        let all = places(9);
        for (n, x, y) in [(0, 0.0, 6.0), (4, 280.667, 202.333), (8, 561.333, 398.667)] {
            let Place { cell, picture, caption, .. } = &all[n];
            close(cell, &[x, y, 280.667, 196.333]);
            close(picture, &[x + 4.333, y, 272.0, 165.74]);
            close(caption, &[x, y + 165.74, 280.667, 30.593]);
            // A 3:2 photo, lying and standing.
            for (size, wide) in [([1200, 800], 248.61), ([800, 1200], 110.49)] {
                let [left, top, w, h] = fitted(size, [picture[2], picture[3]]);
                close(&[picture[0] + left, picture[1] + top, w, h], &[x + (280.667 - wide) / 2.0, y, wide, 165.74]);
            }
        }
    }

    #[test]
    fn a_photo_is_fitted_whole() {
        const BOX: [f32; 2] = [280., 178.];
        for photo in [[3000, 2000], [2000, 3000], [1000, 100], [100, 1000], [500, 500], [1, 1], [24, 16]] {
            let [x, y, w, h] = fitted(photo, BOX);
            assert!(x >= 0. && y >= 0. && x + w <= BOX[0] + 0.01 && y + h <= BOX[1] + 0.01, "{photo:?}");
            assert!((w - BOX[0]).abs() < 0.01 || (h - BOX[1]).abs() < 0.01, "{photo:?}");
            assert!((w / h - photo[0] as f32 / photo[1] as f32).abs() < 0.01, "{photo:?}");
            assert!((x - (BOX[0] - x - w)).abs() < 0.01 && (y - (BOX[1] - y - h)).abs() < 0.01, "{photo:?}");
        }
        for photo in [[0, 5], [5, 0], [0, 0]] {
            let [x, y, w, h] = fitted(photo, BOX);
            assert!(x.is_finite() && y.is_finite());
            assert_eq!((w, h), (0., 0.));
        }
    }
}
